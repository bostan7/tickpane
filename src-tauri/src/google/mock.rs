//! The Google sign-in and Google Tasks end to end against the mock
//! (`tools/mock-google.mjs`). Ignored by default, so that `cargo test` stays
//! offline. To run it:
//!
//! ```text
//! node tools/mock-google.mjs 8789
//! TICKPANE_GOOGLE_API_BASE=http://127.0.0.1:8789 cargo test --offline -- --ignored google_mock
//! ```
//!
//! It refuses any address but this PC's own: it never reaches Google. The
//! sign-in is in memory only (`MemoryStore`), never in Credential Manager.
//!
//! `calendar_mock_end_to_end` does the same for Google Calendar's events
//! (`calendar::CalendarEngine` on Tauri's mock runtime), reads and, since
//! milestone 15, writes of the user's own events (only ever the mock's),
//! with `If-Match` refused for an event changed elsewhere since it was read:
//!
//! ```text
//! TICKPANE_GOOGLE_API_BASE=http://127.0.0.1:8789 cargo test --offline -- --ignored calendar_mock
//! ```
//!
//! `google_mock_lost_add` does the same for an add whose answer is lost and
//! the search for the task it made (`find_added`), and for Google that cannot
//! be reached at all.
//!
//! They all use the one mock and count its requests, so to run them together
//! add `--test-threads=1` (`-- --ignored --test-threads=1 google::mock`).

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::Manager;

use super::calendar::{CalendarEvent, CalendarProvider, EventTime};
use super::http::{Http, Pace, NO_MOCK};
use super::oauth::{self, Outcome, SignIn};
use super::{client_entry, sign_in_entry, GoogleAuth, GoogleUrls, CLIENT_REFUSED, GOOGLE_SIGNED_OUT, REVOKE_FAILED};
use crate::calendar::{CalendarEngine, CalendarState, EventEdit, NewEvent, CACHE_FILE, CHANGED_ELSEWHERE, GONE, NOT_YOURS, WRITE_OFFLINE};
use crate::credentials::MemoryStore;
use crate::links;
use crate::source::google_tasks::GoogleTasksSource;
use crate::source::model::{civil_from_days, days_from_civil, format_instant, parse_instant, ApiError, DueInput, Task, FULL_SYNC_TOKEN};
use crate::source::{Change, NewTask, Source};

const CLIENT_ID: &str = "test-client.apps.googleusercontent.com";
const CLIENT_SECRET: &str = "test-secret";

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// The mock's address, from TICKPANE_GOOGLE_API_BASE; only one on this PC.
fn base() -> String {
    let base = std::env::var("TICKPANE_GOOGLE_API_BASE").expect("set TICKPANE_GOOGLE_API_BASE to the mock's address, such as http://127.0.0.1:8789");
    let base = base.trim().trim_end_matches('/').to_string();
    assert!(base.starts_with("http://127.0.0.1:"), "the mock runs on this PC, at 127.0.0.1; {base} is somewhere else");
    base
}

struct Mock {
    base: String,
    http: reqwest::Client,
}

impl Mock {
    fn control(&self, operation: &str, query: &[(&str, &str)]) -> Value {
        run(async {
            let response = self.http.get(format!("{}/control/{operation}", self.base)).query(query).send().await.expect("the mock is not running");
            assert!(response.status().is_success(), "/control/{operation} answered {}", response.status());
            response.json::<Value>().await.unwrap()
        })
    }

    fn state(&self) -> Value {
        self.control("state", &[])
    }

    /// The API requests the mock has had, as its log shows them (secrets masked).
    fn log(&self) -> Vec<Value> {
        self.control("log", &[]).as_array().cloned().unwrap_or_default()
    }

    fn auth(&self, store: &Arc<MemoryStore>) -> Arc<GoogleAuth> {
        Arc::new(GoogleAuth::with_transport(store.clone(), true, Ok(GoogleUrls::stand_in(&self.base)), Arc::new(Http::new().unwrap()), Pace::GOOGLE))
    }

    /// Plays the browser for a sign-in: the consent page (which the mock
    /// answers with a redirect at once), then the redirect to the listener.
    /// Returns how the sign-in ended and the page the browser was shown.
    fn sign_in(&self, auth: &Arc<GoogleAuth>, tasks: bool, calendar: bool) -> (Outcome, String) {
        self.sign_in_then(auth, tasks, calendar, false, || {})
    }

    /// As `sign_in`, with `calendar_write` also asked for and `after` run once
    /// the browser has its page back.
    fn sign_in_then(&self, auth: &Arc<GoogleAuth>, tasks: bool, calendar: bool, calendar_write: bool, after: impl FnOnce()) -> (Outcome, String) {
        let pending = run(SignIn::start(auth.clone(), tasks, calendar, calendar_write)).unwrap();
        let consent = pending.url().to_string();
        assert!(consent.starts_with(&format!("{}/o/oauth2/v2/auth?", self.base)), "{consent}");
        let browser = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).build().unwrap();
        run(async {
            let play = async {
                let answer = browser.get(&consent).send().await.expect("the consent page");
                assert_eq!(answer.status().as_u16(), 302, "the consent page did not send the browser back");
                let back = answer.headers()["location"].to_str().unwrap().to_string();
                assert!(back.starts_with("http://127.0.0.1:"), "{back}");
                let page = browser.get(&back).send().await.expect("the listener").text().await.unwrap();
                after();
                page
            };
            let (outcome, page) = tokio::join!(pending.finish(), play);
            (outcome, page)
        })
    }
}

fn list_id(state: &Value, title: &str) -> String {
    state["lists"].as_array().unwrap().iter().find(|list| list["title"] == title).unwrap_or_else(|| panic!("no list {title}"))["id"].as_str().unwrap().to_string()
}

/// A task of the mock's state by its title.
fn task<'a>(state: &'a Value, title: &str) -> &'a Value {
    state["tasks"].as_array().unwrap().iter().find(|task| task["title"] == title).unwrap_or_else(|| panic!("no task {title}"))
}

fn find<'a>(tasks: &'a [Task], content: &str) -> &'a Task {
    tasks.iter().find(|task| task.content == content).unwrap_or_else(|| panic!("no task {content}"))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn day(date: &str) -> DueInput {
    DueInput { date: date.to_string(), timezone: None, string: None, lang: None, is_recurring: false }
}

fn setup(result: Result<impl std::fmt::Debug, ApiError>) -> String {
    match result {
        Err(ApiError::Setup(message)) => message,
        other => panic!("expected something to change in Settings, got {other:?}"),
    }
}

fn failed(outcome: Outcome) -> String {
    match outcome {
        Outcome::Failed(message) => message,
        Outcome::Done(_) => panic!("signed in, where it should have failed"),
        Outcome::Cancelled | Outcome::Superseded => panic!("stopped, where it should have failed"),
    }
}

#[test]
#[ignore = "needs the Google mock: node tools/mock-google.mjs 8789, and TICKPANE_GOOGLE_API_BASE"]
fn google_mock_end_to_end() {
    let mock = Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() };
    mock.control("reset", &[]);
    let start = mock.state();
    let (my_tasks, work, shopping) = (list_id(&start, "My Tasks"), list_id(&start, "Work"), list_id(&start, "Shopping"));

    // ------------------------------------------------ signing in
    let store = Arc::new(MemoryStore::default());
    let auth = mock.auth(&store);
    auth.save_client(CLIENT_ID, CLIENT_SECRET).unwrap();
    let (outcome, page) = mock.sign_in(&auth, true, true);
    let Outcome::Done(signed_in) = outcome else { panic!("not signed in: {page}") };
    assert!(page.contains("Tickpane is signed in to Google."), "{page}");
    assert!(signed_in.granted.tasks && signed_in.granted.calendar);
    let secret = signed_in.secret;
    assert_eq!(store.secret(sign_in_entry(true)).as_deref(), Some(secret.as_str()));
    let status = auth.status();
    assert!(status.signed_in && status.tasks_allowed && status.calendar_allowed && !status.signing_in && status.problem.is_none());
    // Nothing of the sign-in in what the pages see.
    let shown = serde_json::to_string(&status).unwrap();
    let refresh_token = super::SignInEntry::read(&secret).unwrap().refresh_token;
    assert!(!shown.contains(CLIENT_SECRET) && !shown.contains(&refresh_token), "{shown}");

    // ------------------------------------------------ reading
    let source = GoogleTasksSource::new(auth.clone());
    let full = run(source.check(&secret)).unwrap().expect("connecting reads everything");
    assert!(full.full_sync);
    let names: Vec<&str> = full.projects.iter().map(|project| project.name.as_str()).collect();
    assert_eq!(names, ["My Tasks", "Work", "Shopping"]);
    assert!(full.projects[0].inbox_project && !full.projects[1].inbox_project);
    // Every open task of every list, My Tasks over two pages of 100.
    for list in start["lists"].as_array().unwrap() {
        let id = list["id"].as_str().unwrap();
        let open = full.tasks.iter().filter(|task| task.project_id.as_deref() == Some(id)).count();
        assert_eq!(open as u64, list["open"].as_u64().unwrap(), "{}", list["title"]);
    }
    assert!(full.tasks.iter().filter(|task| task.project_id.as_deref() == Some(my_tasks.as_str())).count() > 100);
    assert!(full.tasks.iter().all(|task| !task.checked && !task.is_deleted));
    // Subtasks, notes and dates as Google keeps them: the date with no time-zone shift.
    let camera = find(&full.tasks, "Charge the camera");
    assert_eq!(camera.parent_id.as_deref(), Some(find(&full.tasks, "Pack the bags").id.as_str()));
    let article = find(&full.tasks, "Read the article about sleep");
    assert!(article.description.contains("Nu uita să notezi ideile principale"), "{}", article.description);
    let bill = find(&full.tasks, "Pay the electricity bill");
    assert_eq!(bill.due.as_ref().unwrap().date, task(&start, "Pay the electricity bill")["due"].as_str().unwrap()[..10]);
    assert!(bill.due.as_ref().unwrap().datetime.is_none());

    // Changes made elsewhere come in the next read, completed and deleted ones included.
    let call_mum = task(&start, "Call mum")["id"].as_str().unwrap().to_string();
    let vendor = task(&start, "Reply to the vendor email")["id"].as_str().unwrap().to_string();
    let plants = task(&start, "Water the plants")["id"].as_str().unwrap().to_string();
    mock.control("edit", &[("id", &call_mum), ("title", "Call mum about Sunday")]);
    mock.control("complete", &[("id", &vendor)]);
    mock.control("delete", &[("id", &plants)]);
    mock.control("add", &[("list", "Shopping"), ("title", "Batteries"), ("due", "+1")]);
    let changes = run(source.sync(&secret, &full.sync_token)).unwrap();
    assert!(!changes.full_sync);
    assert_eq!(find(&changes.tasks, "Call mum about Sunday").id, call_mum);
    assert!(changes.tasks.iter().any(|each| each.id == vendor && each.checked));
    assert!(changes.tasks.iter().any(|each| each.id == plants && each.is_deleted));
    assert_eq!(find(&changes.tasks, "Batteries").project_id.as_deref(), Some(shopping.as_str()));

    // ------------------------------------------------ writing
    let state = mock.state();
    let trip = task(&state, "Plan the weekend trip")["id"].as_str().unwrap().to_string();
    let bins = task(&state, "Take out the bins")["id"].as_str().unwrap().to_string();
    let report = task(&state, "Send the monthly report")["id"].as_str().unwrap().to_string();
    let changes = [
        Change::close(&trip),
        Change::update(&report, Some("Send the monthly report to Ana"), Some("Attach the chart."), None, Some(Some(&day("2026-12-01")))).unwrap(),
        Change::move_to_project(&call_mum, &work),
        Change::move_to_project(&bins, &work),
        Change::update(&report, None, None, Some(4), None).unwrap(),
        Change::update(&report, Some(&"x".repeat(1_025)), None, None, None).unwrap(),
    ];
    let (delta, refused) = run(source.apply(&secret, FULL_SYNC_TOKEN, &changes)).unwrap();
    assert!(delta.writes_only);
    let state = mock.state();
    // Closing the trip closed its subtasks too, at every depth.
    for title in ["Plan the weekend trip", "Book a hotel", "Pack the bags", "Charge the camera"] {
        assert_eq!(task(&state, title)["status"], "completed", "{title}");
    }
    assert!(delta.tasks.iter().filter(|each| each.checked).count() >= 4);
    let renamed = task(&state, "Send the monthly report to Ana");
    assert_eq!((renamed["notes"].as_str(), renamed["due"].as_str()), (Some("Attach the chart."), Some("2026-12-01T00:00:00.000Z")));
    assert_eq!(task(&state, "Call mum about Sunday")["list"], work.as_str());
    // Google refuses a repeating task in another list; what it cannot hold is refused before sending.
    assert_eq!(refused.len(), 3);
    assert!(!refused.made_here(changes[3].id()) && !refused[changes[3].id()].is_empty());
    assert_eq!(task(&state, "Take out the bins")["list"], my_tasks.as_str());
    assert_eq!(refused[changes[4].id()], "Google Tasks has no priorities.");
    assert_eq!(refused[changes[5].id()], "Google Tasks keeps names up to 1024 characters.");
    // Taking the completion back: the subtasks it closed come back with it.
    run(source.send(&secret, &[Change::uncomplete(&trip)])).unwrap();
    let back = &mock.state();
    for title in ["Plan the weekend trip", "Book a hotel", "Pack the bags", "Charge the camera"] {
        assert_eq!(task(back, title)["status"], "needsAction", "{title}");
        assert!(task(back, title).get("completed").is_none(), "{title}");
    }

    // Adding: to the chosen list, or Google's default one.
    let added = run(source.add(&secret, NewTask { text: "Book the venue".into(), due: Some(day("2026-12-03")), project_id: Some(work.clone()), ..NewTask::default() }, "key")).unwrap().unwrap();
    assert_eq!((added.project_id.as_deref(), added.due.as_ref().map(|due| due.date.as_str())), (Some(work.as_str()), Some("2026-12-03")));
    let plain = run(source.add(&secret, NewTask { text: "Buy stamps".into(), due: None, project_id: None, ..NewTask::default() }, "key")).unwrap().unwrap();
    assert_eq!(plain.project_id.as_deref(), Some(my_tasks.as_str()));
    let state = mock.state();
    assert_eq!(task(&state, "Book the venue")["list"], work.as_str());
    assert_eq!(task(&state, "Buy stamps")["list"], my_tasks.as_str());

    // Done today: what was completed in the window, here or elsewhere, by Google's time.
    let done = run(source.completed_between(&secret, now_ms() - 24 * 60 * 60 * 1000, now_ms() + 60_000)).unwrap();
    let names: Vec<&str> = done.iter().map(|each| each.task.content.as_str()).collect();
    for title in ["Reply to Dana's message", "Take the vitamins", "Reply to the vendor email"] {
        assert!(names.contains(&title), "{title} in {names:?}");
    }
    assert!(!names.contains(&"Book the flights"), "two days ago: {names:?}");
    assert!(!names.contains(&"Book a hotel"), "reopened with the trip: {names:?}");
    assert!(done.iter().all(|each| each.completed_at.is_some()));

    // ------------------------------------------------ what Google can refuse
    let fresh = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    mock.control("fail", &[("api", "tasks"), ("mode", "disabled")]);
    assert!(setup(run(source.sync(&secret, &fresh.sync_token))).starts_with("The Google Tasks API is not turned on"));
    mock.control("fail", &[("api", "tasks"), ("mode", "scope")]);
    assert!(setup(run(source.sync(&secret, &fresh.sync_token))).starts_with("Google Tasks was not allowed when you signed in."));
    // A 401 gets a fresh access token, and a rate limit is waited out.
    mock.control("fail", &[("api", "tasks"), ("mode", "unauthorized")]);
    mock.control("fail", &[("api", "tasks"), ("mode", "ratelimit")]);
    assert!(!run(source.sync(&secret, &fresh.sync_token)).unwrap().full_sync);
    // A list deleted elsewhere: the incremental read finds it gone and reads everything.
    mock.control("delete-list", &[("id", &shopping)]);
    let without = run(source.sync(&secret, &fresh.sync_token)).unwrap();
    assert!(without.full_sync);
    assert_eq!(without.projects.len(), 2);

    // ------------------------------------------------ Google refusing the sign-in
    mock.control("expire-refresh", &[]);
    auth.forget_access(&secret);
    assert!(matches!(run(source.sync(&secret, FULL_SYNC_TOKEN)), Err(ApiError::Unauthorized)));
    assert_eq!(auth.status().problem.as_deref(), Some(GOOGLE_SIGNED_OUT));
    assert!(!auth.status().signed_in);

    // ------------------------------------------------ sign-ins that do not go through
    for (mode, tasks, calendar, expected) in [
        ("deny", true, true, oauth::DENIED),
        ("no-refresh", true, false, oauth::NO_REFRESH),
        ("calendar-events-only", false, true, oauth::NOTHING_ALLOWED),
    ] {
        mock.control("authorize", &[("mode", mode)]);
        let (outcome, page) = mock.sign_in(&auth, tasks, calendar);
        assert_eq!(failed(outcome), expected, "{mode}");
        assert!(page.contains("try again from Tickpane"), "{mode}: {page}");
    }
    // An answer with another state is turned away and the sign-in waits on, until it is cancelled here.
    mock.control("authorize", &[("mode", "wrong-state")]);
    let (outcome, page) = mock.sign_in_then(&auth, true, false, false, || auth.cancel_sign_in());
    assert!(matches!(outcome, Outcome::Cancelled));
    assert!(page.contains("did not belong to the sign-in"), "{page}");
    // Still signed out by Google: none of them replaced the sign-in.
    assert_eq!(store.secret(sign_in_entry(true)).as_deref(), Some(secret.as_str()));

    // Granular consent: Tasks only, of both asked. Signing in again clears Google's refusal.
    mock.control("authorize", &[("mode", "partial-tasks")]);
    let (outcome, _) = mock.sign_in(&auth, true, true);
    let Outcome::Done(partial) = outcome else { panic!("not signed in") };
    assert!(partial.granted.tasks && !partial.granted.calendar);
    let status = auth.status();
    assert!(status.signed_in && status.tasks_allowed && !status.calendar_allowed && status.problem.is_none());
    assert_ne!(partial.secret, secret);
    assert!(run(source.sync(&partial.secret, FULL_SYNC_TOKEN)).unwrap().full_sync);

    // A client the mock does not know is refused at the token endpoint.
    mock.control("authorize", &[("mode", "approve")]);
    mock.control("fail", &[("api", "oauth"), ("mode", "unauthorized")]);
    auth.forget_access(&partial.secret);
    assert_eq!(setup(run(source.sync(&partial.secret, FULL_SYNC_TOKEN))), CLIENT_REFUSED);

    // ------------------------------------------------ signing out
    let before = mock.state()["tokens"]["revoked"].as_u64().unwrap();
    assert_eq!(run(source.forget_account(Some(&partial.secret))).unwrap(), None);
    assert_eq!(mock.state()["tokens"]["revoked"].as_u64().unwrap(), before + 1);
    assert!(store.secret(sign_in_entry(true)).is_none());
    assert!(store.secret(client_entry(true)).is_some(), "the OAuth client stays");
    assert!(!auth.status().signed_in);
    // The revoked sign-in reads nothing any more.
    assert!(matches!(run(source.sync(&partial.secret, FULL_SYNC_TOKEN)), Err(ApiError::Unauthorized)));

    // A test run without a stand-in for Google reaches nothing at all.
    let nowhere = Arc::new(GoogleAuth::with_transport(store.clone(), true, Err(NO_MOCK.to_string()), Arc::new(Http::new().unwrap()), Pace::GOOGLE));
    assert!(run(SignIn::start(nowhere.clone(), true, false, false)).is_err());
    let offline = GoogleTasksSource::new(nowhere);
    assert_eq!(run(offline.forget_account(Some(&partial.secret))).unwrap().as_deref(), Some(REVOKE_FAILED));
}

// ------------------------------------------------------------------ an add whose answer is lost

/// The ids of the tasks named `title` in list `list`, as the mock holds them.
fn tasks_named(state: &Value, list: &str, title: &str) -> Vec<String> {
    let tasks = state["tasks"].as_array().unwrap();
    tasks.iter().filter(|task| task["title"] == title && task["list"] == list).map(|task| task["id"].as_str().unwrap().to_string()).collect()
}

/// The tasks known before an uncertain add is sent again, as the queue gives
/// them: everything read, but nothing with the add's name, since the read may
/// have brought the task the lost attempt made.
fn known_but(tasks: &[Task], text: &str) -> HashSet<String> {
    tasks.iter().filter(|task| task.content != text).map(|task| task.id.clone()).collect()
}

fn network<T: std::fmt::Debug>(what: &str, result: Result<T, ApiError>) {
    assert!(matches!(result, Err(ApiError::Network(_))), "{what}: {result:?}");
}

/// The mock's log entries for the tasks of a list, from entry `since` on.
fn list_reads(log: &[Value], since: usize) -> Vec<&Value> {
    log.iter().skip(since).filter(|entry| entry["method"] == "GET" && entry["path"].as_str().is_some_and(|path| path.starts_with("/tasks/v1/lists/") && path.ends_with("/tasks"))).collect()
}

#[test]
#[ignore = "needs the Google mock: node tools/mock-google.mjs 8789, and TICKPANE_GOOGLE_API_BASE"]
fn google_mock_lost_add() {
    let mock = Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() };
    mock.control("reset", &[]);
    let start = mock.state();
    let (my_tasks, work) = (list_id(&start, "My Tasks"), list_id(&start, "Work"));
    let store = Arc::new(MemoryStore::default());
    let auth = mock.auth(&store);
    auth.save_client(CLIENT_ID, CLIENT_SECRET).unwrap();
    let (outcome, page) = mock.sign_in(&auth, true, false);
    let Outcome::Done(signed_in) = outcome else { panic!("not signed in: {page}") };
    let secret = signed_in.secret;
    let source = GoogleTasksSource::new(auth.clone());
    run(source.check(&secret)).unwrap();

    let text = "Pick up the parcel";
    let wanted = NewTask { text: format!("{text} "), due: Some(day("2026-12-05")), project_id: Some(work.clone()), ..NewTask::default() };
    // The same task added ten minutes before the lost attempt, and a minute and a half before.
    mock.control("clock", &[("offset_ms", "-600000")]);
    let long_ago = run(source.add(&secret, wanted.clone(), "key-1")).unwrap().unwrap().id;
    mock.control("clock", &[("offset_ms", "-90000")]);
    let just_before = run(source.add(&secret, wanted.clone(), "key-2")).unwrap().unwrap().id;
    mock.control("clock", &[("offset_ms", "0")]);

    // The add whose answer is lost: Google makes the task, and the connection drops.
    let first_try = now_ms();
    mock.control("fail", &[("api", "tasks"), ("mode", "lost"), ("times", "1")]);
    network("the lost add", run(source.add(&secret, wanted.clone(), "key-3")));
    // Just after, elsewhere: the same name for another day in the same list, and in another list.
    let other_day = mock.control("add", &[("list", "Work"), ("title", text), ("due", "2026-12-06")])["id"].as_str().unwrap().to_string();
    mock.control("add", &[("list", "Shopping"), ("title", text), ("due", "2026-12-05")]);
    let made = tasks_named(&mock.state(), &work, text);
    assert_eq!(made.len(), 4, "the lost add was made once: {made:?}");
    let lost = made.iter().find(|id| ![&long_ago, &just_before, &other_day].contains(id)).unwrap().clone();

    // The read before the attempt again brings them; none of that name is known.
    let read = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    let known = known_but(&read.tasks, text);

    // Found: exactly the lost add's task, not the one made just before it, nor long before, nor the others.
    let since = first_try - 120_000;
    let before = mock.log().len();
    let found = run(source.find_added(&secret, &wanted, since, &known)).unwrap().expect("the task the lost add made");
    assert_eq!(found.id, lost);
    assert_eq!((found.content.as_str(), found.project_id.as_deref(), found.checked), (text, Some(work.as_str()), false));
    assert_eq!(found.due.as_ref().unwrap().date, "2026-12-05");
    // One read of the add's list: the tasks updated from half a minute before `since`, completed and hidden ones too.
    let log = mock.log();
    let reads = list_reads(&log, before);
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0]["path"], format!("/tasks/v1/lists/{work}/tasks"));
    let query = reads[0]["query"].as_object().unwrap();
    let asked: Vec<(&str, &str)> = query.iter().map(|(key, value)| (key.as_str(), value.as_str().unwrap())).collect();
    let from = format_instant(since - 30_000);
    let mut expected = vec![("maxResults", "100"), ("showCompleted", "true"), ("showHidden", "true"), ("showDeleted", "false"), ("updatedMin", from.as_str())];
    let mut asked = asked;
    asked.sort();
    expected.sort();
    assert_eq!(asked, expected);
    assert_eq!(reads[0]["status"], 200);
    assert_eq!(log.len() - before, 1, "nothing else was asked");

    // Made before the first attempt and before the window: not taken, even when nothing else is left.
    let mut taken = known.clone();
    taken.extend([lost.clone(), just_before.clone()]);
    assert_eq!(run(source.find_added(&secret, &wanted, since, &taken)).unwrap(), None);
    // Completed by now: found all the same, since it was made.
    mock.control("complete", &[("id", &lost)]);
    let done = run(source.find_added(&secret, &wanted, since, &known)).unwrap().unwrap();
    assert_eq!((done.id.as_str(), done.checked), (lost.as_str(), true));

    // An add to no list in particular: looked for in Google's default list, as it was added there.
    let plain = NewTask { text: "Buy stamps".into(), due: None, project_id: None, ..NewTask::default() };
    let first_try = now_ms();
    mock.control("fail", &[("api", "tasks"), ("mode", "lost"), ("times", "1")]);
    network("the lost add to the default list", run(source.add(&secret, plain.clone(), "key-5")));
    let stamps = tasks_named(&mock.state(), &my_tasks, "Buy stamps");
    assert_eq!(stamps.len(), 1);
    let read = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    let before = mock.log().len();
    let found = run(source.find_added(&secret, &plain, first_try - 120_000, &known_but(&read.tasks, "Buy stamps"))).unwrap().unwrap();
    assert_eq!((found.id.as_str(), found.project_id.as_deref()), (stamps[0].as_str(), Some(my_tasks.as_str())));
    assert_eq!(list_reads(&mock.log(), before)[0]["path"], "/tasks/v1/lists/@default/tasks");

    // Google cannot be reached at all: every request fails as one that did not get through.
    mock.control("offline", &[("on", "1")]);
    network("check", run(source.check(&secret)));
    network("sync", run(source.sync(&secret, &read.sync_token)));
    network("full sync", run(source.sync(&secret, FULL_SYNC_TOKEN)));
    network("apply", run(source.apply(&secret, &read.sync_token, &[Change::close(&lost)])));
    network("send", run(source.send(&secret, &[Change::close(&lost)])));
    network("add", run(source.add(&secret, wanted.clone(), "key-6")));
    network("find_added", run(source.find_added(&secret, &wanted, since, &known)));
    let now = now_ms();
    network("completed_between", run(source.completed_between(&secret, now - 60_000, now)));
    // A fresh access token cannot be had either.
    auth.forget_access(&secret);
    network("find_added with a new access token", run(source.find_added(&secret, &wanted, since, &known)));
    assert_eq!(mock.state()["offline"], true);
    // The mock dropped each of them without an answer; the last was for a fresh access token.
    let log = mock.log();
    assert!(log.iter().rev().take(5).all(|entry| !entry["status"].is_u64()), "answered while offline");
    assert_eq!(log.last().unwrap()["path"], "/token");
    mock.control("offline", &[("on", "0")]);
    assert!(run(source.sync(&secret, FULL_SYNC_TOKEN)).is_ok());
    // Nothing was made while it could not be reached.
    assert_eq!(tasks_named(&mock.state(), &work, text).len(), 4);
    mock.control("reset", &[]);
}

// ------------------------------------------------------------------ Google Calendar

/// A calendar's id in the mock's state, by Google's name for it.
fn calendar_id(state: &Value, summary: &str) -> String {
    let calendars = state["calendars"].as_array().unwrap();
    calendars.iter().find(|calendar| calendar["summary"] == summary).unwrap_or_else(|| panic!("no calendar {summary}"))["id"].as_str().unwrap().to_string()
}

/// An event's id in the mock's state, by its calendar and title.
fn event_id(state: &Value, calendar: &str, summary: &str) -> String {
    let calendars = state["calendars"].as_array().unwrap();
    let events = calendars.iter().find(|each| each["id"] == calendar).unwrap()["events"].as_array().unwrap();
    events.iter().find(|event| event["summary"] == summary).unwrap_or_else(|| panic!("no event {summary}"))["id"].as_str().unwrap().to_string()
}

fn titled<'a>(events: &'a [CalendarEvent], title: &str) -> Vec<&'a CalendarEvent> {
    events.iter().filter(|event| event.title == title).collect()
}

fn one<'a>(events: &'a [CalendarEvent], title: &str) -> &'a CalendarEvent {
    let found = titled(events, title);
    assert_eq!(found.len(), 1, "{title}: {:?}", events.iter().map(|event| &event.title).collect::<Vec<_>>());
    found[0]
}

/// `YYYY-MM-DD` moved by `days`.
fn day_plus(date: &str, days: i64) -> String {
    let (year, month, day) = (date[..4].parse().unwrap(), date[5..7].parse().unwrap(), date[8..10].parse().unwrap());
    let (year, month, day) = civil_from_days(days_from_civil(year, month, day) + days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Europe/Bucharest's offset at 09:00 on `date`: +03:00 from the last Sunday
/// of March to the day before the last Sunday of October, else +02:00.
fn bucharest_offset_at_nine(date: &str) -> &'static str {
    let year: i64 = date[..4].parse().unwrap();
    let last_sunday = |month: i64| {
        let last = days_from_civil(year, month, 31);
        last - (last + 4).rem_euclid(7)
    };
    let day = days_from_civil(year, date[5..7].parse().unwrap(), date[8..10].parse().unwrap());
    if day >= last_sunday(3) && day < last_sunday(10) {
        "+03:00"
    } else {
        "+02:00"
    }
}

/// The mock's log entries for Calendar API events requests from entry `since` on.
fn event_requests(log: &[Value], since: usize) -> Vec<&Value> {
    log.iter().skip(since).filter(|entry| entry["path"].as_str().is_some_and(|path| path.starts_with("/calendar/v3/calendars/") && path.ends_with("/events"))).collect()
}

#[test]
#[ignore = "needs the Google mock: node tools/mock-google.mjs 8789, and TICKPANE_GOOGLE_API_BASE"]
fn calendar_mock_end_to_end() {
    let mock = Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() };
    mock.control("reset", &[]);
    let start = mock.state();
    let today = start["today"].as_str().unwrap().to_string();
    let (personal, work) = (calendar_id(&start, "Personal"), calendar_id(&start, "Work Test Calendar"));

    // ------------------------------------------------ signing in, for Calendar only, with its write permission
    let store = Arc::new(MemoryStore::default());
    let auth = mock.auth(&store);
    auth.save_client(CLIENT_ID, CLIENT_SECRET).unwrap();
    let (outcome, page) = mock.sign_in_then(&auth, false, true, true, || {});
    let Outcome::Done(signed_in) = outcome else { panic!("not signed in: {page}") };
    assert!(signed_in.granted.calendar && signed_in.granted.calendar_write && !signed_in.granted.tasks);
    let secret = signed_in.secret;

    let dir = std::env::temp_dir().join(format!("tickpane-calendar-mock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = tauri::test::mock_app();
    app.manage(CalendarEngine::new(auth.clone(), &dir, Vec::new()));
    let engine = app.state::<CalendarEngine>().inner();
    let handle = app.handle();
    // Nothing chosen: off, and nothing asked.
    let before = mock.log().len();
    run(engine.cycle(handle));
    assert_eq!(engine.data().state, CalendarState::Off);
    assert_eq!(mock.log().len(), before);

    // ------------------------------------------------ the calendar list, for Settings
    let calendars = run(engine.calendars(handle)).unwrap();
    let names: Vec<(&str, bool, bool)> = calendars.iter().map(|each| (each.name.as_str(), each.primary, each.chosen)).collect();
    // The free/busy-only calendar is left out; Work by the user's own name for it.
    assert_eq!(names, [("Personal", true, false), ("Work", false, false), ("Holidays in Romania", false, false), ("Team (shared)", false, false)]);
    // Which may be written to: the user's own, not a colleague's they have owner access to, not a read-only one.
    let writable: Vec<bool> = calendars.iter().map(|each| each.writable).collect();
    assert_eq!(writable, [true, true, false, false]);
    assert_eq!(calendars[0].color.as_deref(), Some("#9fe1e7"));
    let listed = mock.log();
    let list_request = listed.iter().rev().find(|entry| entry["path"] == "/calendar/v3/users/me/calendarList").unwrap();
    assert_eq!(list_request["query"], serde_json::json!({ "minAccessRole": "reader", "maxResults": "250" }));

    // ------------------------------------------------ two calendars chosen: a full read of the window
    let mark = mock.log().len();
    engine.choose(handle, vec![work.clone(), personal.clone()]);
    run(engine.cycle(handle));
    let data = engine.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Ok, None));
    let events = data.events.clone();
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
    ] {
        one(&events, title);
    }
    // Left out: declined by the user, cancelled, a working location; a calendar not chosen.
    for title in ["Budget review", "Cancelled workshop", "Home", "Local holiday"] {
        assert!(titled(&events, title).is_empty(), "{title} should be left out");
    }
    // The same event on both calendars once, the primary calendar's copy.
    let quarterly = one(&events, "Quarterly planning");
    assert_eq!((quarterly.calendar_id.as_str(), quarterly.calendar_name.as_str(), quarterly.color.as_deref()), (personal.as_str(), "Personal", Some("#9fe1e7")));
    // What the page is given of an event.
    let dentist = one(&events, "Dentist appointment");
    assert_eq!(dentist.location.as_deref(), Some("Dental clinic, 12 Example Street"));
    assert!(dentist.start.date_time.as_deref().unwrap().starts_with(&format!("{today}T15:00:00")) && dentist.start.time_zone.as_deref() == Some("Europe/Bucharest"));
    assert!(!dentist.all_day && !dentist.recurring && !dentist.tentative && dentist.has_link);
    assert!(one(&events, "Coffee with Alex").tentative);
    let birthday = one(&events, "Mum's birthday");
    assert!(birthday.all_day);
    assert_eq!((birthday.start.date.as_deref(), birthday.end.date.as_deref()), (Some(today.as_str()), Some(day_plus(&today, 1).as_str())));
    assert_eq!(one(&events, "Conference in Cluj").end.date.as_deref(), Some(day_plus(&today, 5).as_str()));
    assert_eq!(
        one(&events, "Release review").description.as_deref(),
        Some("Agenda:\nCheck the [release notes](https://example.com/release-notes)\nPlan & owners\nBring notes\nThanks")
    );
    assert_eq!(one(&events, "Call with the New York team").start.time_zone.as_deref(), Some("America/New_York"));
    assert_eq!(one(&events, "Conference in Cluj").color.as_deref(), Some("#f83a22"));
    // The weekly series at 09:00 Bucharest time, at the offset of each day, summer or winter.
    let weekly = titled(&events, "Weekly planning");
    assert!(!weekly.is_empty());
    let dst_change = start["dstChange"].as_str().unwrap_or("none").to_string();
    for occurrence in &weekly {
        let begins = occurrence.start.date_time.as_deref().unwrap();
        assert!(occurrence.recurring, "{begins}");
        assert_eq!(&begins[10..19], "T09:00:00", "{begins}");
        assert_eq!(&begins[19..], bucharest_offset_at_nine(&begins[..10]), "{begins}; the mock's nearest daylight-saving change: {dst_change}");
        let utc_hour = parse_instant(begins).unwrap() / 3_600_000 % 24;
        assert_eq!(utc_hour, if &begins[19..] == "+03:00" { 6 } else { 7 }, "{begins}");
    }
    // The daily walk: one day cancelled, one moved.
    let walks = titled(&events, "Morning walk");
    let on = |day: &str| walks.iter().find(|walk| walk.start.date_time.as_deref().unwrap().starts_with(day)).copied();
    assert!(on(&day_plus(&today, 2)).is_none(), "the cancelled walk");
    assert_eq!(&on(&day_plus(&today, 3)).unwrap().start.date_time.as_deref().unwrap()[11..16], "08:15");
    assert_eq!(&on(&day_plus(&today, 1)).unwrap().start.date_time.as_deref().unwrap()[11..16], "07:30");
    // Sorted by start; the link opens Google Calendar's own page.
    let starts: Vec<u64> = events.iter().map(sort_start).collect();
    assert!(starts.windows(2).all(|pair| pair[0] <= pair[1]), "{starts:?}");
    let link = engine.event_link(&dentist.key).unwrap();
    assert!(link.starts_with("https://www.google.com/calendar/event?eid=") && links::is_calendar_link(&link), "{link}");
    // The reads: the list again, then each calendar's window, nothing else.
    let log = mock.log();
    let reads = event_requests(&log, mark);
    assert_eq!(reads.len(), 2);
    for read in &reads {
        let query = read["query"].as_object().unwrap();
        let mut keys: Vec<&str> = query.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["maxResults", "singleEvents", "timeMax", "timeMin"], "{read}");
        assert!(query["timeMin"].as_str().unwrap().ends_with('Z') && query["timeMax"].as_str().unwrap().ends_with('Z'));
        assert_eq!(read["status"], 200);
    }
    assert!(dir.join(CACHE_FILE).exists());

    // ------------------------------------------------ changes made elsewhere: a read of changes
    let state = mock.state();
    let (dentist_id, lunch_id, new_york_id) =
        (event_id(&state, &personal, "Dentist appointment"), event_id(&state, &personal, "Lunch with Maria"), event_id(&state, &work, "Call with the New York team"));
    mock.control("event-edit", &[("cal", &personal), ("id", &dentist_id), ("title", "Dentist, moved"), ("start", "0@17:00")]);
    mock.control("event-delete", &[("cal", &personal), ("id", &lunch_id)]);
    mock.control("decline", &[("cal", &work), ("id", &new_york_id)]);
    let mark = mock.log().len();
    run(engine.cycle(handle));
    let events = engine.data().events;
    let moved = one(&events, "Dentist, moved");
    assert!(moved.start.date_time.as_deref().unwrap().starts_with(&format!("{today}T17:00:00")));
    assert_eq!(moved.key, dentist.key);
    assert!(titled(&events, "Dentist appointment").is_empty() && titled(&events, "Lunch with Maria").is_empty());
    assert!(titled(&events, "Call with the New York team").is_empty(), "declined elsewhere");
    let log = mock.log();
    let reads = event_requests(&log, mark);
    assert_eq!(reads.len(), 2);
    for read in &reads {
        assert!(read["query"].get("syncToken").is_some() && read["query"].get("timeMin").is_none(), "{read}");
        assert_eq!(read["status"], 200);
    }

    // ------------------------------------------------ sync tokens expired: 410, then a full read
    mock.control("expire-sync", &[]);
    let mark = mock.log().len();
    run(engine.cycle(handle));
    let log = mock.log();
    let reads = event_requests(&log, mark);
    let statuses: Vec<(bool, u64)> = reads.iter().map(|read| (read["query"].get("syncToken").is_some(), read["status"].as_u64().unwrap())).collect();
    assert_eq!(statuses, [(true, 410), (false, 200), (true, 410), (false, 200)]);
    assert_eq!(engine.data().state, CalendarState::Ok);
    one(&engine.data().events, "Dentist, moved");

    // ------------------------------------------------ a 401: one fresh access token, and on
    mock.control("fail", &[("api", "calendar"), ("mode", "unauthorized"), ("times", "1")]);
    let mark = mock.log().len();
    run(engine.cycle(handle));
    assert_eq!(engine.data().state, CalendarState::Ok);
    let log = mock.log();
    assert_eq!(log.iter().skip(mark).filter(|entry| entry["path"] == "/token").count(), 1);
    assert!(event_requests(&log, mark).iter().any(|read| read["status"] == 401));

    // ------------------------------------------------ writing the user's own events
    let events = engine.data().events;
    // The user's own without guests may change; with guests, or organized by someone else, not.
    assert!(one(&events, "Focus block").editable && one(&events, "Dentist, moved").editable);
    for title in ["Design sync", "Planning chat with Alex"] {
        assert!(!one(&events, title).editable, "{title}");
    }
    assert!(events.iter().all(|event| event.provider == CalendarProvider::Google));
    let addable: Vec<String> = engine.event_calendars().into_iter().map(|each| each.id).collect();
    assert_eq!(addable, [personal.clone(), work.clone()]);
    // A refusal sends nothing.
    let mark = mock.log().len();
    let design = one(&events, "Design sync").key.clone();
    assert_eq!(run(engine.change_event(handle, &design, EventEdit { title: Some("Renamed".into()), ..EventEdit::default() })).unwrap_err(), NOT_YOURS);
    assert_eq!(run(engine.delete_event(handle, &design)).unwrap_err(), NOT_YOURS);
    assert_eq!(mock.log().len(), mark);
    mock.control("writes", &[("clear", "1")]);

    // Added, at a time of Bucharest, sending nobody anything.
    const HOUR: u64 = 3_600_000;
    let from = now_ms() / HOUR * HOUR + 26 * HOUR;
    let at = |ms: u64| EventTime { date: None, date_time: Some(format_instant(ms)), time_zone: Some("Europe/Bucharest".into()) };
    let added = run(engine.add_event(handle, NewEvent { calendar_id: personal.clone(), title: " Book club ".into(), start: at(from), end: at(from + HOUR) })).unwrap();
    assert!(added.editable && added.key.starts_with(&format!("{personal}|")) && added.title == "Book club");
    assert_eq!(added.start.date_time.as_deref().and_then(parse_instant), Some(from));
    assert_eq!(one(&engine.data().events, "Book club").key, added.key);
    let book_club = event_id(&mock.state(), &personal, "Book club");
    assert_eq!(added.key, format!("{personal}|{book_club}"));
    // Moved an hour later, then made an all-day event of tomorrow.
    let later = run(engine.change_event(handle, &added.key, EventEdit { title: None, start: Some(at(from + HOUR)), end: Some(at(from + 2 * HOUR)) })).unwrap();
    assert_eq!(later.start.date_time.as_deref().and_then(parse_instant), Some(from + HOUR));
    let tomorrow = day_plus(&today, 1);
    let whole_day = EventEdit { title: None, start: Some(EventTime { date: Some(tomorrow.clone()), ..EventTime::default() }), end: Some(EventTime { date: Some(day_plus(&today, 2)), ..EventTime::default() }) };
    let all_day = run(engine.change_event(handle, &added.key, whole_day)).unwrap();
    assert!(all_day.all_day && all_day.start.date.as_deref() == Some(tomorrow.as_str()) && all_day.start.date_time.is_none());
    // One occurrence of the weekly series cancelled: the others stay.
    let weekly: Vec<CalendarEvent> = titled(&engine.data().events, "Weekly review").into_iter().cloned().collect();
    assert!(weekly.len() >= 2, "{weekly:?}");
    assert!(weekly.iter().all(|occurrence| occurrence.recurring && occurrence.editable));
    run(engine.delete_event(handle, &weekly[0].key)).unwrap();
    let left: Vec<String> = titled(&engine.data().events, "Weekly review").iter().map(|occurrence| occurrence.key.clone()).collect();
    assert_eq!(left, weekly[1..].iter().map(|occurrence| occurrence.key.clone()).collect::<Vec<_>>());
    // And the added event deleted.
    run(engine.delete_event(handle, &added.key)).unwrap();
    assert!(titled(&engine.data().events, "Book club").is_empty());
    // What the mock was sent: each once, never sending updates, the occurrence by its own id.
    let writes = mock.control("writes", &[]);
    let writes = writes.as_array().unwrap();
    let kinds: Vec<(&str, Option<&str>, u64)> = writes.iter().map(|write| (write["method"].as_str().unwrap(), write["sendUpdates"].as_str(), write["status"].as_u64().unwrap_or(0))).collect();
    assert_eq!(kinds, [("POST", Some("none"), 200), ("PATCH", Some("none"), 200), ("PATCH", Some("none"), 200), ("PATCH", Some("none"), 200), ("DELETE", Some("none"), 204)]);
    assert_eq!(writes[0]["body"]["summary"], "Book club");
    assert_eq!(writes[0]["body"].as_object().unwrap().len(), 3, "{}", writes[0]["body"]);
    assert_eq!(writes[2]["body"]["start"], serde_json::json!({ "date": tomorrow, "dateTime": null, "timeZone": null }));
    let occurrence_id = weekly[0].key.rsplit_once('|').unwrap().1;
    assert_eq!((writes[3]["eventId"].as_str(), &writes[3]["body"]), (Some(occurrence_id), &serde_json::json!({ "status": "cancelled" })));
    assert_eq!(writes[4]["eventId"].as_str(), Some(book_club.as_str()));
    assert!(writes.iter().all(|write| write["calendarId"] == personal.as_str()));
    // Each change and delete only of the event as it was read or answered: with its etag.
    assert!(writes[0]["ifMatch"].is_null(), "{}", writes[0]);
    assert!(writes[1..].iter().all(|write| write["ifMatch"].as_str().is_some_and(|etag| etag.len() > 2)), "{writes:?}");
    assert_ne!(writes[1]["ifMatch"], writes[2]["ifMatch"], "the answer's new etag was kept");
    // The next read of changes agrees.
    run(engine.cycle(handle));
    let events = engine.data().events;
    assert_eq!(engine.data().state, CalendarState::Ok);
    assert!(titled(&events, "Book club").is_empty());
    assert_eq!(titled(&events, "Weekly review").len(), weekly.len() - 1);
    one(&events, "Focus block");
    // Google out of reach: refused, nothing queued, nothing made.
    mock.control("offline", &[("on", "1")]);
    assert_eq!(run(engine.add_event(handle, NewEvent { calendar_id: personal.clone(), title: "Offline".into(), start: at(from), end: at(from + HOUR) })).unwrap_err(), WRITE_OFFLINE);
    mock.control("offline", &[("on", "0")]);
    run(engine.cycle(handle));
    assert!(titled(&engine.data().events, "Offline").is_empty());
    // Changed in Google Calendar since the widget read it: the widget's change
    // and delete of it are refused and change nothing; the next read shows it,
    // and then the change goes to it as it is.
    let focus = one(&engine.data().events, "Focus block").clone();
    let focus_id = focus.key.rsplit_once('|').unwrap().1.to_string();
    let elsewhere = mock.control("event-edit", &[("cal", &personal), ("id", &focus_id), ("title", "Focus block, renamed elsewhere")]);
    mock.control("writes", &[("clear", "1")]);
    let rename = || EventEdit { title: Some("Deep work".into()), ..EventEdit::default() };
    assert_eq!(run(engine.change_event(handle, &focus.key, rename())).unwrap_err(), CHANGED_ELSEWHERE);
    assert_eq!(run(engine.delete_event(handle, &focus.key)).unwrap_err(), CHANGED_ELSEWHERE);
    let refused = mock.control("writes", &[]);
    let refused: Vec<(&str, u64, bool)> =
        refused.as_array().unwrap().iter().map(|write| (write["method"].as_str().unwrap(), write["status"].as_u64().unwrap_or(0), write["ifMatch"].is_string() && write["ifMatch"] != elsewhere["etag"])).collect();
    assert_eq!(refused, [("PATCH", 412, true), ("DELETE", 412, true)]);
    assert_eq!(event_id(&mock.state(), &personal, "Focus block, renamed elsewhere"), focus_id, "nothing was changed or deleted");
    one(&engine.data().events, "Focus block");
    run(engine.cycle(handle));
    assert!(titled(&engine.data().events, "Focus block").is_empty());
    one(&engine.data().events, "Focus block, renamed elsewhere");
    let renamed = run(engine.change_event(handle, &focus.key, rename())).unwrap();
    assert_eq!((renamed.title.as_str(), renamed.key.as_str()), ("Deep work", focus.key.as_str()));
    let last = mock.control("writes", &[]);
    let last = last.as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["status"].as_u64(), &last["ifMatch"]), (Some(200), &elsewhere["etag"]));

    // ------------------------------------------------ a chosen calendar deleted
    mock.control("calendar-delete", &[("id", &work)]);
    run(engine.cycle(handle));
    let data = engine.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::Error, Some(GONE)));
    assert!(titled(&data.events, "Conference in Cluj").is_empty() && titled(&data.events, "Weekly planning").is_empty());
    one(&data.events, "Quarterly planning");
    one(&data.events, "Dentist, moved");
    // Settings no longer lists it.
    let names: Vec<String> = run(engine.calendars(handle)).unwrap().into_iter().map(|each| each.name).collect();
    assert_eq!(names, ["Personal", "Holidays in Romania", "Team (shared)"]);

    // ------------------------------------------------ Google refusing the sign-in
    mock.control("expire-refresh", &[]);
    auth.forget_access(&secret);
    run(engine.cycle(handle));
    let data = engine.data();
    assert_eq!((data.state, data.message.as_deref()), (CalendarState::SignedOut, Some(GOOGLE_SIGNED_OUT)));
    // What was read stays on show; nothing more is asked.
    one(&data.events, "Dentist, moved");
    let asked = mock.log().len();
    run(engine.cycle(handle));
    assert_eq!(mock.log().len(), asked);

    // ------------------------------------------------ signing out
    auth.sign_out_local().unwrap();
    engine.signed_out(handle);
    assert_eq!(engine.data().state, CalendarState::Off);
    assert!(engine.data().events.is_empty());
    assert!(!dir.join(CACHE_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The instant an event starts, for checking the order: an all-day event at its date's midnight UTC.
fn sort_start(event: &CalendarEvent) -> u64 {
    match (&event.start.date, &event.start.date_time) {
        (Some(date), _) => parse_instant(&format!("{date}T00:00:00Z")).unwrap(),
        (None, Some(time)) => parse_instant(time).unwrap(),
        (None, None) => u64::MAX,
    }
}
