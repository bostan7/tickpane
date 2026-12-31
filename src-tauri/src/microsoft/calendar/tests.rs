//! The Outlook engine against a scripted Microsoft: the mapping, the window,
//! the delta rounds, paging, failures, the cache and what the pages hear.

use std::sync::Mutex as StdMutex;

use serde_json::{json, Value};
use tauri::test::{mock_app, MockRuntime};
use tauri::{App, Listener};

use super::*;
use crate::credentials::MemoryStore;
use crate::microsoft::http::script::{self, Script, BASE};
use crate::microsoft::http::{Reply, MAILBOX};
use crate::microsoft::testing::{self, SIGN_IN_ID};
use crate::microsoft::{sign_in_entry, TASKS_SCOPE};

const DEFAULT: &str = "AAMkCalendar=";
/// An id with `+` and `/`, which must stay one path segment.
const WORK: &str = "AAMkWork+cal/1=";
const BIRTHDAYS: &str = "AAMkBirthdays=";
const LIST: &str = "/v1.0/me/calendars";
const DELTA: &str = "/v1.0/me/calendarView/delta";
const TOKEN: &str = "/common/oauth2/v2.0/token";
const HOUR: u64 = 60 * 60 * 1000;
/// 2026-11-12T10:00:00Z.
const NOW: u64 = 1_762_941_600_000 + 365 * 24 * 60 * 60 * 1000;

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

fn work_view() -> String {
    format!("/v1.0/me/calendars/{}/calendarView", segment(WORK))
}

fn window() -> Window {
    Window::around(NOW)
}

fn put(value: Value, account: Option<Account>) -> StoredEvent {
    match event_change(&value, window(), account) {
        Some(EventChange::Put(event)) => event,
        other => panic!("expected an event, got {other:?}"),
    }
}

/// An event as Graph gives it with times asked for in UTC.
fn timed(id: &str, start: &str, end: &str) -> Value {
    json!({ "id": id, "subject": id, "isAllDay": false, "start": { "dateTime": start, "timeZone": "UTC" }, "end": { "dateTime": end, "timeZone": "UTC" } })
}

fn all_day(id: &str, start: &str, end: &str) -> Value {
    json!({
        "id": id, "subject": id, "isAllDay": true,
        "start": { "dateTime": format!("{start}T00:00:00.0000000"), "timeZone": "UTC" }, "end": { "dateTime": format!("{end}T00:00:00.0000000"), "timeZone": "UTC" }
    })
}

/// Graph's way of writing an instant asked for in UTC: no offset, seven digits of fraction.
fn graph_time(ms: u64) -> String {
    format!("{}.0000000", &format_instant(ms)[..19])
}

fn event(id: &str, title: &str, start: u64) -> Value {
    json!({
        "id": id, "subject": title, "isAllDay": false, "isCancelled": false, "type": "singleInstance", "showAs": "busy",
        "responseStatus": { "response": "organizer", "time": "0001-01-01T00:00:00Z" },
        "start": { "dateTime": graph_time(start), "timeZone": "UTC" }, "end": { "dateTime": graph_time(start + HOUR), "timeZone": "UTC" },
        "iCalUId": format!("uid-{id}"), "seriesMasterId": null, "location": { "displayName": "" }, "body": { "contentType": "text", "content": "" },
        "webLink": format!("https://outlook.live.com/owa/?itemid={id}&exvsurl=1&path=/calendar/item")
    })
}

/// The same event on two calendars.
fn shared(id: &str, start: u64) -> Value {
    let mut event = event(id, "Quarterly planning", start);
    event["iCalUId"] = json!("quarterly");
    event
}

fn delta_link(token: &str) -> String {
    format!("{BASE}/v1.0/me/calendarView/delta?$deltatoken={token}")
}

/// The last page of a delta round.
fn round(items: Vec<Value>, token: &str) -> Reply {
    script::ok(json!({ "value": items, "@odata.deltaLink": delta_link(token) }))
}

/// A page with another after it, at `rest` after Graph's base.
fn more(items: Vec<Value>, rest: &str) -> Reply {
    script::ok(json!({ "value": items, "@odata.nextLink": format!("{BASE}/v1.0/{rest}") }))
}

fn view(items: Vec<Value>) -> Reply {
    script::ok(json!({ "value": items }))
}

fn calendars_json() -> Value {
    json!([
        { "id": WORK, "name": "Work calendar", "color": "lightOrange", "hexColor": "F83A22", "isDefaultCalendar": false },
        { "id": DEFAULT, "name": "Calendar", "color": "auto", "hexColor": "#0078d4", "isDefaultCalendar": true },
        { "id": BIRTHDAYS, "name": "Birthdays", "color": "lightGreen", "hexColor": "", "isDefaultCalendar": false }
    ])
}

fn list() -> Reply {
    script::ok(json!({ "value": calendars_json() }))
}

/// A token endpoint and the calendar list.
fn scripted() -> Script {
    Script::new().on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-2")]).on(Method::Get, LIST, vec![list()])
}

/// The hour now began, so that the events of a test stay well inside the window.
fn now() -> u64 {
    now_ms() / HOUR * HOUR
}

fn off() -> CalendarData {
    CalendarData { events: Vec::new(), state: CalendarState::Off, message: None, synced_at: None }
}

struct Rig {
    app: App<MockRuntime>,
    script: Arc<Script>,
    auth: Arc<MicrosoftAuth>,
    dir: PathBuf,
    heard: Arc<StdMutex<Vec<Value>>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn engine(&self) -> &OutlookEngine {
        self.app.state::<OutlookEngine>().inner()
    }

    fn handle(&self) -> &AppHandle<MockRuntime> {
        self.app.handle()
    }

    fn cycle(&self) -> Duration {
        run(self.engine().cycle(self.handle()))
    }

    fn data(&self) -> CalendarData {
        self.engine().data()
    }

    fn titles(&self) -> Vec<String> {
        self.data().events.iter().map(|event| event.title.clone()).collect()
    }

    /// Every request but the token endpoint's, as "Get /path?query".
    fn requests(&self) -> Vec<String> {
        self.script.paths().into_iter().filter(|path| !path.contains("/oauth2/v2.0/token")).collect()
    }

    fn asked(&self, path: &str) -> usize {
        self.requests().iter().filter(|each| each.starts_with(&format!("Get {path}?"))).count()
    }

    fn heard(&self) -> Vec<Value> {
        self.heard.lock().unwrap().clone()
    }

    fn states(&self) -> Vec<String> {
        self.heard().iter().map(|each| each["state"].as_str().unwrap().to_string()).collect()
    }

    /// Waits until `done` holds, five seconds at most: another thread tells the pages.
    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(5), "waited in vain: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn cache_file(&self) -> PathBuf {
        self.dir.join(CACHE_FILE)
    }

    fn written(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.cache_file()).unwrap()).unwrap()
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tickpane-outlook-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// An engine with `chosen` calendars, signed in to a personal account with `scope` (none: not signed in).
fn rigged(name: &str, script: Script, scope: Option<&str>, chosen: &[&str]) -> Rig {
    rig_in(folder(name), Arc::new(script), scope, chosen)
}

fn rig_in(dir: PathBuf, script: Arc<Script>, scope: Option<&str>, chosen: &[&str]) -> Rig {
    rig_as(dir, script, scope.map(|scope| (scope, Some(Account::Personal))), chosen)
}

/// The same, for an account of a given kind.
fn rig_as(dir: PathBuf, script: Arc<Script>, sign_in: Option<(&str, Option<Account>)>, chosen: &[&str]) -> Rig {
    let store: Arc<MemoryStore> = testing::store(None);
    if let Some((scope, account)) = sign_in {
        store.put(sign_in_entry(true), &testing::sign_in(SIGN_IN_ID, "refresh-1", scope, account).text());
    }
    let auth = testing::auth(&store, &script);
    let chosen = chosen.iter().map(|id| id.to_string()).collect();
    let app = mock_app();
    app.manage(OutlookEngine::with_timings(auth.clone(), &dir, chosen, Timings::default()));
    let heard: Arc<StdMutex<Vec<Value>>> = Arc::default();
    let sink = heard.clone();
    app.listen_any(EVENTS_EVENT, move |event| sink.lock().unwrap().push(serde_json::from_str(event.payload()).unwrap_or(Value::Null)));
    Rig { app, script, auth, dir, heard }
}

/// A query value of a request, decoded.
fn query_of(request: &str, name: &str) -> Option<String> {
    let query = request.split_once('?')?.1;
    query.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).map(crate::google::http::decode)
}

// ------------------------------------------------------------------ mapping

#[test]
fn the_window_runs_from_36_hours_back_to_10_days_ahead_in_utc() {
    assert_eq!(format_instant(NOW), "2026-11-12T10:00:00Z");
    assert_eq!(window().bounds(), ("2026-11-10T22:00:00Z".to_string(), "2026-11-22T10:00:00Z".to_string()));
    let at = |start: &str, end: &str| matches!(event_change(&timed("e", start, end), window(), None), Some(EventChange::Put(_)));
    assert!(at("2026-11-10T21:00:00.0000000", "2026-11-10T22:30:00.0000000"), "ends inside");
    assert!(!at("2026-11-10T21:00:00.0000000", "2026-11-10T22:00:00.0000000"), "ends as it opens");
    assert!(at("2026-11-22T09:59:00.0000000", "2026-11-22T11:00:00.0000000"), "starts inside");
    assert!(!at("2026-11-22T10:00:00.0000000", "2026-11-22T11:00:00.0000000"), "starts as it closes");
    // All-day: by date, generously.
    let day = |start: &str, end: &str| matches!(event_change(&all_day("d", start, end), window(), None), Some(EventChange::Put(_)));
    assert!(day("2026-11-10", "2026-11-11"));
    assert!(day("2026-11-22", "2026-11-23"));
    assert!(!day("2026-11-08", "2026-11-09"));
    assert!(!day("2026-11-24", "2026-11-25"));
    // What falls outside is taken away, as a read of changes needs.
    assert_eq!(event_change(&timed("far", "2027-02-01T10:00:00.0000000", "2027-02-01T11:00:00.0000000"), window(), None), Some(EventChange::Remove("far".into())));
}

#[test]
fn an_event_keeps_what_the_page_shows_in_utc() {
    let event = put(
        json!({
            "id": "AAMkE1=", "subject": "  Dentist  ", "isAllDay": false, "isCancelled": false, "type": "occurrence", "seriesMasterId": "AAMkS=",
            "showAs": "busy", "responseStatus": { "response": "tentativelyAccepted" },
            "start": { "dateTime": "2026-11-12T13:00:00.0000000", "timeZone": "UTC" }, "end": { "dateTime": "2026-11-12T14:00:00.0000000", "timeZone": "UTC" },
            "location": { "displayName": " 12 Example Street " }, "iCalUId": "uid-1",
            "body": { "contentType": "text", "content": "Bring the card.\r\n\r\n\r\n\r\nFloor 2\t \r\n" },
            "webLink": "https://outlook.live.com/owa/?itemid=AAMkE1%3D&exvsurl=1&path=/calendar/item"
        }),
        Some(Account::Personal),
    );
    assert_eq!(event.title, "Dentist");
    assert_eq!(event.start, EventTime { date: None, date_time: Some("2026-11-12T13:00:00Z".into()), time_zone: None });
    assert_eq!(event.end, EventTime { date: None, date_time: Some("2026-11-12T14:00:00Z".into()), time_zone: None });
    assert!(!event.all_day && event.recurring && event.tentative);
    assert_eq!(event.series.as_deref(), Some("AAMkS="));
    assert_eq!(event.location.as_deref(), Some("12 Example Street"));
    assert_eq!(event.description.as_deref(), Some("Bring the card.\n\nFloor 2"));
    assert_eq!(event.ical_uid.as_deref(), Some("uid-1"));
    assert_eq!(event.link.as_deref(), Some("https://outlook.live.com/calendar/item/AAMkE1%3D"));

    // All day: the first ten characters of each, the end the day after the last; no title.
    let day = put(
        json!({
            "id": "d1", "subject": " ", "isAllDay": true, "showAs": "tentative", "type": "singleInstance",
            "start": { "dateTime": "2026-11-13T00:00:00.0000000", "timeZone": "UTC" }, "end": { "dateTime": "2026-11-16T00:00:00.0000000", "timeZone": "UTC" }
        }),
        None,
    );
    assert_eq!(day.title, "(No title)");
    assert_eq!(day.start, EventTime { date: Some("2026-11-13".into()), date_time: None, time_zone: None });
    assert_eq!(day.end, EventTime { date: Some("2026-11-16".into()), date_time: None, time_zone: None });
    assert!(day.all_day && day.tentative && !day.recurring);
    assert!(day.link.is_none() && day.location.is_none() && day.description.is_none(), "an account not known and no webLink: no link");
    // An all-day event without a usable end: the day after, across a month or a year too.
    let one = put(json!({ "id": "d2", "isAllDay": true, "start": { "dateTime": "2026-11-14T00:00:00.0000000" } }), None);
    assert_eq!(one.end.date.as_deref(), Some("2026-11-15"));
    assert_eq!(next_day("2026-11-30").as_deref(), Some("2026-12-01"));
    assert_eq!(next_day("2026-12-31").as_deref(), Some("2027-01-01"));
    assert_eq!(next_day("2028-02-28").as_deref(), Some("2028-02-29"));
    assert_eq!(next_day("soon"), None);
    let backwards = put(all_day("d3", "2026-11-14", "2026-11-14"), None);
    assert_eq!(backwards.end.date.as_deref(), Some("2026-11-15"));

    // An offset is read as written; another zone than UTC is read as UTC.
    let offset = put(timed("o", "2026-11-12T15:00:00+02:00", "2026-11-12T16:00:00+02:00"), None);
    assert_eq!(offset.start.date_time.as_deref(), Some("2026-11-12T13:00:00Z"));
    let mut zoned = timed("z", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000");
    zoned["start"]["timeZone"] = json!("GTB Standard Time");
    zoned["end"]["timeZone"] = json!("GTB Standard Time");
    let zoned = put(zoned, None);
    assert_eq!((zoned.start.date_time.as_deref(), zoned.start.time_zone.as_deref()), (Some("2026-11-12T15:00:00Z"), None));
    // A timed event without a usable end is taken as its start.
    let mut endless = timed("n", "2026-11-12T15:00:00.0000000", "soon");
    let started = put(endless.clone(), None);
    assert_eq!(started.end, started.start);
    endless["end"]["dateTime"] = json!("2026-11-12T14:00:00.0000000");
    assert_eq!(put(endless, None).end.date_time.as_deref(), Some("2026-11-12T15:00:00Z"));

    // Repeating by its type, or by its series alone.
    let mut exception = timed("x", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000");
    exception["type"] = json!("exception");
    assert!(put(exception, None).recurring);
    let mut series_only = timed("s", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000");
    series_only["seriesMasterId"] = json!("AAMkSeries=");
    assert!(put(series_only, None).recurring);
    assert!(!put(timed("single", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000"), None).recurring);

    // No readable start, no id, an id that could split a key: not an event.
    assert_eq!(event_change(&json!({ "id": "x", "start": { "dateTime": "soon" } }), window(), None), Some(EventChange::Remove("x".into())));
    assert_eq!(event_change(&json!({ "subject": "no id" }), window(), None), None);
    assert_eq!(event_change(&timed("a|b", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000"), window(), None), None);
}

#[test]
fn cancelled_declined_removed_and_series_entries_are_left_out() {
    let base = timed("e1", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000");
    let with = |field: &str, value: Value| {
        let mut event = base.clone();
        event[field] = value;
        event_change(&event, window(), None)
    };
    let gone = Some(EventChange::Remove("e1".into()));
    assert_eq!(with("isCancelled", json!(true)), gone);
    assert_eq!(with("responseStatus", json!({ "response": "declined", "time": "2026-11-11T10:00:00Z" })), gone);
    assert_eq!(with("@removed", json!({ "reason": "deleted" })), gone);
    assert_eq!(event_change(&json!({ "id": "e1", "@removed": { "reason": "changed" } }), window(), None), gone);
    // A repeating event's own entry is no occurrence: it changes nothing.
    assert_eq!(with("type", json!("seriesMaster")), None);
    for answer in ["accepted", "notResponded", "organizer", "none", "tentativelyAccepted"] {
        assert!(matches!(with("responseStatus", json!({ "response": answer })), Some(EventChange::Put(_))), "{answer}");
    }
    assert!(matches!(with("isCancelled", json!(false)), Some(EventChange::Put(_))));
}

#[test]
fn bodies_become_plain_text_of_at_most_4000_characters() {
    let html = json!({
        "contentType": "html",
        "content": "<html><head></head><body><p>Agenda:</p><ul><li>Check the <a href=\"https://example.com/release-notes\">release notes</a></li><li>Plan &amp; owners</li></ul>Bring notes<br>Thanks</body></html>"
    });
    assert_eq!(description_of(&html).unwrap(), "Agenda:\nCheck the [release notes](https://example.com/release-notes)\nPlan & owners\nBring notes\nThanks");
    // Text stays text: nothing in it is read as HTML.
    assert_eq!(description_of(&json!({ "contentType": "text", "content": "a & b <3 &amp;" })).unwrap(), "a & b <3 &amp;");
    assert_eq!(description_of(&json!({ "content": "  \r\n  Line\u{7}  \r\n\r\n" })).unwrap(), "  Line");
    for empty in [json!({ "contentType": "text", "content": "" }), json!({ "contentType": "text", "content": " \r\n \t " }), json!({ "contentType": "html", "content": "<br>" }), json!({})] {
        assert_eq!(description_of(&empty), None, "{empty}");
    }
    let long = description_of(&json!({ "contentType": "text", "content": "é".repeat(5000) })).unwrap();
    assert_eq!(long.chars().count(), MAX_DESCRIPTION);
    assert!(long.ends_with('…'));
}

#[test]
fn a_calendar_s_colour_is_its_hex_colour_with_or_without_the_hash_else_its_named_one() {
    let items = [
        json!({ "id": "a", "name": "A", "hexColor": "#F83A22", "color": "lightBlue" }),
        json!({ "id": "b", "name": "B", "hexColor": "0078d4" }),
        json!({ "id": "c", "name": "C", "hexColor": "", "color": "lightGreen" }),
        json!({ "id": "d", "name": " ", "color": "LIGHTRED" }),
        json!({ "id": "e", "name": "E", "color": "auto" }),
        json!({ "id": "f", "name": "F", "hexColor": "#12345", "color": "maxColor" }),
        json!({ "name": "no id" }),
        json!({ "id": "g", "name": "G", "isDefaultCalendar": true, "hexColor": "red" }),
    ];
    let known: Vec<KnownCalendar> = items.iter().filter_map(calendar_of).collect();
    let shown: Vec<(&str, &str, Option<&str>, bool)> = known.iter().map(|each| (each.id.as_str(), each.name.as_str(), each.color.as_deref(), each.primary)).collect();
    assert_eq!(
        shown,
        [
            ("a", "A", Some("#f83a22"), false),
            ("b", "B", Some("#0078d4"), false),
            ("c", "C", Some("#70ad47"), false),
            ("d", "Untitled calendar", Some("#e74856"), false),
            ("e", "E", None, false),
            ("f", "F", None, false),
            ("g", "G", None, true)
        ]
    );
    for (name, hex) in NAMED_COLOURS {
        assert_eq!(named_colour(name).as_deref(), Some(hex));
        assert_eq!(hex_colour(hex).as_deref(), Some(hex), "{name}");
    }
    assert_eq!(default_calendar(&known), Some("g"));
    let infos = infos(&known, &["c".to_string()]);
    assert_eq!(serde_json::to_value(&infos[2]).unwrap(), json!({ "id": "c", "name": "C", "color": "#70ad47", "primary": false, "chosen": true, "writable": false }));
    // Tickpane adds no events to an Outlook calendar.
    assert!(infos.iter().all(|info| !info.writable));
    assert!(!infos[0].chosen && infos[6].primary);
}

#[test]
fn an_event_s_link_follows_the_account_and_else_graph_s_web_link() {
    let live = "https://outlook.live.com/calendar/item/";
    let office = "https://outlook.office365.com/calendar/item/";
    assert_eq!(link_of("AAMk+a/b=", Some(Account::Personal), None), Some(format!("{live}AAMk%2Ba%2Fb%3D")));
    // The account decides, whatever the webLink says.
    assert_eq!(link_of("x", Some(Account::Work), Some("https://outlook.live.com/owa/?itemid=x")), Some(format!("{office}x")));
    assert_eq!(link_of("x", Some(Account::Personal), Some("https://evil.example/")), Some(format!("{live}x")));
    // An account not known: the webLink's host, when it is Outlook's.
    assert_eq!(link_of("x", None, Some("https://outlook.office.com/owa/?itemid=x&exvsurl=1&path=/calendar/item")), Some(format!("{office}x")));
    assert_eq!(link_of("x", None, Some("https://outlook.office365.com/owa/?itemid=x")), Some(format!("{office}x")));
    assert_eq!(link_of("x", None, Some("https://outlook.live.com/owa/?itemid=x")), Some(format!("{live}x")));
    for elsewhere in [Some("https://evil.example/owa/?itemid=x"), Some("http://outlook.live.com/owa/"), Some("https://outlook.live.com@evil.example/"), None] {
        assert_eq!(link_of("x", None, elsewhere), None, "{elsewhere:?}");
    }
    // What is made is what "Open in Outlook" opens.
    for account in [Some(Account::Personal), Some(Account::Work)] {
        let link = link_of("AAMkAD+x/y==", account, None).unwrap();
        assert!(links::is_outlook_link(&link), "{link}");
        assert_eq!(links::checked(&link, None).unwrap().as_str(), link);
    }
}

#[test]
fn an_event_on_two_chosen_calendars_shows_once_and_the_default_calendar_s_copy_wins() {
    let calendars: Vec<KnownCalendar> = calendars_json().as_array().unwrap().iter().filter_map(calendar_of).collect();
    let chosen = vec![WORK.to_string(), DEFAULT.to_string(), "holidays".to_string()];
    assert_eq!(precedence(&chosen, &calendars), [DEFAULT, WORK, "holidays"]);

    let shared_at = |id: &str, start: &str, end: &str| {
        let mut event = timed(id, start, end);
        event["iCalUId"] = json!("quarterly");
        event["subject"] = json!("Quarterly planning");
        put(event, Some(Account::Personal))
    };
    // The same moment written with an offset is the same start.
    let mine = vec![shared_at("m1", "2026-11-13T16:30:00+02:00", "2026-11-13T17:30:00+02:00"), put(all_day("day", "2026-11-12", "2026-11-13"), None)];
    let work = vec![shared_at("w1", "2026-11-13T14:30:00.0000000", "2026-11-13T15:30:00.0000000"), shared_at("w2", "2026-11-14T14:30:00.0000000", "2026-11-14T15:30:00.0000000")];
    let far = put(timed("far", "2026-11-12T08:00:00.0000000", "2026-11-12T09:00:00.0000000"), None);
    let mut late = far.clone();
    late.start.date_time = Some("2026-12-30T08:00:00Z".into());
    let mut cache = Cache { calendars, ..Cache::empty() };
    for (id, events) in [(DEFAULT, mine), (WORK, work), ("holidays", vec![far, late])] {
        cache.per_calendar.insert(id.to_string(), PerCalendar { delta: None, full_at: NOW, events });
    }
    let events = assemble(&chosen, &cache, window());
    let keys: Vec<String> = events.iter().map(|event| event.key.clone()).collect();
    // Sorted by start; the late one is outside the window; w1 is m1's copy.
    assert_eq!(keys, [format!("outlook|{DEFAULT}|day"), "outlook|holidays|far".to_string(), format!("outlook|{DEFAULT}|m1"), format!("outlook|{WORK}|w2")]);
    assert_eq!((events[2].calendar_name.as_str(), events[2].color.as_deref()), ("Calendar", Some("#0078d4")));
    assert_eq!((events[1].calendar_name.as_str(), events[1].color.as_deref()), ("Outlook Calendar", None));
    assert_eq!(events[3].color.as_deref(), Some("#f83a22"));
    assert!(events[2].has_link && !events[0].has_link);
    // Every Outlook event is Outlook's and read-only, and its key says so to the calendar engine's writes.
    assert!(events.iter().all(|event| event.provider == CalendarProvider::Outlook && !event.editable));
    assert!(events.iter().all(|event| CalendarProvider::of_key(&event.key) == CalendarProvider::Outlook));
    assert_eq!(
        serde_json::to_value(&events[0]).unwrap(),
        json!({
            "key": format!("outlook|{DEFAULT}|day"), "provider": "outlook", "editable": false, "calendarId": DEFAULT, "calendarName": "Calendar", "color": "#0078d4", "title": "day",
            "start": { "date": "2026-11-12", "dateTime": null, "timeZone": null }, "end": { "date": "2026-11-13", "dateTime": null, "timeZone": null },
            "allDay": true, "location": null, "description": null, "recurring": false, "tentative": false, "hasLink": false
        })
    );
    // Not the default calendar chosen: the first chosen keeps it.
    let events = assemble(&[WORK.to_string(), "holidays".to_string()], &cache, window());
    assert!(events.iter().any(|event| event.key == format!("outlook|{WORK}|w1")));
}

#[test]
fn changes_replace_by_id_and_a_removed_series_takes_its_occurrences() {
    let mut events = vec![put(timed("a", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000"), None)];
    let mut occurrence = timed("s-1", "2026-11-13T09:00:00.0000000", "2026-11-13T09:30:00.0000000");
    occurrence["seriesMasterId"] = json!("s");
    occurrence["type"] = json!("occurrence");
    events.push(put(occurrence, None));
    let mut renamed = timed("a", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000");
    renamed["subject"] = json!("Renamed");
    let renamed = put(renamed, None);
    assert!(merge_events(&mut events, vec![EventChange::Put(renamed.clone())]));
    assert_eq!(events[0], renamed);
    assert!(!merge_events(&mut events, vec![EventChange::Put(renamed)]));
    assert!(merge_events(&mut events, vec![EventChange::Remove("s".into())]));
    assert_eq!(events.len(), 1);
    assert!(!merge_events(&mut events, vec![EventChange::Remove("unknown".into())]));
    assert!(merge_events(&mut events, vec![EventChange::Remove("a".into())]));
    assert!(events.is_empty());
}

// ------------------------------------------------------------------ the engine

#[test]
fn it_is_off_and_asks_nothing_without_calendar_a_sign_in_or_a_chosen_calendar() {
    let every = testing::every_scope();
    for (name, scope, chosen) in [("tasks-only", Some(TASKS_SCOPE), &[DEFAULT][..]), ("nobody", None, &[DEFAULT][..]), ("none-chosen", Some(every.as_str()), &[][..])] {
        let rig = rigged(name, Script::new(), scope, chosen);
        assert_eq!(rig.cycle(), Timings::default().idle, "{name}");
        assert_eq!(rig.data(), off(), "{name}");
        assert!(rig.script.sent().is_empty(), "{name}");
        assert_eq!(rig.heard(), [json!({ "events": [], "state": "off", "message": null, "syncedAt": null })], "{name}");
        assert_eq!(rig.engine().event_link(&format!("outlook|{DEFAULT}|x")).unwrap_err(), NOT_THERE);
        assert!(!rig.cache_file().exists());
    }
}

#[test]
fn a_delta_round_then_its_changes_and_the_cache_shows_at_the_next_start() {
    let now = now();
    let mut cancelled = event("c1", "Cancelled workshop", now + 7 * HOUR);
    cancelled["isCancelled"] = json!(true);
    let script = Arc::new(
        scripted()
            .on(
                Method::Get,
                DELTA,
                vec![
                    round(vec![event("m1", "Dentist", now + 2 * HOUR), shared("qm", now + 26 * HOUR), event("m3", "Gym", now + 6 * HOUR), cancelled], "d1"),
                    // Moved; removed; new; moved out of the window.
                    round(
                        vec![
                            event("m1", "Dentist, moved", now + 3 * HOUR),
                            json!({ "id": "qm", "@removed": { "reason": "deleted" } }),
                            event("n1", "New one", now + 5 * HOUR),
                            event("m3", "Gym", now + 12 * 24 * HOUR),
                        ],
                        "d2",
                    ),
                ],
            )
            .on(Method::Get, &work_view(), vec![view(vec![shared("qw", now + 26 * HOUR), event("w1", "Stand-up", now + 4 * HOUR)])]),
    );
    let every = testing::every_scope();
    let rig = rig_in(folder("round-then-changes"), script, Some(&every), &[WORK, DEFAULT]);
    // Before any read: nothing yet, and reading.
    assert_eq!(rig.data().state, CalendarState::Syncing);

    assert_eq!(rig.cycle(), Duration::from_secs(5 * 60));
    let data = rig.data();
    assert_eq!(data.state, CalendarState::Ok);
    assert!(data.message.is_none() && data.synced_at.is_some());
    // Quarterly planning once, the default calendar's copy, though Work was chosen first.
    assert_eq!(rig.titles(), ["Dentist", "Stand-up", "Gym", "Quarterly planning"]);
    let quarterly = &data.events[3];
    assert_eq!((quarterly.key.as_str(), quarterly.calendar_name.as_str(), quarterly.color.as_deref()), (format!("outlook|{DEFAULT}|qm").as_str(), "Calendar", Some("#0078d4")));
    assert_eq!(data.events[1].color.as_deref(), Some("#f83a22"));

    // The list, Work's calendarView and the default calendar's new round, with their headers.
    let requests = rig.requests();
    assert_eq!(requests.len(), 3, "{requests:?}");
    assert_eq!(requests[0], format!("Get {LIST}?$top=100&$select=id,name,color,hexColor,isDefaultCalendar"));
    assert!(requests[1].starts_with(&format!("Get {}?startDateTime=", work_view())), "{}", requests[1]);
    assert!(requests[1].ends_with(&format!("&$top=100&$select={EVENT_SELECT}")), "{}", requests[1]);
    assert!(requests[2].starts_with(&format!("Get {DELTA}?startDateTime=")) && !requests[2].contains("$select"), "{}", requests[2]);
    for request in &requests[1..] {
        let (from, to) = (query_of(request, "startDateTime").unwrap(), query_of(request, "endDateTime").unwrap());
        assert!(from.ends_with('Z') && to.ends_with('Z') && request.contains("%3A"), "{request}");
        let (from, to) = (parse_instant(&from).unwrap(), parse_instant(&to).unwrap());
        assert_eq!(to - from, (BEFORE_MS + AFTER_MS) as u64);
        assert!(from <= now_ms() - BEFORE_MS as u64 && from + 10 * 60 * 1000 >= now - BEFORE_MS as u64, "{request}");
    }
    let sent = rig.script.sent();
    let graph: Vec<_> = sent.iter().filter(|each| each.path.starts_with("/v1.0/")).collect();
    assert_eq!(graph[0].prefer, Vec::<String>::new());
    for each in &graph[1..] {
        assert_eq!(each.prefer, ["odata.maxpagesize=100", "outlook.timezone=\"UTC\"", "outlook.body-content-type=\"text\""]);
        assert_eq!(each.bearer.as_deref(), Some("access-1"));
    }

    // The cache, as the contract has it.
    let written = rig.written();
    assert_eq!(written["version"], 1);
    assert_eq!(written["calendars"].as_array().unwrap().len(), 3);
    assert_eq!(written["perCalendar"][DEFAULT]["delta"], delta_link("d1"));
    assert_eq!(written["perCalendar"][WORK]["delta"], Value::Null);
    let full_at = written["perCalendar"][DEFAULT]["fullAt"].as_u64().unwrap();
    assert!(full_at >= now);
    assert_eq!(written["perCalendar"][DEFAULT]["events"].as_array().unwrap().len(), 3);
    assert_eq!(written["perCalendar"][WORK]["events"].as_array().unwrap().len(), 2);
    assert!(written["syncedAt"].is_u64());

    // Then the default calendar's changes by its delta link, and Work read again whole; no list.
    assert_eq!(rig.cycle(), Duration::from_secs(5 * 60));
    let requests = rig.requests();
    assert_eq!(requests.len(), 5, "{requests:?}");
    assert!(requests[3].starts_with(&format!("Get {}?startDateTime=", work_view())));
    assert_eq!(requests[4], format!("Get {DELTA}?$deltatoken=d1"));
    // Moved; Work's copy of the removed one shows now; the new one; Gym went out of the window.
    assert_eq!(rig.titles(), ["Dentist, moved", "Stand-up", "New one", "Quarterly planning"]);
    assert_eq!(rig.data().events[3].key, format!("outlook|{WORK}|qw"));
    let written = rig.written();
    assert_eq!(written["perCalendar"][DEFAULT]["delta"], delta_link("d2"));
    // Neither was read in full by the hour's measure.
    assert_eq!(written["perCalendar"][DEFAULT]["fullAt"].as_u64(), Some(full_at));
    assert_eq!(written["perCalendar"][WORK]["fullAt"].as_u64(), Some(full_at));
    // The event opens at its Outlook page (a personal account).
    assert_eq!(rig.engine().event_link(&format!("outlook|{DEFAULT}|m1")).unwrap(), "https://outlook.live.com/calendar/item/m1");

    // The pages heard each change once, the last being what they show.
    assert_eq!(rig.states(), ["syncing", "ok", "syncing", "ok"]);
    assert_eq!(rig.heard().last().unwrap(), &serde_json::to_value(rig.data()).unwrap());

    // A new start shows what was read, before reading anything.
    let again = rig_in(rig.dir.clone(), Arc::new(Script::new()), Some(&every), &[WORK, DEFAULT]);
    assert_eq!(again.data().state, CalendarState::Syncing);
    assert_eq!(again.titles(), ["Dentist, moved", "Stand-up", "New one", "Quarterly planning"]);
    assert!(again.data().synced_at.is_some());
}

#[test]
fn a_delta_link_microsoft_no_longer_takes_starts_a_new_round() {
    let now = now();
    for (name, refused) in [
        ("410", script::error(410, "syncStateNotFound", "The sync state generation is not found.")),
        ("400", script::error(400, "BadRequest", "Invalid delta token.")),
        ("sync-state", script::error(412, "syncStateNotFound", "The delta token is expired or invalid.")),
    ] {
        let script = scripted().on(
            Method::Get,
            DELTA,
            vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1"), refused, round(vec![event("m1", "Dentist", now + 2 * HOUR), event("m2", "Lunch", now + 5 * HOUR)], "d2")],
        );
        let rig = rigged(&format!("refused-{name}"), script, Some(&testing::every_scope()), &[DEFAULT]);
        rig.cycle();
        let first_full = rig.written()["perCalendar"][DEFAULT]["fullAt"].as_u64().unwrap();
        rig.cycle();
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::Ok, None), "{name}");
        assert_eq!(rig.titles(), ["Dentist", "Lunch"], "{name}");
        let deltas: Vec<String> = rig.requests().into_iter().filter(|each| each.contains(DELTA)).collect();
        assert_eq!(deltas.len(), 3, "{name}: {deltas:?}");
        assert!(deltas[1].ends_with("?$deltatoken=d1") && deltas[2].contains("?startDateTime="), "{name}: {deltas:?}");
        assert_eq!(rig.written()["perCalendar"][DEFAULT]["delta"], delta_link("d2"));
        assert!(rig.written()["perCalendar"][DEFAULT]["fullAt"].as_u64().unwrap() >= first_full);
    }

    // A delta link of another run's Graph is never followed: a new round instead.
    let script = scripted().on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]);
    let rig = rigged("elsewhere", script, Some(&testing::every_scope()), &[DEFAULT]);
    rig.cycle();
    rig.engine().lock().cache.per_calendar.get_mut(DEFAULT).unwrap().delta = Some("https://graph.microsoft.com/v1.0/me/calendarView/delta?$deltatoken=x".into());
    rig.cycle();
    assert_eq!(rig.data().state, CalendarState::Ok);
    let paths = rig.script.paths();
    assert!(paths.iter().all(|path| !path.contains("graph.microsoft.com")), "{paths:?}");
    assert!(rig.requests().last().unwrap().starts_with(&format!("Get {DELTA}?startDateTime=")));
}

#[test]
fn reads_stop_at_their_page_limits() {
    let now = now();
    // Changes over more than four pages: a new round is cheaper.
    let script = scripted().on(
        Method::Get,
        DELTA,
        vec![
            round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1"),
            more(vec![], "me/calendarView/delta?$skiptoken=p1"),
            more(vec![], "me/calendarView/delta?$skiptoken=p2"),
            more(vec![], "me/calendarView/delta?$skiptoken=p3"),
            more(vec![], "me/calendarView/delta?$skiptoken=p4"),
            round(vec![event("m1", "Dentist", now + 2 * HOUR), event("m2", "Lunch", now + 5 * HOUR)], "d2"),
        ],
    );
    let rig = rigged("change-pages", script, Some(&testing::every_scope()), &[DEFAULT]);
    rig.cycle();
    rig.cycle();
    let deltas: Vec<String> = rig.requests().into_iter().filter(|each| each.contains(DELTA)).collect();
    assert_eq!(deltas.len(), 6, "{deltas:?}");
    assert!(deltas[1].ends_with("$deltatoken=d1"));
    assert_eq!(deltas[2..5].iter().filter(|each| each.contains("$skiptoken=")).count(), 3);
    assert!(deltas[5].contains("?startDateTime="), "{deltas:?}");
    assert_eq!(rig.titles(), ["Dentist", "Lunch"]);
    assert_eq!(rig.written()["perCalendar"][DEFAULT]["delta"], delta_link("d2"));

    // A round of more than 20 pages, a calendarView of more than 10 and a list of
    // more than 10: what was read is shown, and the round starts again next time.
    let script = Script::new()
        .on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-2")])
        .on(Method::Get, LIST, vec![script::ok(json!({ "value": calendars_json(), "@odata.nextLink": format!("{BASE}/v1.0/me/calendars?$top=100&$skiptoken=x") }))])
        .on(Method::Get, DELTA, vec![more(vec![event("m1", "Dentist", now + 2 * HOUR)], "me/calendarView/delta?$skiptoken=p")])
        .on(Method::Get, &work_view(), vec![more(vec![event("w1", "Stand-up", now + 4 * HOUR)], &format!("me/calendars/{}/calendarView?$skiptoken=w", segment(WORK)))]);
    let rig = rigged("limits", script, Some(&testing::every_scope()), &[DEFAULT, WORK]);
    rig.cycle();
    assert_eq!((rig.asked(LIST), rig.asked(DELTA), rig.asked(&work_view())), (10, 20, 10));
    assert_eq!(rig.data().state, CalendarState::Ok);
    assert_eq!(rig.titles(), ["Dentist", "Stand-up"]);
    assert_eq!(rig.engine().lock().cache.calendars.len(), 3);
    assert_eq!(rig.written()["perCalendar"][DEFAULT]["delta"], Value::Null);
    rig.cycle();
    // No delta link was kept: a new round again (and so the list again).
    assert_eq!((rig.asked(LIST), rig.asked(DELTA), rig.asked(&work_view())), (20, 40, 20));
    let rounds = rig.requests().into_iter().filter(|each| each.starts_with(&format!("Get {DELTA}?startDateTime="))).count();
    assert_eq!(rounds, 2);
}

#[test]
fn a_missing_calendar_is_said_and_asked_again_with_the_next_full_read() {
    let now = now();
    let script = scripted().on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]).on(
        Method::Get,
        &work_view(),
        vec![view(vec![event("w1", "Stand-up", now + 4 * HOUR)]), script::error(404, "ErrorItemNotFound", "The specified object was not found in the store.")],
    );
    let rig = rigged("gone", script, Some(&testing::every_scope()), &[DEFAULT, WORK]);
    rig.cycle();
    assert_eq!(rig.titles(), ["Dentist", "Stand-up"]);

    rig.cycle();
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(GONE)));
    assert_eq!(rig.titles(), ["Dentist"]);
    assert_eq!(rig.asked(&work_view()), 2);

    // Not asked again within the hour…
    rig.cycle();
    assert_eq!(rig.asked(&work_view()), 2);
    assert_eq!(rig.data().state, CalendarState::Error);
    // …but when calendars are chosen, all of them are read in full.
    rig.engine().choose(rig.handle(), vec![DEFAULT.to_string(), WORK.to_string()]);
    rig.cycle();
    assert_eq!(rig.asked(&work_view()), 3);
    assert!(rig.requests().iter().any(|each| each.starts_with(&format!("Get {DELTA}?startDateTime="))));
    // Choosing only the calendars that are there puts it right.
    rig.engine().choose(rig.handle(), vec![DEFAULT.to_string()]);
    rig.cycle();
    let data = rig.data();
    assert_eq!((data.state, data.message), (CalendarState::Ok, None));
    assert_eq!(rig.titles(), ["Dentist"]);
    assert!(rig.written()["perCalendar"].get(WORK).is_none());
}

#[test]
fn failures_back_off_keep_the_events_and_say_why() {
    let now = now();
    let script = scripted().on_results(Method::Get, DELTA, vec![Ok(round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")), Err("no connection".to_string())]);
    let rig = rigged("offline", script, Some(&testing::every_scope()), &[DEFAULT]);
    rig.cycle();
    assert_eq!(rig.cycle(), Duration::from_secs(30));
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Offline, Some("Could not reach Outlook Calendar: no connection.")));
    assert_eq!(rig.titles(), ["Dentist"]);
    assert_eq!(rig.cycle(), Duration::from_secs(60));
    assert_eq!(rig.cycle(), Duration::from_secs(120));
    assert_eq!(rig.cycle(), Duration::from_secs(300));
    assert_eq!(rig.cycle(), Duration::from_secs(300));
    // A failure stays on show while it is tried again: no "syncing" in between.
    assert_eq!(rig.states(), ["syncing", "ok", "syncing", "offline"]);

    // Each failure with its sentence; none is a missing calendar.
    let limited = Reply { retry_after: Some("0".into()), ..script::error(429, "ApplicationThrottled", "Too many requests") };
    let cases: Vec<(&str, Script, String)> = vec![
        (
            "not-allowed",
            Script::new().on(Method::Post, TOKEN, vec![script::access("a", "r")]).on(Method::Get, LIST, vec![script::error(403, "ErrorAccessDenied", "Access is denied. Check credentials and try again.")]),
            not_allowed_sentence(Api::Calendar),
        ),
        ("mailbox", scripted().on(Method::Get, DELTA, vec![script::error(404, "MailboxNotEnabledForRESTAPI", "The mailbox is either inactive, soft-deleted, or is hosted on-premise.")]), MAILBOX.to_string()),
        ("server", scripted().on(Method::Get, DELTA, vec![script::error(500, "InternalServerError", "x")]), "Outlook Calendar had a problem: it answered 500.".to_string()),
        ("limited", scripted().on(Method::Get, DELTA, vec![limited]), "Outlook Calendar is limiting requests; trying again shortly.".to_string()),
        (
            "rejected",
            scripted().on(Method::Get, DELTA, vec![script::error(422, "UnprocessableEntity", "The request could not be processed")]),
            "Outlook Calendar refused the request (422): The request could not be processed.".to_string(),
        ),
        (
            "link-elsewhere",
            scripted().on(Method::Get, DELTA, vec![script::ok(json!({ "value": [], "@odata.nextLink": "https://evil.example/v1.0/me/calendarView/delta?$skiptoken=x" }))]),
            "Outlook Calendar had a problem: its answer could not be read (a link that leads away from Microsoft Graph).".to_string(),
        ),
    ];
    for (name, script, message) in cases {
        let rig = rigged(&format!("failure-{name}"), script, Some(&testing::every_scope()), &[DEFAULT]);
        assert_eq!(rig.cycle(), Duration::from_secs(30), "{name}");
        let data = rig.data();
        assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(message.as_str())), "{name}");
        assert!(rig.script.paths().iter().all(|path| !path.contains("evil.example")), "{name}");
    }
}

#[test]
fn a_401_from_graph_while_the_sign_in_stands_is_an_error_tried_again_with_the_back_off() {
    let now = now();
    // A 401 even with a fresh access token, twice over; then Graph takes it again.
    let unauthorized = || script::error(401, "InvalidAuthenticationToken", "Access token has expired or is not yet valid.");
    let script = Script::new()
        .on(Method::Post, TOKEN, vec![script::access("a", "r2"), script::access("b", "r3"), script::access("c", "r4"), script::access("d", "r5")])
        .on(Method::Get, LIST, vec![list()])
        .on(Method::Get, DELTA, vec![unauthorized(), unauthorized(), unauthorized(), unauthorized(), round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]);
    let rig = rigged("unauthorized", script, Some(&testing::every_scope()), &[DEFAULT]);
    assert_eq!(rig.cycle(), Duration::from_secs(30));
    let data = rig.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(ACCESS_REFUSED)));
    // The sign-in itself stands: Settings says nothing is wrong with it.
    assert!(rig.auth.status().signed_in && rig.auth.status().problem.is_none());
    // The next read tries again, with the back-off growing as for any error…
    let asked = rig.script.sent().len();
    assert_eq!(rig.cycle(), Duration::from_secs(60));
    assert!(rig.script.sent().len() > asked);
    // …and goes through once Graph takes the access token again.
    assert_eq!(rig.cycle(), Duration::from_secs(5 * 60));
    assert_eq!((rig.data().state, rig.data().message, rig.titles()), (CalendarState::Ok, None, vec!["Dentist".to_string()]));
    assert_eq!(rig.states(), ["syncing", "error", "ok"]);
}

#[test]
fn a_refused_sign_in_stops_the_reads_until_the_next_sign_in() {
    let now = now();
    // Microsoft refusing the refresh token signs Microsoft out: the events read stay on show.
    let script = Script::new()
        .on(Method::Post, TOKEN, vec![script::access("a", "r2"), script::oauth(400, "invalid_grant", 70008)])
        .on(Method::Get, LIST, vec![list()])
        .on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]);
    let refused = rigged("invalid-grant", script, Some(&testing::every_scope()), &[DEFAULT]);
    refused.cycle();
    refused.auth.forget_access(&refused.auth.sign_in_secret().unwrap());
    assert_eq!(refused.cycle(), Timings::default().idle);
    let data = refused.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::SignedOut, Some(MICROSOFT_SIGNED_OUT)));
    assert_eq!(refused.titles(), ["Dentist"]);
    let asked = refused.script.sent().len();
    assert_eq!(refused.cycle(), Timings::default().idle);
    assert_eq!(refused.script.sent().len(), asked, "nothing is asked until the next sign-in");
    assert_eq!(run(refused.engine().calendars(refused.handle())).unwrap_err(), MICROSOFT_SIGNED_OUT);

    // A new sign-in reads again.
    refused.auth.adopt(testing::sign_in("sign-in-2", "refresh-9", &testing::every_scope(), Some(Account::Personal)), Some(("fresh".into(), Duration::from_secs(3599)))).unwrap();
    refused.engine().signed_in(refused.handle());
    assert_eq!(refused.data().state, CalendarState::Syncing);
    assert_eq!(refused.cycle(), Duration::from_secs(5 * 60));
    assert_eq!((refused.data().state, refused.titles()), (CalendarState::Ok, vec!["Dentist".to_string()]));
}

#[test]
fn microsoft_signing_tickpane_out_is_told_at_once_and_nothing_is_asked() {
    let now = now();
    let script = Script::new()
        .on(Method::Post, TOKEN, vec![script::access("a", "r2"), script::oauth(400, "invalid_grant", 70008)])
        .on(Method::Get, LIST, vec![list()])
        .on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]);
    let rig = rigged("auth-changed", script, Some(&testing::every_scope()), &[DEFAULT]);
    rig.cycle();
    assert_eq!(rig.data().state, CalendarState::Ok);
    // Nothing changed for Outlook: the pages hear nothing (seen at the end), and nothing is asked.
    let (heard, asked) = (rig.heard().len(), rig.script.sent().len());
    rig.engine().auth_changed(rig.handle());
    assert_eq!(rig.script.sent().len(), asked);

    // To Do's refresh is refused: Microsoft signed Tickpane out.
    let secret = rig.auth.sign_in_secret().unwrap();
    rig.auth.forget_access(&secret);
    assert!(matches!(run(rig.auth.access(&secret)), Err(MicrosoftFailure::SignedOut)));
    let asked = rig.script.sent().len();
    rig.engine().auth_changed(rig.handle());
    // The pages hear it now, not at Outlook's next read; the events read stay on show.
    rig.until("the pages to be told", || rig.heard().len() > heard);
    let last = rig.heard().last().unwrap().clone();
    assert_eq!((last["state"].as_str(), last["message"].as_str()), (Some("signedOut"), Some(MICROSOFT_SIGNED_OUT)));
    assert_eq!(last["events"].as_array().unwrap().len(), 1);
    assert_eq!(rig.script.sent().len(), asked);
    // The loop was not woken for it: nothing to read.
    assert!(run(async { tokio::time::timeout(Duration::from_millis(20), rig.engine().wake.notified()).await }).is_err());
    // Told twice, the pages hear it once: the next thing they hear is another.
    rig.engine().auth_changed(rig.handle());
    rig.auth.sign_out_local().unwrap();
    rig.engine().signed_out(rig.handle());
    rig.until("the pages to be told of the sign-out", || rig.states().last().unwrap() == "off");
    assert_eq!(rig.states()[heard..], ["signedOut", "off"]);
}

#[test]
fn a_new_sign_in_clears_what_the_last_one_read_and_reads_in_full_at_once() {
    let now = now();
    let script = scripted().on(
        Method::Get,
        DELTA,
        vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1"), round(vec![event("o1", "Another account's meeting", now + 3 * HOUR)], "o1")],
    );
    let every = testing::every_scope();
    let rig = rigged("another-account", script, Some(&every), &[DEFAULT]);
    rig.cycle();
    assert_eq!(rig.titles(), ["Dentist"]);
    assert!(rig.cache_file().exists());

    // Another account signs in: the first one's events leave at once, from the pages and the disk.
    rig.auth.adopt(testing::sign_in("sign-in-2", "refresh-9", &every, Some(Account::Work)), Some(("fresh".into(), Duration::from_secs(3599)))).unwrap();
    rig.engine().signed_in(rig.handle());
    assert!(rig.data().events.is_empty());
    assert!(!rig.cache_file().exists());
    rig.until("the pages to be told", || rig.states().last().unwrap() == "syncing");
    assert_eq!(rig.heard().last().unwrap()["events"], json!([]));
    // The loop is woken, and the list and the calendars are read in full.
    assert!(run(async { tokio::time::timeout(Duration::from_secs(1), rig.engine().wake.notified()).await }).is_ok());
    let before = rig.requests().len();
    rig.cycle();
    assert_eq!(rig.titles(), ["Another account's meeting"]);
    let requests = rig.requests()[before..].to_vec();
    assert!(requests[0].starts_with(&format!("Get {LIST}?")), "{requests:?}");
    assert!(requests[1].starts_with(&format!("Get {DELTA}?startDateTime=")), "{requests:?}");
    assert_eq!(rig.written()["perCalendar"][DEFAULT]["events"][0]["title"], "Another account's meeting");
    // Its events open at a work account's Outlook.
    assert_eq!(rig.engine().event_link(&format!("outlook|{DEFAULT}|o1")).unwrap(), "https://outlook.office365.com/calendar/item/o1");
}

#[test]
fn signing_out_clears_the_events_and_the_cache_and_a_late_read_writes_nothing() {
    let now = now();
    let script = scripted().on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]);
    let rig = rigged("sign-out", script, Some(&testing::every_scope()), &[DEFAULT]);
    rig.cycle();
    assert!(rig.cache_file().exists());
    let (era, cache) = {
        let inner = rig.engine().lock();
        (inner.era, inner.cache.clone())
    };

    rig.auth.sign_out_local().unwrap();
    rig.engine().signed_out(rig.handle());
    assert!(!rig.cache_file().exists());
    assert_eq!(rig.data(), off());
    rig.until("the pages to be told", || rig.states().last().unwrap() == "off");
    assert!(rig.engine().lock().cache.is_empty());
    // What a read begun before the sign-out would write is dropped.
    rig.engine().write_file(era, &cache);
    assert!(!rig.cache_file().exists());
    // The chosen calendars stay for the next sign-in.
    assert_eq!(rig.engine().lock().chosen, [DEFAULT]);
    let asked = rig.script.sent().len();
    assert_eq!(rig.cycle(), Timings::default().idle);
    assert_eq!(rig.script.sent().len(), asked);
}

#[test]
fn what_changes_on_the_main_thread_is_told_to_the_pages_from_another() {
    let rig = rigged("told-from", Script::new(), Some(&testing::every_scope()), &[DEFAULT]);
    // Which threads tell the pages: a listener runs in the one that sends.
    let told: Arc<StdMutex<Vec<std::thread::ThreadId>>> = Arc::default();
    let sink = told.clone();
    rig.app.listen_any(EVENTS_EVENT, move |_| sink.lock().unwrap().push(std::thread::current().id()));
    let (engine, app) = (rig.engine(), rig.handle());
    let changes: [(&str, &dyn Fn()); 4] = [
        ("calendars chosen", &|| engine.choose(app, vec![DEFAULT.to_string(), WORK.to_string()])),
        ("signed in", &|| engine.signed_in(app)),
        ("the sign-in changed", &|| engine.auth_changed(app)),
        ("signed out", &|| {
            rig.auth.sign_out_local().unwrap();
            engine.signed_out(app);
        }),
    ];
    for (what, change) in changes {
        // Whatever they heard last, there is something to tell.
        engine.lock().sent = None;
        told.lock().unwrap().clear();
        change();
        rig.until(what, || !told.lock().unwrap().is_empty());
        assert_ne!(told.lock().unwrap()[0], std::thread::current().id(), "{what}");
    }
    rig.until("the pages to have it as it is", || rig.heard().last() == Some(&serde_json::to_value(rig.data()).unwrap()));
}

#[test]
fn a_sign_in_without_calendar_has_no_use_for_an_old_cache_and_odd_caches_are_ignored() {
    let dir = folder("old-cache");
    let mut cache = Cache::empty();
    cache.calendars = calendars_json().as_array().unwrap().iter().filter_map(calendar_of).collect();
    let events = vec![put(timed("m1", "2026-11-12T15:00:00.0000000", "2026-11-12T16:00:00.0000000"), Some(Account::Personal))];
    cache.per_calendar.insert(DEFAULT.to_string(), PerCalendar { delta: Some(delta_link("d1")), full_at: 1, events });
    cache.synced_at = Some(1);
    save_cache(&dir.join(CACHE_FILE), &cache).unwrap();
    // It reads back as it was written.
    assert_eq!(load_cache(&dir.join(CACHE_FILE)), cache);
    let rig = rig_in(dir, Arc::new(Script::new()), Some(TASKS_SCOPE), &[DEFAULT]);
    rig.cycle();
    assert!(!rig.cache_file().exists());
    assert!(rig.script.sent().is_empty());

    // A cache of another version, or unreadable, is not used.
    let dir = folder("odd-cache");
    fs::write(dir.join(CACHE_FILE), r#"{"version":2,"calendars":[],"perCalendar":{}}"#).unwrap();
    assert!(load_cache(&dir.join(CACHE_FILE)).is_empty());
    fs::write(dir.join(CACHE_FILE), "not json").unwrap();
    assert_eq!(load_cache(&dir.join(CACHE_FILE)), Cache::empty());
    assert_eq!(load_cache(&dir.join("missing.json")), Cache::empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn refresh_asks_for_a_read_at_most_every_30_seconds() {
    let script = scripted().on(Method::Get, DELTA, vec![round(vec![], "d1")]);
    let rig = rigged("refresh", script, Some(&testing::every_scope()), &[DEFAULT]);
    assert!(rig.engine().refresh());
    rig.cycle();
    assert!(!rig.engine().refresh());
    if let Some(long_ago) = Instant::now().checked_sub(Duration::from_secs(31)) {
        rig.engine().lock().read_started = Some(long_ago);
        assert!(rig.engine().refresh());
    }
}

#[test]
fn an_event_opens_only_at_its_outlook_page() {
    let now = now();
    let mut work_link = event("m1", "Dentist", now + 2 * HOUR);
    work_link["webLink"] = json!("https://outlook.office365.com/owa/?itemid=m1&exvsurl=1&path=/calendar/item");
    let mut elsewhere = event("m2", "Elsewhere", now + 3 * HOUR);
    elsewhere["webLink"] = json!("https://evil.example/owa/?itemid=m2");
    let script = Arc::new(scripted().on(Method::Get, DELTA, vec![round(vec![work_link, elsewhere], "d1")]));
    // An account whose kind is not known: Graph's webLink says which Outlook.
    let every = testing::every_scope();
    let rig = rig_as(folder("links"), script, Some((&every, None)), &[DEFAULT]);
    rig.cycle();
    let data = rig.data();
    assert!(data.events[0].has_link && !data.events[1].has_link);
    let key = |id: &str| format!("outlook|{DEFAULT}|{id}");
    assert_eq!(rig.engine().event_link(&key("m1")).unwrap(), "https://outlook.office365.com/calendar/item/m1");
    assert_eq!(rig.engine().event_link(&key("m2")).unwrap_err(), NO_LINK);
    assert_eq!(rig.engine().event_link(&key("m3")).unwrap_err(), NOT_THERE);
    assert_eq!(rig.engine().event_link(&format!("outlook|{WORK}|m1")).unwrap_err(), NOT_THERE);
    // Keys without the prefix are Google's, never Outlook's.
    assert_eq!(rig.engine().event_link(&format!("{DEFAULT}|m1")).unwrap_err(), NOT_THERE);
    assert_eq!(rig.engine().event_link("m1").unwrap_err(), NOT_THERE);
    // A link changed in the cache by hand is checked again.
    rig.engine().lock().cache.per_calendar.get_mut(DEFAULT).unwrap().events[0].link = Some("https://evil.example/calendar/item/m1".into());
    assert_eq!(rig.engine().event_link(&key("m1")).unwrap_err(), NO_LINK);
    assert!(!rig.data().events[0].has_link);

    // A work or school account opens outlook.office365.com, whatever the webLink.
    let script = Arc::new(scripted().on(Method::Get, DELTA, vec![round(vec![event("m1", "Dentist", now + 2 * HOUR)], "d1")]));
    let work = rig_as(folder("links-work"), script, Some((&every, Some(Account::Work))), &[DEFAULT]);
    work.cycle();
    assert_eq!(work.engine().event_link(&key("m1")).unwrap(), "https://outlook.office365.com/calendar/item/m1");
}

#[test]
fn settings_reads_the_list_now_and_is_told_what_stands_in_the_way() {
    let renamed = json!({ "value": [
        { "id": WORK, "name": "Office", "color": "lightPink", "hexColor": "", "isDefaultCalendar": false },
        { "id": DEFAULT, "name": "Calendar", "color": "auto", "hexColor": "#0078d4", "isDefaultCalendar": true }
    ]});
    let script = Script::new().on(Method::Post, TOKEN, vec![script::access("a", "r")]).on(Method::Get, LIST, vec![list(), script::ok(renamed)]);
    let rig = rigged("settings", script, Some(&testing::every_scope()), &[DEFAULT]);
    let infos = run(rig.engine().calendars(rig.handle())).unwrap();
    assert_eq!(
        serde_json::to_value(&infos).unwrap(),
        json!([
            { "id": WORK, "name": "Work calendar", "color": "#f83a22", "primary": false, "chosen": false, "writable": false },
            { "id": DEFAULT, "name": "Calendar", "color": "#0078d4", "primary": true, "chosen": true, "writable": false },
            { "id": BIRTHDAYS, "name": "Birthdays", "color": "#70ad47", "primary": false, "chosen": false, "writable": false }
        ])
    );
    let infos = run(rig.engine().calendars(rig.handle())).unwrap();
    assert_eq!((infos.len(), infos[0].name.as_str(), infos[0].color.as_deref()), (2, "Office", Some("#e86c9a")));
    assert_eq!(rig.requests(), vec![format!("Get {LIST}?$top=100&$select=id,name,color,hexColor,isDefaultCalendar"); 2]);
    assert_eq!(rig.written()["calendars"][0]["name"], "Office");
    // The pages heard of it (a calendar's name or colour may have changed).
    assert!(!rig.heard().is_empty());

    let tasks_only = rigged("settings-no-calendar", Script::new(), Some(TASKS_SCOPE), &[DEFAULT]);
    assert_eq!(run(tasks_only.engine().calendars(tasks_only.handle())).unwrap_err(), not_allowed_sentence(Api::Calendar));
    let nobody = rigged("settings-nobody", Script::new(), None, &[DEFAULT]);
    assert_eq!(run(nobody.engine().calendars(nobody.handle())).unwrap_err(), SIGN_IN_FIRST);
    assert!(nobody.script.sent().is_empty() && tasks_only.script.sent().is_empty());
}

#[test]
fn a_full_read_comes_every_hour_on_a_new_day_and_for_the_default_calendar_without_a_delta_link() {
    let day_of = |ms: u64| Some((ms / (24 * HOUR)) as i64);
    let fresh = PerCalendar { delta: Some("d".into()), full_at: 10 * HOUR, events: Vec::new() };
    assert!(!full_due(Some(&fresh), true, 10 * HOUR + 59 * 60 * 1000, HOUR, day_of));
    assert!(full_due(Some(&fresh), true, 11 * HOUR, HOUR, day_of));
    assert!(full_due(None, false, 10 * HOUR, HOUR, day_of));
    // The default calendar without a delta link starts a round; another calendar never has one.
    let untracked = PerCalendar { delta: None, ..fresh.clone() };
    assert!(full_due(Some(&untracked), true, 10 * HOUR + 60 * 1000, HOUR, day_of));
    assert!(!full_due(Some(&untracked), false, 10 * HOUR + 60 * 1000, HOUR, day_of));
    // The clock went back.
    assert!(full_due(Some(&fresh), true, 9 * HOUR, HOUR, day_of));
    // Midnight passed (by the PC's date), though less than an hour ago.
    let late = PerCalendar { full_at: 24 * HOUR - 10 * 60 * 1000, ..fresh.clone() };
    assert!(full_due(Some(&late), true, 24 * HOUR + 60 * 1000, HOUR, day_of));
    assert!(!full_due(Some(&late), true, 24 * HOUR - 60 * 1000, HOUR, day_of));
    // The PC's own date is read, within a day of UTC's.
    let today = local_day(now_ms()).unwrap();
    assert!((today - (now_ms() / (24 * HOUR)) as i64).abs() <= 1);

    // A plan: a forced one reads everything and the list; a gone calendar waits for the hour.
    let inner = |full_wanted: bool| Inner {
        chosen: vec![DEFAULT.to_string(), WORK.to_string(), BIRTHDAYS.to_string()],
        cache: Cache {
            calendars: calendars_json().as_array().unwrap().iter().filter_map(calendar_of).collect(),
            per_calendar: [(DEFAULT.to_string(), fresh.clone()), (WORK.to_string(), untracked.clone())].into_iter().collect(),
            ..Cache::empty()
        },
        phase: Phase::Ok,
        message: None,
        failures: 0,
        full_wanted,
        listed: true,
        era: 0,
        generation: 0,
        gone: [(BIRTHDAYS.to_string(), 10 * HOUR)].into_iter().collect(),
        read_started: None,
        sent: None,
    };
    let planned = |id: &str, full: bool, delta: Option<&str>| Planned { id: id.to_string(), full, delta: delta.map(str::to_string) };
    let plan = plan_of(&inner(false), "s".into(), Some(Account::Personal), 10 * HOUR + 60 * 1000, HOUR, day_of);
    assert_eq!(plan.calendars, [planned(DEFAULT, false, Some("d")), planned(WORK, false, None)]);
    assert!(!plan.list && !plan.forced);
    assert_eq!(plan.account, Some(Account::Personal));
    let plan = plan_of(&inner(true), "s".into(), None, 10 * HOUR + 60 * 1000, HOUR, day_of);
    assert_eq!(plan.calendars, [planned(DEFAULT, true, None), planned(WORK, true, None), planned(BIRTHDAYS, true, None)]);
    assert!(plan.list && plan.forced);
    let plan = plan_of(&inner(false), "s".into(), None, 11 * HOUR + 60 * 1000, HOUR, day_of);
    assert_eq!(plan.calendars, [planned(DEFAULT, true, None), planned(WORK, true, None), planned(BIRTHDAYS, true, None)]);
    assert!(plan.list);
}

#[test]
fn the_pages_get_camel_case_and_the_failures_are_said_as_sentences() {
    let data = CalendarData { events: Vec::new(), state: CalendarState::SignedOut, message: Some(MICROSOFT_SIGNED_OUT.into()), synced_at: Some(5) };
    assert_eq!(serde_json::to_value(&data).unwrap(), json!({ "events": [], "state": "signedOut", "message": MICROSOFT_SIGNED_OUT, "syncedAt": 5 }));
    assert_eq!(describe(&ApiError::Server("it answered 503".into())), "Outlook Calendar had a problem: it answered 503.");
    assert_eq!(describe(&ApiError::Rejected { status: 400, message: "Bad Request".into() }), "Outlook Calendar refused the request (400): Bad Request.");
    assert_eq!(describe(&ApiError::Network("no connection".into())), "Could not reach Outlook Calendar: no connection.");
    assert_eq!(describe(&ApiError::Unauthorized), MICROSOFT_SIGNED_OUT);
    assert_eq!(describe(&ApiError::Setup("Do this.".into())), "Do this.");
    assert_eq!(describe(&ApiError::RateLimited(Some(3))), "Outlook Calendar is limiting requests; trying again shortly.");
    // The log has kinds, never words from Microsoft.
    assert_eq!(kind_of(&ApiError::Rejected { status: 404, message: "Secret title".into() }), "refused, 404");
    assert_eq!(error_word(&ApiError::Setup("x".into())), "setup");
    assert_eq!(event_key("AAMk=", "AAMkE="), "outlook|AAMk=|AAMkE=");
    assert!(event_key("a", "b").starts_with(KEY_PREFIX));
}
