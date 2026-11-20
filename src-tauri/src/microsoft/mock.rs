//! The Microsoft sign-in and Microsoft To Do end to end against the mock
//! (`tools/mock-microsoft.mjs`). Ignored by default, so that `cargo test`
//! stays offline. To run it:
//!
//! ```text
//! node tools/mock-microsoft.mjs 8790
//! TICKPANE_MICROSOFT_API_BASE=http://127.0.0.1:8790 cargo test --offline -- --ignored microsoft_mock --test-threads=1
//! ```
//!
//! It refuses any address but this PC's own: it never reaches Microsoft. The
//! sign-in is in memory only (`MemoryStore`), never in Credential Manager.
//! The tests share the one mock and reset it, so they run one at a time.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::http::{Api, Http, Pace, MICROSOFT_PUBLIC_CLIENT, NO_MOCK};
use super::oauth::{Outcome, SignIn};
use super::{client_entry, sign_in_entry, Account, MicrosoftAuth, MicrosoftUrls, SignInEntry, MICROSOFT_ACCESS_NOTE, MICROSOFT_SIGNED_OUT};
use crate::credentials::MemoryStore;
use crate::loopback;
use crate::source::microsoft_todo::MicrosoftTodoSource;
use crate::source::model::{ApiError, DueInput, Task, FULL_SYNC_TOKEN};
use crate::source::{Change, NewTask, Source};

const CLIENT_ID: &str = "11111111-2222-4333-8444-555555555555";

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

    fn state(&self) -> Value {
        self.control("state", &[])
    }

    fn auth(&self, store: &Arc<MemoryStore>) -> Arc<MicrosoftAuth> {
        Arc::new(MicrosoftAuth::with_transport(store.clone(), true, Ok(MicrosoftUrls::stand_in(&self.base)), Arc::new(Http::new().unwrap()), Pace::MICROSOFT))
    }

    /// Plays the browser for a sign-in: the consent page (which the mock
    /// answers with a redirect at once), then the redirect to the listener.
    /// Returns how the sign-in ended and the page the browser was shown.
    fn sign_in(&self, auth: &Arc<MicrosoftAuth>, tasks: bool, calendar: bool) -> (Outcome, String) {
        let pending = run(SignIn::start(auth.clone(), tasks, calendar)).unwrap();
        let consent = pending.url().to_string();
        assert!(consent.starts_with(&format!("{}/common/oauth2/v2.0/authorize?", self.base)), "{consent}");
        let browser = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).build().unwrap();
        run(async {
            let play = async {
                let answer = browser.get(&consent).send().await.expect("the consent page");
                assert_eq!(answer.status().as_u16(), 302, "the consent page did not send the browser back");
                let back = answer.headers()["location"].to_str().unwrap().to_string();
                // Microsoft's redirect: localhost, the port, a slash, the query.
                assert!(back.starts_with("http://localhost:") && back.contains("/?"), "{back}");
                browser.get(&back).send().await.expect("the listener").text().await.unwrap()
            };
            tokio::join!(pending.finish(), play)
        })
    }

    /// A signed-in auth (To Do and Calendar), its store and the secret.
    fn signed_in(&self) -> (Arc<MicrosoftAuth>, Arc<MemoryStore>, String) {
        let store = Arc::new(MemoryStore::default());
        let auth = self.auth(&store);
        auth.save_client(CLIENT_ID, "").unwrap();
        let (outcome, page) = self.sign_in(&auth, true, true);
        let Outcome::Done(done) = outcome else { panic!("not signed in: {page}") };
        (auth, store, done.secret)
    }
}

fn find<'a>(tasks: &'a [Task], content: &str) -> &'a Task {
    tasks.iter().find(|task| task.content == content).unwrap_or_else(|| panic!("no task {content}"))
}

/// A task of the mock's state by its title.
fn state_task<'a>(state: &'a Value, title: &str) -> &'a Value {
    state["tasks"].as_array().unwrap().iter().find(|task| task["title"] == title).unwrap_or_else(|| panic!("no task {title} in the mock"))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn day(date: &str) -> DueInput {
    DueInput { date: date.to_string(), timezone: None, string: None, lang: None, is_recurring: false }
}

#[test]
#[ignore = "needs the Microsoft mock: node tools/mock-microsoft.mjs 8790, and TICKPANE_MICROSOFT_API_BASE"]
fn microsoft_mock_end_to_end() {
    let mock = Mock::new();
    mock.control("reset", &[]);
    let start = mock.state();

    // ------------------------------------------------ signing in
    let store = Arc::new(MemoryStore::default());
    let auth = mock.auth(&store);
    auth.save_client(CLIENT_ID, "").unwrap();
    let (outcome, page) = mock.sign_in(&auth, true, true);
    let Outcome::Done(signed_in) = outcome else { panic!("not signed in: {page}") };
    assert!(page.contains("Tickpane is signed in to Microsoft."), "{page}");
    assert!(signed_in.granted.tasks && signed_in.granted.calendar);
    assert_eq!(signed_in.account, Some(Account::Personal));
    let secret = signed_in.secret;
    assert_eq!(store.secret(sign_in_entry(true)).as_deref(), Some(secret.as_str()));
    let status = auth.status();
    assert!(status.signed_in && status.tasks_allowed && status.calendar_allowed && !status.signing_in && status.problem.is_none());
    let first_refresh = SignInEntry::read(&secret).unwrap().refresh_token;
    assert!(!serde_json::to_string(&status).unwrap().contains(&first_refresh));

    // ------------------------------------------------ reading everything
    let source = MicrosoftTodoSource::new(auth.clone());
    let full = run(source.check(&secret)).unwrap().expect("signing in reads everything");
    assert!(full.full_sync);
    let names: Vec<&str> = full.projects.iter().map(|project| project.name.as_str()).collect();
    assert_eq!(names, ["Tasks", "Work", "Shopping", "Flagged email"]);
    assert!(full.projects[0].inbox_project && !full.projects[3].inbox_project);
    // Every open task of every list (steps aside), Tasks over two pages of 100.
    for list in start["lists"].as_array().unwrap() {
        let id = list["id"].as_str().unwrap();
        let open = full.tasks.iter().filter(|task| task.project_id.as_deref() == Some(id) && task.parent_id.is_none()).count();
        assert_eq!(open as u64, list["open"].as_u64().unwrap(), "{}", list["displayName"]);
    }
    let default_list = full.projects[0].id.clone();
    assert!(full.tasks.iter().filter(|task| task.project_id.as_deref() == Some(default_list.as_str()) && task.parent_id.is_none()).count() > 100);
    assert!(full.tasks.iter().filter(|task| task.parent_id.is_none()).all(|task| !task.checked && !task.is_deleted));
    // Steps, notes, importance and dates.
    let trip = find(&full.tasks, "Plan the weekend trip");
    let steps: Vec<&Task> = full.tasks.iter().filter(|task| task.parent_id.as_deref() == Some(trip.id.as_str())).collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps.iter().filter(|step| step.checked).count(), 1);
    assert!(find(&full.tasks, "Read the article about sleep").description.contains("Nu uita să notezi ideile principale"));
    assert!(find(&full.tasks, "Write the quarterly summary").description.contains("[plan](https://example.com/q)"));
    let bill = find(&full.tasks, "Pay the electricity bill");
    assert_eq!(bill.priority, 4);
    let written = state_task(&start, "Pay the electricity bill")["dueDateTime"]["dateTime"].as_str().unwrap().to_string();
    assert_eq!(bill.due.as_ref().unwrap().date, written[..10]);
    // A due date written in UTC by another app: the day of the local midnight nearest to it.
    let insurance = state_task(&start, "Renew the car insurance")["dueDateTime"]["dateTime"].as_str().unwrap().to_string();
    let instant = crate::source::model::parse_instant(&format!("{}Z", &insurance[..19])).unwrap();
    assert_eq!(find(&full.tasks, "Renew the car insurance").due.as_ref().unwrap().date, crate::markdown::clock::local_date(instant + 12 * 3_600_000).to_string());

    // ------------------------------------------------ the delta rounds
    let first_round = run(source.sync(&secret, &full.sync_token)).unwrap();
    assert!(!first_round.full_sync);
    let cursor = crate::microsoft::todo::Cursor::parse(&first_round.sync_token).unwrap();
    assert!(cursor.lists.values().all(|list| list.delta.is_some() && list.next.is_none()), "{:?}", cursor);
    assert!(cursor.lists.values().all(|list| list.delta.as_deref().unwrap().starts_with(&format!("{}/v1.0/", mock.base))));
    // Changes made elsewhere come in the next round.
    let renamed = state_task(&start, "Call mum")["id"].as_str().unwrap().to_string();
    let completed = state_task(&start, "Water the plants")["id"].as_str().unwrap().to_string();
    let deleted = state_task(&start, "Book train tickets")["id"].as_str().unwrap().to_string();
    mock.control("edit", &[("id", &renamed), ("title", "Call mum back")]);
    mock.control("complete", &[("id", &completed)]);
    mock.control("delete", &[("id", &deleted)]);
    let added = mock.control("add", &[("list", "Work"), ("title", "Made elsewhere")]);
    let changes = run(source.sync(&secret, &first_round.sync_token)).unwrap();
    assert!(!changes.full_sync);
    let by = |graph_id: &str| changes.tasks.iter().find(|task| task.id.ends_with(&format!("|{graph_id}"))).unwrap_or_else(|| panic!("{graph_id} not in the round"));
    assert_eq!(by(&renamed).content, "Call mum back");
    assert!(by(&completed).checked);
    assert!(by(&deleted).is_deleted);
    assert_eq!(by(added["id"].as_str().unwrap()).content, "Made elsewhere");
    let mut cursor_text = changes.sync_token.clone();

    // ------------------------------------------------ writing
    let tasks_list = default_list.clone();
    let id_of = |title: &str| format!("{tasks_list}|{}", state_task(&mock.state(), title)["id"].as_str().unwrap());
    let report = id_of("Send the monthly report");
    let day_after = crate::markdown::clock::local_date(now_ms() + 2 * 86_400_000).to_string();
    let due = day(&day_after);
    let step = format!("{}|{}", trip.id, state_task(&mock.state(), "Plan the weekend trip")["checklistItems"][1]["id"].as_str().unwrap());
    let changes = [
        Change::update(&report, Some("Send the monthly report today"), Some("Numbers from Ana"), Some(1), Some(Some(&due))).unwrap(),
        Change::close(&step),
        Change::update(&step, Some("Pack the big bags"), None, None, None).unwrap(),
        Change::update(&step, None, None, None, Some(Some(&due))).unwrap(),
        Change::move_to_project(&report, &full.projects[1].id),
        Change::close(&report),
    ];
    let (answered, refused) = run(source.apply(&secret, &cursor_text, &changes)).unwrap();
    assert!(answered.writes_only);
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert!(refused.made_here(changes[3].id()) && refused.made_here(changes[4].id()));
    let state = mock.state();
    let written = state_task(&state, "Send the monthly report today");
    assert_eq!(written["body"]["content"], "Numbers from Ana");
    assert_eq!(written["importance"], "normal");
    assert_eq!(written["status"], "completed");
    assert_eq!(written["dueDateTime"]["dateTime"].as_str().unwrap(), format!("{day_after}T00:00:00.0000000"));
    assert_eq!(written["dueDateTime"]["timeZone"].as_str().unwrap(), crate::microsoft::todo::zone_name());
    let packed = &state_task(&state, "Plan the weekend trip")["checklistItems"][1];
    assert_eq!((packed["displayName"].as_str(), packed["isChecked"].as_bool()), (Some("Pack the big bags"), Some(true)));
    // Taken back.
    let (_, refused) = run(source.apply(&secret, &cursor_text, &[Change::uncomplete(&report), Change::uncomplete(&step)])).unwrap();
    assert!(refused.is_empty());
    assert_eq!(state_task(&mock.state(), "Send the monthly report today")["status"], "notStarted");

    // ------------------------------------------------ adding, and an add whose answer was lost
    let since = now_ms();
    let task = NewTask { text: "Buy stamps".into(), due: Some(due.clone()), priority: Some(4), ..NewTask::default() };
    let made = run(source.add(&secret, task.clone(), "key-1")).unwrap().unwrap();
    assert!(made.id.starts_with(&format!("{tasks_list}|")));
    assert_eq!((made.priority, made.due.as_ref().unwrap().date.as_str()), (4, day_after.as_str()));
    let found = run(source.find_added(&secret, &task, since, &HashSet::new())).unwrap().expect("the task the add made");
    assert_eq!(found.id, made.id);
    let known: HashSet<String> = [made.id.clone()].into();
    assert!(run(source.find_added(&secret, &task, since, &known)).unwrap().is_none());
    let flagged = NewTask { text: "x".into(), project_id: Some(full.projects[3].id.clone()), ..NewTask::default() };
    assert!(matches!(run(source.add(&secret, flagged, "key-2")), Err(ApiError::Rejected { status: 400, .. })));

    // ------------------------------------------------ completed today
    // The mock's "today" is Bucharest's, and its tasks done today are made at
    // least a minute after its midnight, which may be ahead of now here: the
    // window reaches into tomorrow.
    let midnight = crate::markdown::clock::local_midnight(crate::markdown::clock::today());
    let done = run(source.completed_between(&secret, midnight, now_ms() + 2 * 86_400_000)).unwrap();
    let titles: Vec<&str> = done.iter().map(|each| each.task.content.as_str()).collect();
    for title in ["Reply to Dana's message", "Take the vitamins", "Submit the expense report", "Water the plants"] {
        assert!(titles.contains(&title), "{title} not in {titles:?}");
    }
    assert!(!titles.contains(&"Book the flights"), "{titles:?}");
    assert!(done.iter().all(|each| each.completed_at.is_some_and(|at| at >= midnight)));

    // ------------------------------------------------ the refresh token rotates
    auth.forget_access(&secret);
    mock.control("strict-rotation", &[("on", "1")]);
    let again = run(source.sync(&secret, &cursor_text)).unwrap();
    cursor_text = again.sync_token;
    let rotated = SignInEntry::read(&store.secret(sign_in_entry(true)).unwrap()).unwrap();
    assert_ne!(rotated.refresh_token, first_refresh);
    assert_eq!(rotated.id, SignInEntry::read(&secret).unwrap().id);
    // With the old one refused now, the next refresh still works: it uses the newest.
    auth.forget_access(&secret);
    run(source.sync(&secret, &cursor_text)).unwrap();
    mock.control("strict-rotation", &[("on", "0")]);

    // ------------------------------------------------ Graph's fallbacks and expired rounds
    mock.control("odata", &[("filter", "0"), ("expand", "0")]);
    let plain = MicrosoftTodoSource::new(auth.clone());
    let read = run(plain.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    assert!(read.full_sync);
    assert!(read.tasks.iter().all(|task| !task.checked && task.parent_id.is_none()));
    assert_eq!(read.tasks.iter().filter(|task| task.content == "Plan the weekend trip").count(), 1);
    mock.control("odata", &[("filter", "1"), ("expand", "1")]);
    mock.control("delta-expire", &[]);
    let restarted = run(source.sync(&secret, &cursor_text)).unwrap();
    assert!(restarted.full_sync, "every round expired: everything is read again");

    // ------------------------------------------------ the mock never saw a token in a query
    let log = mock.control("log", &[]);
    let text = log.to_string();
    assert!(!text.contains(&first_refresh) && !text.contains(&rotated.refresh_token));

    // ------------------------------------------------ signed out by Microsoft
    mock.control("expire-refresh", &[]);
    auth.forget_access(&secret);
    let refused = run(source.sync(&secret, &cursor_text)).unwrap_err();
    assert!(matches!(refused, ApiError::Unauthorized));
    assert_eq!(auth.status().problem.as_deref(), Some(MICROSOFT_SIGNED_OUT));

    // ------------------------------------------------ signing out
    let note = run(source.forget_account(Some(&secret))).unwrap();
    assert_eq!(note.as_deref(), Some(MICROSOFT_ACCESS_NOTE));
    assert!(store.secret(sign_in_entry(true)).is_none() && store.secret(client_entry(true)).is_some());
}

#[test]
#[ignore = "needs the Microsoft mock: node tools/mock-microsoft.mjs 8790, and TICKPANE_MICROSOFT_API_BASE"]
fn microsoft_mock_sign_in_modes() {
    let mock = Mock::new();
    mock.control("reset", &[]);

    // A work or school account.
    mock.control("authorize", &[("mode", "work")]);
    let (auth, _, secret) = mock.signed_in();
    assert_eq!(auth.account(), Some(Account::Work));
    let source = MicrosoftTodoSource::new(auth.clone());
    assert_eq!(source.task_link("x", false).unwrap(), "https://to-do.office.com/tasks/");
    assert!(run(source.check(&secret)).unwrap().is_some());

    // The calendar only: To Do is not allowed, and says so without asking Microsoft.
    mock.control("reset", &[]);
    mock.control("authorize", &[("mode", "calendar-only")]);
    let (auth, _, secret) = mock.signed_in();
    assert!(auth.granted().calendar && !auth.granted().tasks);
    let source = MicrosoftTodoSource::new(auth);
    assert!(matches!(run(source.check(&secret)), Err(ApiError::Setup(message)) if message == crate::microsoft::http::not_allowed_sentence(Api::Todo)));

    // An answer whose permissions have no Graph prefix, and one with none at all.
    for mode in ["short-scopes", "no-scope"] {
        mock.control("reset", &[]);
        mock.control("authorize", &[("mode", mode)]);
        let (auth, _, secret) = mock.signed_in();
        assert!(auth.granted().tasks && auth.granted().calendar, "{mode}");
        assert!(run(MicrosoftTodoSource::new(auth).check(&secret)).unwrap().is_some(), "{mode}");
    }

    // Failures, each with its sentence, and nothing saved.
    for (mode, expected) in [("deny", loopback::DENIED), ("web-platform", MICROSOFT_PUBLIC_CLIENT), ("no-refresh", "Microsoft gave no lasting sign-in. Try again.")] {
        mock.control("reset", &[]);
        mock.control("authorize", &[("mode", mode)]);
        let store = Arc::new(MemoryStore::default());
        let auth = mock.auth(&store);
        auth.save_client(CLIENT_ID, "").unwrap();
        let (outcome, page) = mock.sign_in(&auth, true, true);
        let Outcome::Failed(message) = outcome else { panic!("{mode}: not a failure: {page}") };
        assert_eq!(message, expected, "{mode}");
        assert!(store.secret(sign_in_entry(true)).is_none(), "{mode}");
    }

    // A test run without a stand-in for Microsoft binds and opens nothing.
    let nowhere = Arc::new(MicrosoftAuth::with_transport(Arc::new(MemoryStore::default()), true, Err(NO_MOCK.to_string()), Arc::new(Http::new().unwrap()), Pace::MICROSOFT));
    nowhere.save_client(CLIENT_ID, "").unwrap();
    assert_eq!(run(SignIn::start(nowhere, true, true)).err().as_deref(), Some("Could not reach Microsoft: this test run has no mock address for Microsoft."));
    mock.control("reset", &[]);
}
