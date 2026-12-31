//! Outlook Calendar end to end against the mock (`tools/mock-microsoft.mjs`).
//! Ignored by default, so that `cargo test` stays offline. To run it:
//!
//! ```text
//! node tools/mock-microsoft.mjs 8790
//! TICKPANE_MICROSOFT_API_BASE=http://127.0.0.1:8790 cargo test --offline -- --ignored outlook_mock --test-threads=1
//! ```
//!
//! It refuses any address but this PC's own: it never reaches Microsoft. The
//! sign-in is in memory only (`MemoryStore`), never in Credential Manager.
//! It shares the mock with the other Microsoft tests and resets it, so they
//! run one at a time.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::test::{mock_app, MockRuntime};
use tauri::{App, Listener, Manager};

use super::{segment, OutlookEngine, Timings, CACHE_FILE, EVENTS_EVENT, GONE};
use crate::calendar::{CalendarData, CalendarState};
use crate::credentials::MemoryStore;
use crate::google::calendar::CalendarEvent;
use crate::microsoft::http::{not_allowed_sentence, Api, Http, Pace, MAILBOX};
use crate::microsoft::oauth::{Outcome, SignIn};
use crate::microsoft::{sign_in_entry, Account, MicrosoftAuth, MicrosoftUrls, SignInEntry, MICROSOFT_SIGNED_OUT};
use crate::source::model::parse_instant;

const CLIENT_ID: &str = "11111111-2222-4333-8444-555555555555";
const FIVE_MINUTES: Duration = Duration::from_secs(5 * 60);

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// The mock's address, from TICKPANE_MICROSOFT_API_BASE; only one on this PC.
fn base() -> String {
    let base = std::env::var("TICKPANE_MICROSOFT_API_BASE").expect("set TICKPANE_MICROSOFT_API_BASE to the mock's address, such as http://127.0.0.1:8790");
    let base = base.trim().trim_end_matches('/').to_string();
    assert!(base.starts_with("http://127.0.0.1:"), "the mock runs on this PC, at 127.0.0.1; {base} is somewhere else");
    base
}

struct Mock {
    base: String,
    http: reqwest::Client,
}

impl Mock {
    fn new() -> Mock {
        Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() }
    }

    fn control(&self, operation: &str, query: &[(&str, &str)]) -> Value {
        run(async {
            let response = self.http.get(format!("{}/control/{operation}", self.base)).query(query).send().await.expect("the mock is not running");
            assert!(response.status().is_success(), "/control/{operation} answered {}", response.status());
            response.json::<Value>().await.unwrap()
        })
    }

    fn auth(&self, store: &Arc<MemoryStore>) -> Arc<MicrosoftAuth> {
        Arc::new(MicrosoftAuth::with_transport(store.clone(), true, Ok(MicrosoftUrls::stand_in(&self.base)), Arc::new(Http::new().unwrap()), Pace::MICROSOFT))
    }

    /// Signs in for Outlook Calendar only, playing the browser: the consent
    /// page (which the mock answers with a redirect at once), then the
    /// redirect to the listener.
    fn signed_in(&self) -> (Arc<MicrosoftAuth>, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        let auth = self.auth(&store);
        auth.save_client(CLIENT_ID, "").unwrap();
        let pending = run(SignIn::start(auth.clone(), false, true)).unwrap();
        let consent = pending.url().to_string();
        assert!(consent.starts_with(&format!("{}/common/oauth2/v2.0/authorize?", self.base)), "{consent}");
        let browser = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).build().unwrap();
        let (outcome, page) = run(async {
            let play = async {
                let answer = browser.get(&consent).send().await.expect("the consent page");
                assert_eq!(answer.status().as_u16(), 302, "the consent page did not send the browser back");
                let back = answer.headers()["location"].to_str().unwrap().to_string();
                browser.get(&back).send().await.expect("the listener").text().await.unwrap()
            };
            tokio::join!(pending.finish(), play)
        });
        let Outcome::Done(done) = outcome else { panic!("not signed in: {page}") };
        assert!(done.granted.calendar, "Outlook Calendar was not granted");
        (auth, store)
    }
}

/// An engine on its own folder, with what the pages hear.
struct Rig {
    app: App<MockRuntime>,
    dir: PathBuf,
    heard: Arc<StdMutex<Vec<Value>>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new(name: &str, auth: &Arc<MicrosoftAuth>) -> Rig {
        let dir = std::env::temp_dir().join(format!("tickpane-outlook-mock-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let app = mock_app();
        app.manage(OutlookEngine::with_timings(auth.clone(), &dir, Vec::new(), Timings::default()));
        let heard: Arc<StdMutex<Vec<Value>>> = Arc::default();
        let sink = heard.clone();
        app.listen_any(EVENTS_EVENT, move |event| sink.lock().unwrap().push(serde_json::from_str(event.payload()).unwrap_or(Value::Null)));
        Rig { app, dir, heard }
    }

    fn engine(&self) -> &OutlookEngine {
        self.app.state::<OutlookEngine>().inner()
    }

    fn cycle(&self) -> Duration {
        run(self.engine().cycle(self.app.handle()))
    }

    fn choose(&self, ids: &[String]) {
        self.engine().choose(self.app.handle(), ids.to_vec());
    }

    fn data(&self) -> CalendarData {
        self.engine().data()
    }

    fn titled(&self, title: &str) -> Vec<CalendarEvent> {
        self.data().events.into_iter().filter(|event| event.title == title).collect()
    }

    fn one(&self, title: &str) -> CalendarEvent {
        let found = self.titled(title);
        assert_eq!(found.len(), 1, "{title}: {:?}", self.data().events.iter().map(|event| &event.title).collect::<Vec<_>>());
        found.into_iter().next().unwrap()
    }
}

/// An event of the mock's state by its calendar's name and its subject.
fn state_event<'a>(state: &'a Value, calendar: &str, subject: &str) -> &'a Value {
    let calendar = state["calendars"].as_array().unwrap().iter().find(|each| each["name"] == calendar).unwrap_or_else(|| panic!("no calendar {calendar}"));
    calendar["events"].as_array().unwrap().iter().find(|event| event["subject"] == subject).unwrap_or_else(|| panic!("no event {subject} in {calendar}"))
}

/// A stamp such as `20261117T053000Z` as Unix ms.
fn stamp_ms(stamp: &str) -> u64 {
    let iso = format!("{}-{}-{}T{}:{}:{}Z", &stamp[..4], &stamp[4..6], &stamp[6..8], &stamp[9..11], &stamp[11..13], &stamp[13..15]);
    parse_instant(&iso).unwrap()
}

fn start_ms(event: &CalendarEvent) -> u64 {
    parse_instant(event.start.date_time.as_deref().unwrap()).unwrap()
}

/// The mock's requests since entry `from`.
fn log_since(mock: &Mock, from: usize) -> Vec<Value> {
    mock.control("log", &[]).as_array().unwrap()[from..].to_vec()
}

#[test]
#[ignore = "needs the Microsoft mock: node tools/mock-microsoft.mjs 8790, and TICKPANE_MICROSOFT_API_BASE"]
fn outlook_mock_end_to_end() {
    let mock = Mock::new();
    mock.control("reset", &[]);
    let start = mock.control("state", &[]);

    // ------------------------------------------------ signed in, nothing chosen: off, nothing asked
    let (auth, store) = mock.signed_in();
    assert_eq!(auth.account(), Some(Account::Personal));
    let rig = Rig::new("main", &auth);
    let asked = mock.control("log", &[]).as_array().unwrap().len();
    assert_eq!(rig.cycle(), Timings::default().idle);
    assert_eq!(rig.data().state, CalendarState::Off);
    assert_eq!(mock.control("log", &[]).as_array().unwrap().len(), asked);

    // ------------------------------------------------ Settings reads the calendars
    let infos = run(rig.engine().calendars(rig.app.handle())).unwrap();
    let shown: Vec<(&str, Option<&str>, bool)> = infos.iter().map(|info| (info.name.as_str(), info.color.as_deref(), info.primary)).collect();
    assert_eq!(shown, [("Calendar", Some("#0078d4"), true), ("Work calendar", Some("#f83a22"), false), ("Birthdays", Some("#70ad47"), false)]);
    let ids: Vec<String> = infos.iter().map(|info| info.id.clone()).collect();
    let default_id = ids[0].clone();

    // ------------------------------------------------ the first read: a delta round and the other two calendars
    rig.choose(&ids);
    let from = mock.control("log", &[]).as_array().unwrap().len();
    assert_eq!(rig.cycle(), FIVE_MINUTES);
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Ok, None));
    for title in [
        "Dentist appointment",
        "Lunch with Maria",
        "Mum's birthday",
        "Conference in Cluj",
        "Call with the New York team",
        "Late movie night",
        "Coffee with Alex",
        "Release review",
        "(No title)",
        "Dan's birthday",
    ] {
        rig.one(title);
    }
    // Declined, cancelled, and outside the window: left out.
    for title in ["Budget review", "Cancelled workshop", "Ana's birthday"] {
        assert!(rig.titled(title).is_empty(), "{title}");
    }
    // On both Calendar and Work calendar: once, the default calendar's copy.
    let quarterly = rig.one("Quarterly planning");
    assert!(quarterly.key.starts_with(&format!("outlook|{default_id}|")), "{}", quarterly.key);
    assert_eq!(quarterly.calendar_name, "Calendar");

    // Times in UTC, as the mock holds them; all-day dates as the mock writes them.
    let dentist = rig.one("Dentist appointment");
    assert_eq!(Some(start_ms(&dentist)), parse_instant(state_event(&start, "Calendar", "Dentist appointment")["start"].as_str().unwrap()));
    assert!(dentist.start.date_time.as_deref().unwrap().ends_with('Z') && dentist.start.time_zone.is_none() && !dentist.all_day);
    assert_eq!(dentist.location.as_deref(), Some("Dental clinic, 12 Example Street"));
    let new_york = rig.one("Call with the New York team");
    assert_eq!(Some(start_ms(&new_york)), parse_instant(state_event(&start, "Work calendar", "Call with the New York team")["start"].as_str().unwrap()));
    assert_eq!(new_york.color.as_deref(), Some("#f83a22"));
    for (calendar, title) in [("Calendar", "Mum's birthday"), ("Work calendar", "Conference in Cluj"), ("Birthdays", "Dan's birthday")] {
        let day = rig.one(title);
        let held = state_event(&start, calendar, title);
        assert!(day.all_day && day.start.date_time.is_none(), "{title}");
        assert_eq!((day.start.date.as_deref(), day.end.date.as_deref()), (held["start"].as_str(), held["end"].as_str()), "{title}");
    }
    assert_eq!(rig.one("Dan's birthday").color.as_deref(), Some("#70ad47"));
    let coffee = rig.one("Coffee with Alex");
    assert!(coffee.tentative && !coffee.recurring);
    assert!(rig.one("Release review").description.as_deref().unwrap().contains("Plan & owners"));

    // Repeating events: every occurrence recurring; the cancelled occurrence
    // of the walk left out, the moved one at its new time.
    let weekly = rig.titled("Weekly planning");
    assert!(weekly.iter().all(|event| event.recurring));
    // The series starts three weeks before the nearest change of daylight saving time.
    if start["dstChange"].as_str().is_some_and(|change| change < start["today"].as_str().unwrap()) {
        assert!(!weekly.is_empty());
    }
    let walks = rig.titled("Morning walk");
    assert!(walks.len() >= 9 && walks.iter().all(|event| event.recurring), "{}", walks.len());
    let mut stamps: Vec<String> = state_event(&start, "Calendar", "Morning walk")["exceptions"].as_array().unwrap().iter().map(|stamp| stamp.as_str().unwrap().to_string()).collect();
    stamps.sort();
    let (cancelled, moved) = (stamp_ms(&stamps[0]), stamp_ms(&stamps[1]));
    assert!(walks.iter().all(|walk| start_ms(walk) != cancelled && start_ms(walk) != moved));
    assert_eq!(walks.iter().filter(|walk| start_ms(walk) == moved + 45 * 60 * 1000).count(), 1, "the moved walk is 45 minutes later");

    // Every event opens at its page in Outlook on the web (a personal account).
    assert!(data.events.iter().all(|event| event.has_link));
    let dentist_id = state_event(&start, "Calendar", "Dentist appointment")["id"].as_str().unwrap().to_string();
    assert_eq!(rig.engine().event_link(&dentist.key).unwrap(), format!("https://outlook.live.com/calendar/item/{}", segment(&dentist_id)));

    // What was asked: the default calendar as a delta round, the others by
    // calendarView with $select, each with the three Prefer headers; the
    // token only in the Authorization header.
    let log = log_since(&mock, from);
    let reads: Vec<&Value> = log.iter().filter(|entry| entry["path"].as_str().unwrap().contains("calendarView")).collect();
    assert_eq!(reads.iter().filter(|entry| entry["path"] == "/v1.0/me/calendarView/delta").count(), 1);
    assert_eq!(reads.iter().filter(|entry| entry["path"].as_str().unwrap().starts_with("/v1.0/me/calendars/")).count(), 2);
    for entry in &reads {
        assert_eq!(entry["prefer"], r#"odata.maxpagesize=100, outlook.timezone="UTC", outlook.body-content-type="text""#, "{entry}");
        assert_eq!(entry["authorization"], "Bearer ***");
        assert_eq!(entry["status"], 200, "{entry}");
        assert!(entry["query"]["startDateTime"].as_str().unwrap().ends_with('Z'));
        if entry["path"] != "/v1.0/me/calendarView/delta" {
            assert!(entry["query"]["$select"].as_str().unwrap().contains("isCancelled"), "{entry}");
        }
    }
    let written: Value = serde_json::from_str(&fs::read_to_string(rig.dir.join(CACHE_FILE)).unwrap()).unwrap();
    assert_eq!(written["version"], 1);
    assert!(written["perCalendar"][&default_id]["delta"].as_str().unwrap().starts_with(&format!("{}/v1.0/me/calendarView/delta?$deltatoken=", mock.base)));

    // ------------------------------------------------ changes made elsewhere
    let lunch = state_event(&start, "Calendar", "Lunch with Maria")["id"].as_str().unwrap().to_string();
    let movie = state_event(&start, "Calendar", "Late movie night")["id"].as_str().unwrap().to_string();
    mock.control("event-add", &[("cal", "Calendar"), ("title", "Made elsewhere"), ("start", "1@10:00"), ("end", "1@11:00")]);
    mock.control("event-add", &[("cal", "Work calendar"), ("title", "Work made elsewhere"), ("start", "2@10:00")]);
    mock.control("event-edit", &[("cal", "Calendar"), ("id", &lunch), ("title", "Lunch with Maria and Dan")]);
    mock.control("event-delete", &[("cal", "Calendar"), ("id", &dentist_id)]);
    mock.control("decline", &[("cal", "Calendar"), ("id", &movie)]);
    let from = mock.control("log", &[]).as_array().unwrap().len();
    assert_eq!(rig.cycle(), FIVE_MINUTES);
    for title in ["Made elsewhere", "Work made elsewhere", "Lunch with Maria and Dan"] {
        rig.one(title);
    }
    for title in ["Dentist appointment", "Lunch with Maria", "Late movie night"] {
        assert!(rig.titled(title).is_empty(), "{title}");
    }
    let log = log_since(&mock, from);
    let delta: Vec<&Value> = log.iter().filter(|entry| entry["path"] == "/v1.0/me/calendarView/delta").collect();
    assert_eq!(delta.len(), 1);
    assert!(delta[0]["query"]["$deltatoken"].is_string() && delta[0]["query"]["startDateTime"].is_null(), "a read of changes: {}", delta[0]);
    assert!(log.iter().all(|entry| entry["path"] != "/v1.0/me/calendars"), "the list is not read every five minutes");

    // ------------------------------------------------ an expired delta link: a new round
    mock.control("delta-expire", &[]);
    let from = mock.control("log", &[]).as_array().unwrap().len();
    assert_eq!(rig.cycle(), FIVE_MINUTES);
    assert_eq!(rig.data().state, CalendarState::Ok);
    rig.one("Made elsewhere");
    let statuses: Vec<(Value, bool)> = log_since(&mock, from)
        .iter()
        .filter(|entry| entry["path"] == "/v1.0/me/calendarView/delta")
        .map(|entry| (entry["status"].clone(), entry["query"]["startDateTime"].is_string()))
        .collect();
    assert_eq!(statuses, [(Value::from(410), false), (Value::from(200), true)]);

    // ------------------------------------------------ a chosen calendar that is gone
    let mut with_gone = ids.clone();
    with_gone.push("AAMkADNoSuchCalendarAAA=".to_string());
    rig.choose(&with_gone);
    rig.cycle();
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(GONE)));
    rig.one("Made elsewhere");
    rig.choose(&ids);
    rig.cycle();
    assert_eq!(rig.data().state, CalendarState::Ok);

    // ------------------------------------------------ failures, each said, the events kept
    for (mode, message) in [("scope", not_allowed_sentence(Api::Calendar)), ("mailbox", MAILBOX.to_string())] {
        mock.control("fail", &[("api", "calendar"), ("mode", mode), ("times", "1")]);
        assert_eq!(rig.cycle(), Duration::from_secs(30), "{mode}");
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(message.as_str())), "{mode}");
        rig.one("Made elsewhere");
        rig.cycle();
        assert_eq!(rig.data().state, CalendarState::Ok, "{mode}: it recovers");
    }
    mock.control("offline", &[("on", "1")]);
    rig.cycle();
    assert_eq!(rig.data().state, CalendarState::Offline);
    rig.one("Made elsewhere");
    mock.control("offline", &[("on", "0")]);
    rig.cycle();
    assert_eq!(rig.data().state, CalendarState::Ok);

    // ------------------------------------------------ the mock never saw a token outside the header
    let secret = auth.sign_in_secret().unwrap();
    let access = run(auth.access_token(&secret, Api::Calendar)).unwrap();
    let refresh = SignInEntry::read(&store.secret(sign_in_entry(true)).unwrap()).unwrap().refresh_token;
    let text = mock.control("log", &[]).to_string();
    assert!(!text.contains(&access) && !text.contains(&refresh), "a token in the log");

    // ------------------------------------------------ signed out by Microsoft
    mock.control("expire-refresh", &[]);
    auth.forget_access(&auth.sign_in_secret().unwrap());
    assert_eq!(rig.cycle(), Timings::default().idle);
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::SignedOut, Some(MICROSOFT_SIGNED_OUT)));
    rig.one("Made elsewhere");

    // ------------------------------------------------ signing out
    auth.sign_out_local().unwrap();
    rig.engine().signed_out(rig.app.handle());
    assert!(!rig.dir.join(CACHE_FILE).exists());
    assert_eq!(rig.data().state, CalendarState::Off);
    // The pages are told by another thread.
    let began = Instant::now();
    while rig.heard.lock().unwrap().last().unwrap()["state"] != "off" {
        assert!(began.elapsed() < Duration::from_secs(5), "the pages were not told");
        std::thread::sleep(Duration::from_millis(5));
    }

    // ------------------------------------------------ a work or school account opens outlook.office365.com
    mock.control("reset", &[]);
    mock.control("authorize", &[("mode", "work")]);
    let (work, _store) = mock.signed_in();
    assert_eq!(work.account(), Some(Account::Work));
    let rig = Rig::new("work", &work);
    let infos = run(rig.engine().calendars(rig.app.handle())).unwrap();
    rig.choose(&[infos[0].id.clone()]);
    assert_eq!(rig.cycle(), FIVE_MINUTES);
    let lunch = rig.one("Lunch with Maria");
    assert!(rig.engine().event_link(&lunch.key).unwrap().starts_with("https://outlook.office365.com/calendar/item/"));
    mock.control("reset", &[]);
}
