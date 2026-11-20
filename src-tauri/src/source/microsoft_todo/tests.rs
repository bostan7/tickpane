//! Microsoft To Do against a scripted Microsoft: what is asked of Graph,
//! in which order, with what, and what the widget gets back.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{json, Value};

use super::*;
use crate::credentials::MemoryStore;
use crate::microsoft::http::script::{self, Script, BASE};
use crate::microsoft::http::Reply;
use crate::microsoft::testing::{self, every_scope};
use crate::microsoft::todo::ms_of;
use crate::microsoft::{client_entry, sign_in_entry, Account, CALENDAR_SCOPE, MICROSOFT_SIGNED_OUT, TASKS_SCOPE};
use crate::source::model::DueInput;

const TOKEN: &str = "/common/oauth2/v2.0/token";
const OPEN0: &str = "$filter=status%20ne%20'completed'&$expand=checklistItems&$top=100";
const OPEN1: &str = "$filter=status%20ne%20'completed'&$top=100";
const NOT_ALLOWED: &str = "Microsoft To Do was not allowed when you signed in. Sign in with Microsoft again and leave Microsoft To Do ticked.";

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// The scripted Microsoft with a fresh access token, and a source signed in with `scope`.
fn source_with(script: Script, scope: &str) -> (MicrosoftTodoSource, Arc<Script>, String, Arc<MemoryStore>) {
    // The same refresh token comes back, so that nothing is saved again.
    let script = Arc::new(script.on(Method::Post, TOKEN, vec![script::access("access-1", "refresh-1")]));
    let store = testing::store(Some(("refresh-1", scope)));
    let auth = testing::auth(&store, &script);
    let secret = auth.sign_in_secret().unwrap();
    (MicrosoftTodoSource::new(auth), script, secret, store)
}

fn todo_source(script: Script) -> (MicrosoftTodoSource, Arc<Script>, String) {
    let (source, script, secret, _) = source_with(script, TASKS_SCOPE);
    (source, script, secret)
}

/// The Graph requests, without the token endpoint's.
fn api(script: &Script) -> Vec<String> {
    script.paths().into_iter().filter(|path| !path.ends_with(TOKEN)).collect()
}

fn link(path: &str) -> String {
    format!("{BASE}/v1.0/{path}")
}

fn page(items: Vec<Value>, next: Option<&str>, delta: Option<&str>) -> Reply {
    let mut body = json!({ "@odata.context": "https://graph.microsoft.com/v1.0/$metadata#x", "value": items });
    if let Some(next) = next {
        body["@odata.nextLink"] = json!(link(next));
    }
    if let Some(delta) = delta {
        body["@odata.deltaLink"] = json!(link(delta));
    }
    script::ok(body)
}

fn lists(lists: &[(&str, &str, &str)], next: Option<&str>) -> Reply {
    let items = lists.iter().map(|(id, name, known)| json!({ "id": id, "displayName": name, "wellknownListName": known, "isOwner": true, "isShared": false })).collect();
    page(items, next, None)
}

fn item(id: &str, title: &str) -> Value {
    json!({
        "id": id, "title": title, "status": "notStarted", "importance": "normal",
        "createdDateTime": "2026-11-12T09:00:00.0000000Z", "lastModifiedDateTime": "2026-11-12T09:00:00.0000000Z",
        "body": { "content": "", "contentType": "text" }
    })
}

fn with_steps(mut value: Value, steps: &[(&str, &str, bool)]) -> Value {
    value["checklistItems"] = steps.iter().map(|(id, name, checked)| json!({ "id": id, "displayName": name, "isChecked": checked })).collect();
    value
}

fn completed(mut value: Value) -> Value {
    value["status"] = json!("completed");
    value
}

fn removed(id: &str) -> Value {
    json!({ "@odata.type": "#microsoft.graph.todoTask", "id": id, "@removed": { "reason": "deleted" } })
}

fn ids(tasks: &[Task]) -> Vec<(&str, bool, bool)> {
    tasks.iter().map(|task| (task.id.as_str(), task.checked, task.is_deleted)).collect()
}

fn tasks_of(list: &str, query: &str) -> String {
    format!("/v1.0/me/todo/lists/{}/tasks?{query}", segment(list))
}

fn delta_of(list: &str, query: &str) -> String {
    let path = format!("/v1.0/me/todo/lists/{}/tasks/delta", segment(list));
    if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    }
}

fn due(date: &str) -> DueInput {
    serde_json::from_value(json!({ "date": date })).unwrap()
}

#[test]
fn what_microsoft_to_do_can_do_and_where_its_tasks_open() {
    let all = capabilities();
    assert_eq!(
        serde_json::to_value(&all).unwrap(),
        json!({
            "projects": true, "labels": false, "priorities": true, "timesOfDay": false, "repeating": false, "subtasks": true,
            "descriptions": "inline", "naturalLanguageAdd": false, "completedToday": true, "filters": false,
            "editDescriptions": true, "chooseProjectOnAdd": true, "moveTasks": false
        })
    );
    let (source, _, _) = todo_source(Script::new());
    assert_eq!((source.kind(), source.app_scheme()), (SourceKind::MicrosoftTodo, None));
    // A personal account's To Do, a work account's, and the personal one when nobody knows.
    assert_eq!(source.task_link("L|t", true).unwrap(), "https://to-do.live.com/tasks/");
    assert!(crate::links::checked(&source.task_link("L|t", false).unwrap(), source.app_scheme()).is_ok());
    let store = testing::store(None);
    let auth = testing::auth(&store, &Arc::new(Script::new()));
    let work = MicrosoftTodoSource::new(auth.clone());
    assert_eq!(work.task_link("L|t", false).unwrap(), "https://to-do.live.com/tasks/");
    auth.adopt(testing::sign_in("s", "r", TASKS_SCOPE, Some(Account::Work)), None).unwrap();
    assert_eq!(work.task_link("L|t", false).unwrap(), "https://to-do.office.com/tasks/");
}

#[test]
fn without_to_do_allowed_nothing_is_read_and_switching_to_it_is_refused() {
    let (source, script, secret, _) = source_with(Script::new(), CALENDAR_SCOPE);
    assert_eq!(source.setup_needed().as_deref(), Some(NOT_ALLOWED));
    assert_eq!(source.refuses_switch().as_deref(), Some(NOT_ALLOWED));
    let setup = |result: Result<(), ApiError>| matches!(result, Err(ApiError::Setup(message)) if message == NOT_ALLOWED);
    assert!(setup(run(source.check(&secret)).map(|_| ())));
    assert!(setup(run(source.sync(&secret, FULL_SYNC_TOKEN)).map(|_| ())));
    assert!(setup(run(source.apply(&secret, "*", &[Change::close("L|t1")])).map(|_| ())));
    assert!(setup(run(source.send(&secret, &[Change::close("L|t1")])).map(|_| ())));
    assert!(setup(run(source.add(&secret, NewTask { text: "x".into(), ..NewTask::default() }, "key")).map(|_| ())));
    assert!(setup(run(source.find_added(&secret, &NewTask { text: "x".into(), ..NewTask::default() }, 0, &HashSet::new())).map(|_| ())));
    assert!(setup(run(source.completed_between(&secret, 0, 1)).map(|_| ())));
    assert!(script.sent().is_empty());
    assert!(matches!(run(source.filter(&secret, "today")), Err(ApiError::Rejected { status: 400, message }) if message == "Microsoft To Do has no filters."));
    assert_eq!(run(source.description(&secret, "L|t1")).unwrap(), None);
    // Allowed, or not signed in at all: nothing to set up first.
    let (allowed, _, _, _) = source_with(Script::new(), &every_scope());
    assert_eq!(allowed.setup_needed(), None);
    let lone = MicrosoftTodoSource::new(testing::auth(&Arc::new(MemoryStore::default()), &Arc::new(Script::new())));
    assert_eq!((lone.setup_needed(), lone.refuses_switch()), (None, None));
}

#[test]
fn a_full_read_pages_through_the_lists_and_their_open_tasks_with_their_steps() {
    let script = Script::new()
        .on(
            Method::Get,
            "/v1.0/me/todo/lists?$top=100",
            vec![lists(&[("L-flag=", "Flagged email", "flaggedEmails"), ("L-work=", "Work", "none"), ("L/def+=", "Tasks", "defaultList")], Some("me/todo/lists?$top=100&$skiptoken=l2"))],
        )
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100&$skiptoken=l2", vec![lists(&[("L-shop=", "Shopping", "none")], None)])
        .on(
            Method::Get,
            &tasks_of("L/def+=", OPEN0),
            vec![page(
                vec![
                    with_steps(item("t1", "With steps"), &[("s1", "Done step", true), ("s2", "Open step", false)]),
                    json!({ "id": "t2", "title": "Urgent", "status": "inProgress", "importance": "high", "createdDateTime": "2026-11-13T09:00:00Z" }),
                ],
                Some("me/todo/lists/L%2Fdef%2B%3D/tasks?$skiptoken=p2"),
                None,
            )],
        )
        .on(Method::Get, "/v1.0/me/todo/lists/L%2Fdef%2B%3D/tasks?$skiptoken=p2", vec![page(vec![item("t3", "Third")], None, None)])
        .on(Method::Get, &tasks_of("L-work=", OPEN0), vec![page(vec![], None, None)])
        .on(Method::Get, &tasks_of("L-shop=", OPEN0), vec![script::error(404, "ErrorItemNotFound", "The specified object was not found in the store.")])
        .on(Method::Get, &tasks_of("L-flag=", OPEN0), vec![page(vec![item("f1", "Reply to Ana")], None, None)]);
    let (source, script, secret) = todo_source(script);
    let full = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    assert!(full.full_sync && !full.writes_only);
    assert_eq!(
        ids(&full.tasks),
        [
            ("L/def+=|t1", false, false),
            ("L/def+=|t1|s1", true, false),
            ("L/def+=|t1|s2", false, false),
            ("L/def+=|t2", false, false),
            ("L/def+=|t3", false, false),
            ("L-flag=|f1", false, false)
        ]
    );
    assert_eq!(full.tasks[2].parent_id.as_deref(), Some("L/def+=|t1"));
    assert_eq!((full.tasks[3].priority, full.tasks[0].priority), (4, 1));
    let projects: Vec<(&str, &str, bool)> = full.projects.iter().map(|project| (project.id.as_str(), project.name.as_str(), project.inbox_project)).collect();
    assert_eq!(projects, [("L/def+=", "Tasks", true), ("L-work=", "Work", false), ("L-shop=", "Shopping", false), ("L-flag=", "Flagged email", false)]);
    assert!(full.labels.is_empty() && full.sections.is_empty() && full.filters.is_empty());
    let cursor = Cursor::parse(&full.sync_token).unwrap();
    assert_eq!(cursor.lists.keys().map(String::as_str).collect::<Vec<_>>(), ["L-flag=", "L-shop=", "L-work=", "L/def+="]);
    assert!(!cursor.has_links());
    assert!(now_ms().abs_diff(cursor.full) < 60_000);
    assert_eq!(
        api(&script),
        [
            "Get /v1.0/me/todo/lists?$top=100".to_string(),
            "Get /v1.0/me/todo/lists?$top=100&$skiptoken=l2".to_string(),
            format!("Get {}", tasks_of("L/def+=", OPEN0)),
            "Get /v1.0/me/todo/lists/L%2Fdef%2B%3D/tasks?$skiptoken=p2".to_string(),
            format!("Get {}", tasks_of("L-work=", OPEN0)),
            format!("Get {}", tasks_of("L-shop=", OPEN0)),
            format!("Get {}", tasks_of("L-flag=", OPEN0)),
        ]
    );
    assert!(script.sent().iter().filter(|sent| sent.path.starts_with("/v1.0/")).all(|sent| sent.bearer.as_deref() == Some("access-1") && sent.prefer.is_empty()));
    // Checking a sign-in reads the same.
    assert!(run(source.check(&secret)).unwrap().unwrap().full_sync);
}

#[test]
fn a_list_read_falls_back_without_expand_then_without_filter_and_remembers_it() {
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList")], None)])
        .on(Method::Get, &tasks_of("L1", OPEN0), vec![script::error(400, "BadRequest", "Parsing OData Select and Expand failed")])
        .on(Method::Get, &tasks_of("L1", OPEN1), vec![script::error(400, "BadRequest", "Invalid filter clause")])
        .on(Method::Get, &tasks_of("L1", "$top=100"), vec![page(vec![item("t1", "Open"), completed(item("t2", "Done"))], None, None)]);
    let (source, script, secret) = todo_source(script);
    let full = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    assert_eq!(ids(&full.tasks), [("L1|t1", false, false)]);
    // The next full read asks the way that worked.
    let again = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap();
    assert_eq!(ids(&again.tasks), [("L1|t1", false, false)]);
    let asked = api(&script);
    assert_eq!(asked.iter().filter(|path| path.contains("$expand")).count(), 1);
    assert_eq!(asked.iter().filter(|path| path.ends_with(&tasks_of("L1", OPEN1))).count(), 1);
    assert_eq!(asked.iter().filter(|path| path.ends_with(&tasks_of("L1", "$top=100"))).count(), 2);
    // Another 400 is that request's.
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList")], None)])
        .on(Method::Get, "/v1.0/me/todo/lists/L1/tasks", vec![script::error(400, "BadRequest", "Nope")]);
    let (source, _, secret) = todo_source(script);
    assert!(matches!(run(source.sync(&secret, FULL_SYNC_TOKEN)), Err(ApiError::Rejected { status: 400, message }) if message == "Nope"));
}

/// A source that has read L1 (t1 with steps s1 and s2, t5) and L2 in full, and its cursor.
fn after_full_read(script: Script) -> (MicrosoftTodoSource, Arc<Script>, String, String) {
    let script = script
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList"), ("L2", "Work", "none")], None)])
        .on(Method::Get, &tasks_of("L1", OPEN0), vec![page(vec![with_steps(item("t1", "First"), &[("s1", "One", false), ("s2", "Two", false)]), item("t5", "Fifth")], None, None)])
        .on(Method::Get, &tasks_of("L2", OPEN0), vec![page(vec![], None, None)]);
    let (source, script, secret) = todo_source(script);
    let cursor = run(source.sync(&secret, FULL_SYNC_TOKEN)).unwrap().sync_token;
    (source, script, secret, cursor)
}

#[test]
fn the_reads_in_between_follow_each_list_s_delta_round() {
    let script = Script::new()
        .on(
            Method::Get,
            &delta_of("L1", "$expand=checklistItems"),
            vec![page(vec![with_steps(item("t1", "First, renamed"), &[("s1", "One", false)]), item("t9", "New")], Some("me/todo/lists/L1/tasks/delta?$skiptoken=d2"), None)],
        )
        .on(Method::Get, &delta_of("L1", "$skiptoken=d2"), vec![page(vec![removed("t5")], None, Some("me/todo/lists/L1/tasks/delta?$deltatoken=D1"))])
        // L2 refuses $expand on delta: a round without it.
        .on(Method::Get, &delta_of("L2", "$expand=checklistItems"), vec![script::error(400, "BadRequest", "Parsing OData Select and Expand failed")])
        .on(Method::Get, &delta_of("L2", ""), vec![page(vec![], None, Some("me/todo/lists/L2/tasks/delta?$deltatoken=D2"))])
        .on(Method::Get, &delta_of("L1", "$deltatoken=D1"), vec![page(vec![completed(item("t1", "First, renamed"))], None, Some("me/todo/lists/L1/tasks/delta?$deltatoken=D1b"))])
        .on(Method::Get, &delta_of("L2", "$deltatoken=D2"), vec![script::error(410, "syncStateNotFound", "The sync state is no longer valid.")]);
    let (source, script, secret, cursor) = after_full_read(script);
    let before = api(&script).len();

    let changes = run(source.sync(&secret, &cursor)).unwrap();
    assert!(!changes.full_sync && !changes.writes_only);
    // t1 replaced with its steps as they are now (s2 is gone), t9 new, t5 removed.
    assert_eq!(ids(&changes.tasks), [("L1|t1", false, false), ("L1|t1|s2", false, true), ("L1|t1|s1", false, false), ("L1|t9", false, false), ("L1|t5", false, true)]);
    assert_eq!(changes.tasks[0].content, "First, renamed");
    let cursor = Cursor::parse(&changes.sync_token).unwrap();
    assert_eq!(cursor.lists["L1"], ListCursor { delta: Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1")), next: None });
    assert_eq!(cursor.lists["L2"], ListCursor { delta: Some(link("me/todo/lists/L2/tasks/delta?$deltatoken=D2")), next: None });
    let sent: Vec<_> = script.sent().into_iter().skip_while(|sent| sent.path.ends_with(TOKEN)).collect();
    let deltas: Vec<_> = sent.iter().filter(|sent| sent.path.contains("/delta")).collect();
    assert_eq!(deltas.len(), 4);
    assert!(deltas.iter().all(|sent| sent.prefer == ["odata.maxpagesize=100"]), "every delta request asks for pages of 100");

    // The next round: t1 completed elsewhere (its step goes with it); L2's round is gone and starts over next time.
    let changes = run(source.sync(&secret, &changes.sync_token)).unwrap();
    assert_eq!(ids(&changes.tasks), [("L1|t1", true, false), ("L1|t1|s1", false, true)]);
    let cursor = Cursor::parse(&changes.sync_token).unwrap();
    assert_eq!(cursor.lists["L1"].delta, Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1b")));
    assert_eq!(cursor.lists["L2"], ListCursor::default());
    // No lists were read again, nor any open tasks.
    assert!(api(&script)[before..].iter().all(|path| path.contains("/delta")), "{:?}", api(&script));
}

#[test]
fn a_round_that_ends_every_list_or_a_list_that_is_gone_reads_everything_again() {
    // Every list's round has expired: everything is read at once.
    let script = Script::new()
        .on(Method::Get, &delta_of("L1", "$expand=checklistItems"), vec![script::error(410, "syncStateNotFound", "x")])
        .on(Method::Get, &delta_of("L2", "$expand=checklistItems"), vec![script::error(400, "resyncRequired", "x")]);
    let (source, script, secret, cursor) = after_full_read(script);
    let again = run(source.sync(&secret, &cursor)).unwrap();
    assert!(again.full_sync);
    assert_eq!(api(&script).iter().filter(|path| path.ends_with("/lists?$top=100")).count(), 2);
    assert!(!Cursor::parse(&again.sync_token).unwrap().has_links());

    // A list deleted elsewhere (404): everything is read again, which drops it.
    let script = Script::new().on(Method::Get, &delta_of("L1", "$expand=checklistItems"), vec![script::error(404, "ErrorItemNotFound", "x")]);
    let (source, script, secret, cursor) = after_full_read(script);
    assert!(run(source.sync(&secret, &cursor)).unwrap().full_sync);
    assert_eq!(api(&script).iter().filter(|path| path.ends_with("/lists?$top=100")).count(), 2);

    // Any other failure is the read's.
    let script = Script::new().on(Method::Get, &delta_of("L1", "$expand=checklistItems"), vec![script::error(500, "InternalServerError", "x")]);
    let (source, _, secret, cursor) = after_full_read(script);
    assert!(matches!(run(source.sync(&secret, &cursor)), Err(ApiError::Server(message)) if message == "it answered 500"));
}

#[test]
fn a_read_of_changes_that_fails_leaves_the_steps_known_as_they_were() {
    let script = Script::new()
        // t1 has lost its step s2…
        .on(Method::Get, &delta_of("L1", "$expand=checklistItems"), vec![page(vec![with_steps(item("t1", "First"), &[("s1", "One", false)])], None, Some("me/todo/lists/L1/tasks/delta?$deltatoken=D1"))])
        // …but the read fails at the next list.
        .on(Method::Get, &delta_of("L2", "$expand=checklistItems"), vec![script::error(500, "InternalServerError", "x"), page(vec![], None, Some("me/todo/lists/L2/tasks/delta?$deltatoken=D2"))]);
    let (source, _, secret, cursor) = after_full_read(script);
    assert!(matches!(run(source.sync(&secret, &cursor)), Err(ApiError::Server(_))));
    // Made again from the same cursor: s2 is still known, so it is said to be gone, not left behind.
    let changes = run(source.sync(&secret, &cursor)).unwrap();
    assert!(!changes.full_sync);
    assert_eq!(ids(&changes.tasks), [("L1|t1", false, false), ("L1|t1|s2", false, true), ("L1|t1|s1", false, false)]);
    // What the read that went through found is kept.
    assert_eq!(source.memo().steps.get("L1|t1"), Some(&vec!["L1|t1|s1".to_string()]));
}

#[test]
fn a_later_round_with_more_than_a_read_can_take_reads_everything_next_time() {
    let mut script = Script::new()
        .on(Method::Get, &delta_of("L1", "$deltatoken=D1"), vec![page(vec![item("t1", "a")], Some("me/todo/lists/L1/tasks/delta?$skiptoken=1"), None)])
        .on(Method::Get, &delta_of("L2", "$deltatoken=D2"), vec![page(vec![], None, Some("me/todo/lists/L2/tasks/delta?$deltatoken=D2"))]);
    for at in 1..10 {
        script = script.on(Method::Get, &delta_of("L1", &format!("$skiptoken={at}")), vec![page(vec![], Some(&format!("me/todo/lists/L1/tasks/delta?$skiptoken={}", at + 1)), None)]);
    }
    let (source, script, secret, full) = after_full_read(script);
    let mut cursor = Cursor::parse(&full).unwrap();
    cursor.lists.insert("L1".into(), ListCursor { delta: Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1")), next: None });
    cursor.lists.insert("L2".into(), ListCursor { delta: Some(link("me/todo/lists/L2/tasks/delta?$deltatoken=D2")), next: None });
    let changes = run(source.sync(&secret, &cursor.text())).unwrap();
    assert!(!changes.full_sync);
    let after = Cursor::parse(&changes.sync_token).unwrap();
    // Ten pages taken; the round goes on from the eleventh later.
    assert_eq!(after.lists["L1"].next, Some(link("me/todo/lists/L1/tasks/delta?$skiptoken=10")));
    assert_eq!(after.lists["L1"].delta, Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1")));
    assert_eq!(api(&script).iter().filter(|path| path.contains("/L1/tasks/delta")).count(), 10);
    // The next read is a full one, which keeps the rounds where they are.
    let next = run(source.sync(&secret, &changes.sync_token)).unwrap();
    assert!(next.full_sync);
    assert_eq!(Cursor::parse(&next.sync_token).unwrap().lists["L1"].next, Some(link("me/todo/lists/L1/tasks/delta?$skiptoken=10")));
}

#[test]
fn the_first_read_after_a_start_is_a_full_one_that_keeps_the_rounds_and_a_link_elsewhere_starts_a_new_one() {
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList"), ("L2", "Work", "none")], None)])
        .on(Method::Get, &tasks_of("L1", OPEN0), vec![page(vec![with_steps(item("t1", "First"), &[("s1", "One", false)])], None, None)])
        .on(Method::Get, &tasks_of("L2", OPEN0), vec![page(vec![], None, None)])
        // Its step was deleted while Tickpane was closed.
        .on(Method::Get, &delta_of("L1", "$deltatoken=D1"), vec![page(vec![with_steps(item("t1", "Changed while closed"), &[])], None, Some("me/todo/lists/L1/tasks/delta?$deltatoken=D1b"))])
        .on(Method::Get, &delta_of("L2", "$expand=checklistItems"), vec![page(vec![], None, Some("me/todo/lists/L2/tasks/delta?$deltatoken=N2"))]);
    let (source, script, secret) = todo_source(script);
    let mut cursor = Cursor { full: now_ms() - 60_000, ..Cursor::default() };
    cursor.lists.insert("L1".into(), ListCursor { delta: Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1")), next: None });
    // A link from another run's stand-in is not followed.
    let elsewhere = "http://127.0.0.1:1/v1.0/me/todo/lists/L2/tasks/delta?$deltatoken=old";
    cursor.lists.insert("L2".into(), ListCursor { delta: Some(elsewhere.into()), next: None });

    // The first read after the start reads everything, and keeps the rounds where they were.
    let full = run(source.sync(&secret, &cursor.text())).unwrap();
    assert!(full.full_sync);
    assert_eq!(ids(&full.tasks), [("L1|t1", false, false), ("L1|t1|s1", false, false)]);
    assert!(api(&script).iter().all(|path| !path.contains("/delta")), "{:?}", api(&script));
    let kept = Cursor::parse(&full.sync_token).unwrap();
    assert_eq!(kept.lists["L1"].delta, Some(link("me/todo/lists/L1/tasks/delta?$deltatoken=D1")));
    assert_eq!(kept.lists["L2"].delta.as_deref(), Some(elsewhere));

    // The next goes on with them, and knows the steps the round no longer has.
    let before = api(&script).len();
    let changes = run(source.sync(&secret, &full.sync_token)).unwrap();
    assert!(!changes.full_sync);
    assert_eq!(ids(&changes.tasks), [("L1|t1", false, false), ("L1|t1|s1", false, true)]);
    assert_eq!(api(&script)[before..], [format!("Get {}", delta_of("L1", "$deltatoken=D1")), format!("Get {}", delta_of("L2", "$expand=checklistItems"))]);
    assert_eq!(Cursor::parse(&changes.sync_token).unwrap().lists["L2"].delta, Some(link("me/todo/lists/L2/tasks/delta?$deltatoken=N2")));

    // Without any round to go on with, or ten minutes after the last full read, the first read is a full one too.
    let full = || {
        Script::new()
            .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList")], None)])
            .on(Method::Get, &tasks_of("L1", OPEN0), vec![page(vec![], None, None)])
    };
    let (fresh, _, secret) = todo_source(full());
    let plain = Cursor { full: now_ms() - 60_000, lists: [("L1".to_string(), ListCursor::default())].into() };
    assert!(run(fresh.sync(&secret, &plain.text())).unwrap().full_sync);
    let (fresh, _, secret) = todo_source(full());
    let old = Cursor { full: now_ms() - 11 * 60_000, lists: [("L1".to_string(), ListCursor { delta: Some(link("x?$deltatoken=1")), next: None })].into() };
    assert!(run(fresh.sync(&secret, &old.text())).unwrap().full_sync);
    let (fresh, _, secret) = todo_source(full());
    assert!(run(fresh.sync(&secret, "gtasks1:{}")).unwrap().full_sync);
}

#[test]
fn each_change_is_one_request_and_what_to_do_cannot_hold_is_refused_here() {
    let task = |status: &str| json!({ "id": "t1", "title": "Pay", "status": status, "importance": "normal" });
    let script = Script::new()
        .on(Method::Patch, "/v1.0/me/todo/lists/L%2F1/tasks/t1", vec![script::ok(task("completed")), script::ok(task("notStarted")), script::ok(task("notStarted")), script::ok(task("notStarted"))])
        .on(
            Method::Patch,
            "/v1.0/me/todo/lists/L%2F1/tasks/t1/checklistItems/s%2B1",
            vec![
                script::ok(json!({ "id": "s+1", "displayName": "Step", "isChecked": true })),
                script::ok(json!({ "id": "s+1", "displayName": "Step", "isChecked": false })),
                script::ok(json!({ "id": "s+1", "displayName": "Renamed", "isChecked": false })),
            ],
        )
        .on(Method::Patch, "/v1.0/me/todo/lists/L%2F1/tasks/gone", vec![script::error(404, "ErrorItemNotFound", "The specified object was not found in the store.")])
        .on(Method::Patch, "/v1.0/me/todo/lists/L%2F1/tasks/odd", vec![script::error(400, "invalidRequest", "Invalid request body")]);
    let (source, script, secret) = todo_source(script);
    let day = due("2026-11-20");
    let changes = [
        Change::close("L/1|t1"),
        Change::uncomplete("L/1|t1"),
        Change::update("L/1|t1", Some("New name"), Some("Notes"), Some(4), Some(Some(&day))).unwrap(),
        Change::update("L/1|t1", None, None, None, Some(None)).unwrap(),
        Change::close("L/1|t1|s+1"),
        Change::uncomplete_occurrence("L/1|t1|s+1", &day),
        Change::update("L/1|t1|s+1", Some("Renamed"), None, None, None).unwrap(),
        Change::update("L/1|t1|s+1", None, None, None, Some(Some(&day))).unwrap(),
        Change::update("L/1|t1|s+1", Some("x"), Some("notes"), None, None).unwrap(),
        Change::update("L/1|t1|s+1", None, None, Some(4), None).unwrap(),
        Change::move_to_project("L/1|t1", "L2"),
        Change::close("not one of ours"),
        Change::update("L/1|t1", Some(&"x".repeat(256)), None, None, None).unwrap(),
        Change::close("L/1|gone"),
        Change::close("L/1|odd"),
    ];
    let (delta, refused) = run(source.apply(&secret, "the-cursor", &changes)).unwrap();
    assert!(delta.writes_only && !delta.full_sync);
    assert_eq!(delta.sync_token, "the-cursor");
    assert_eq!(
        ids(&delta.tasks),
        [("L/1|t1", true, false), ("L/1|t1", false, false), ("L/1|t1", false, false), ("L/1|t1", false, false), ("L/1|t1|s+1", true, false), ("L/1|t1|s+1", false, false), ("L/1|t1|s+1", false, false)]
    );
    assert_eq!(delta.tasks[6].parent_id.as_deref(), Some("L/1|t1"));
    let bodies: Vec<(String, Value)> = script.sent().into_iter().filter(|sent| sent.method == Method::Patch).map(|sent| (sent.path, sent.json.unwrap())).collect();
    let zone = todo::zone_name();
    assert_eq!(
        bodies,
        [
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1".to_string(), json!({ "status": "completed" })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1".to_string(), json!({ "status": "notStarted" })),
            (
                "/v1.0/me/todo/lists/L%2F1/tasks/t1".to_string(),
                json!({ "title": "New name", "body": { "content": "Notes", "contentType": "text" }, "importance": "high", "dueDateTime": { "dateTime": "2026-11-20T00:00:00.0000000", "timeZone": zone } })
            ),
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1".to_string(), json!({ "dueDateTime": null })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1/checklistItems/s%2B1".to_string(), json!({ "isChecked": true })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1/checklistItems/s%2B1".to_string(), json!({ "isChecked": false })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/t1/checklistItems/s%2B1".to_string(), json!({ "displayName": "Renamed" })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/gone".to_string(), json!({ "status": "completed" })),
            ("/v1.0/me/todo/lists/L%2F1/tasks/odd".to_string(), json!({ "status": "completed" })),
        ]
    );
    // Refused here: a step's date, notes or priority; a move; an id not ours; a name too long.
    // The engine puts "Not changed." before a refusal made here, so the reason must not.
    for change in &changes[7..10] {
        assert_eq!(refused.get(change.id()).map(String::as_str), Some("Steps in Microsoft To Do have only a name."));
        assert!(refused.made_here(change.id()));
    }
    assert_eq!(refused[changes[10].id()], "Microsoft To Do cannot move a task to another list from another app. Move it in Microsoft To Do.");
    assert_eq!(refused[changes[11].id()], NOT_A_TASK);
    assert_eq!(refused[changes[12].id()], "Microsoft To Do keeps names up to 255 characters.");
    assert!((10..13).all(|index| refused.made_here(changes[index].id())));
    // Refused by Microsoft: gone, or a request it would not take.
    assert_eq!(refused[changes[13].id()], GONE);
    assert_eq!(refused[changes[14].id()], "Invalid request body");
    assert!(!refused.made_here(changes[13].id()) && !refused.made_here(changes[14].id()));
    assert_eq!(refused.len(), 8);
}

#[test]
fn a_change_that_cannot_reach_microsoft_stops_the_batch() {
    let script = Script::new()
        .on(Method::Patch, "/v1.0/me/todo/lists/L1/tasks/t1", vec![script::error(503, "ServiceUnavailable", "x")])
        .on(Method::Patch, "/v1.0/me/todo/lists/L1/tasks/t2", vec![script::ok(json!({ "id": "t2", "status": "completed" }))]);
    let (source, script, secret) = todo_source(script);
    let changes = [Change::close("L1|t1"), Change::close("L1|t2")];
    assert!(matches!(run(source.send(&secret, &changes)), Err(ApiError::RateLimited(_))));
    assert!(!script.paths().iter().any(|path| path.ends_with("/t2")));
    // Signed out by Microsoft: the batch stops, and the core hears Unauthorized.
    let script = Script::new().on(Method::Post, TOKEN, vec![script::oauth(400, "invalid_grant", 70008)]);
    let store = testing::store(Some(("refresh-1", TASKS_SCOPE)));
    let auth = testing::auth(&store, &Arc::new(script));
    let source = MicrosoftTodoSource::new(auth.clone());
    let secret = auth.sign_in_secret().unwrap();
    let failed = run(source.send(&secret, &changes)).unwrap_err();
    assert!(matches!(failed, ApiError::Unauthorized));
    assert_eq!(failed.describe(SourceKind::MicrosoftTodo), MICROSOFT_SIGNED_OUT);
}

#[test]
fn an_add_goes_to_the_list_asked_for_or_the_default_one_and_never_to_flagged_email() {
    let created = |id: &str, title: &str| script::created(json!({ "id": id, "title": title, "status": "notStarted", "importance": "high", "createdDateTime": "2026-11-15T09:00:00Z" }));
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L-work", "Work", "none"), ("L-def", "Tasks", "defaultList"), ("L-flag", "Flagged email", "flaggedEmails")], None)])
        .on(Method::Post, "/v1.0/me/todo/lists/L-def/tasks", vec![created("n1", "Buy milk")])
        .on(Method::Post, "/v1.0/me/todo/lists/L-work/tasks", vec![created("n2", "Report")]);
    let (source, script, secret) = todo_source(script);
    let day = due("2026-11-20");
    let added = run(source.add(&secret, NewTask { text: " Buy milk ".into(), due: Some(day.clone()), priority: Some(4), ..NewTask::default() }, "key-1")).unwrap().unwrap();
    assert_eq!((added.id.as_str(), added.project_id.as_deref(), added.priority), ("L-def|n1", Some("L-def"), 4));
    let added = run(source.add(&secret, NewTask { text: "Report".into(), project_id: Some("L-work".into()), priority: Some(1), ..NewTask::default() }, "key-2")).unwrap().unwrap();
    assert_eq!(added.id, "L-work|n2");
    // The engine puts "Not added." before these, so they must not start with it.
    for (task, message) in [
        (NewTask { text: "x".into(), project_id: Some("L-flag".into()), ..NewTask::default() }, "Microsoft To Do fills Flagged email from Outlook; add the task to another list."),
        (NewTask { text: "x".into(), project_id: Some("not a list".into()), ..NewTask::default() }, NOT_A_LIST),
        (NewTask { text: "  ".into(), ..NewTask::default() }, "A task needs a name."),
        (NewTask { text: "x".into(), due: Some(due("someday")), ..NewTask::default() }, "That date could not be read."),
    ] {
        assert!(matches!(run(source.add(&secret, task, "k")), Err(ApiError::Rejected { status: 400, message: refused }) if refused == message), "{message}");
    }
    let posts: Vec<(String, Value)> = script.sent().into_iter().filter(|sent| sent.method == Method::Post && !sent.path.ends_with(TOKEN)).map(|sent| (sent.path, sent.json.unwrap())).collect();
    assert_eq!(
        posts,
        [
            (
                "/v1.0/me/todo/lists/L-def/tasks".to_string(),
                json!({ "title": "Buy milk", "dueDateTime": { "dateTime": "2026-11-20T00:00:00.0000000", "timeZone": todo::zone_name() }, "importance": "high" })
            ),
            ("/v1.0/me/todo/lists/L-work/tasks".to_string(), json!({ "title": "Report" })),
        ]
    );
    // The lists were read once, for the first add.
    assert_eq!(api(&script).iter().filter(|path| path.ends_with("/lists?$top=100")).count(), 1);
}

#[test]
fn a_lost_add_is_looked_for_among_the_open_tasks_of_its_list() {
    let made = |id: &str, title: &str, created: &str| json!({ "id": id, "title": title, "status": "notStarted", "createdDateTime": created });
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L-def", "Tasks", "defaultList")], None)])
        .on(
            Method::Get,
            &tasks_of("L-def", OPEN0),
            vec![page(vec![made("old", "Buy milk", "2026-11-15T08:00:00Z"), made("n1", "Buy milk", "2026-11-15T09:00:10Z"), made("n0", "Buy milk", "2026-11-15T09:00:05Z")], None, None)],
        );
    let (source, script, secret) = todo_source(script);
    let task = NewTask { text: "Buy milk".into(), ..NewTask::default() };
    let since = ms_of(2026, 11, 15, 9, 0);
    assert_eq!(run(source.find_added(&secret, &task, since, &HashSet::new())).unwrap().unwrap().id, "L-def|n1");
    let known: HashSet<String> = ["L-def|n1".to_string()].into();
    assert_eq!(run(source.find_added(&secret, &task, since, &known)).unwrap().unwrap().id, "L-def|n0");
    // An add refused before it was sent made nothing, and nothing is asked.
    let before = api(&script).len();
    assert!(run(source.find_added(&secret, &NewTask { text: " ".into(), ..NewTask::default() }, since, &known)).unwrap().is_none());
    assert!(run(source.find_added(&secret, &NewTask { text: "x".into(), project_id: Some("bad id".into()), ..NewTask::default() }, since, &known)).unwrap().is_none());
    assert_eq!(api(&script).len(), before);
}

#[test]
fn the_completed_tasks_of_a_window_come_with_the_moment_they_were_completed() {
    let since = ms_of(2026, 11, 14, 22, 0);
    let until = ms_of(2026, 11, 15, 22, 0);
    let done = |id: &str, at: &str, changed: &str| {
        json!({ "id": id, "title": id, "status": "completed", "completedDateTime": { "dateTime": at, "timeZone": "UTC" }, "lastModifiedDateTime": changed })
    };
    let dated = "$filter=status%20eq%20'completed'%20and%20completedDateTime/dateTime%20ge%20'2026-11-13T08:00:00'&$top=100";
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList"), ("L2", "Gone", "none")], None)])
        .on(Method::Get, &tasks_of("L1", dated), vec![script::error(400, "BadRequest", "Invalid filter clause")])
        .on(
            Method::Get,
            &tasks_of("L1", "$filter=status%20eq%20'completed'&$top=100"),
            vec![page(
                vec![
                    done("with-time", "2026-11-15T10:00:00.0000000", "2026-11-15T10:00:01Z"),
                    done("midnight-late", "2026-11-15T00:00:00.0000000", "2026-11-15T21:00:00Z"),
                    done("day-before", "2026-11-14T00:00:00.0000000", "2026-11-14T10:00:00Z"),
                    done("day-before-late", "2026-11-14T00:00:00.0000000", "2026-11-14T23:00:00Z"),
                    done("after", "2026-11-16T05:00:00.0000000", "2026-11-16T05:00:00Z"),
                    json!({ "id": "open", "title": "open", "status": "notStarted" }),
                ],
                None,
                None,
            )],
        )
        .on(Method::Get, "/v1.0/me/todo/lists/L2/tasks", vec![script::error(404, "ErrorItemNotFound", "x")]);
    let (source, script, secret) = todo_source(script);
    let completed = run(source.completed_between(&secret, since, until)).unwrap();
    let found: Vec<(&str, Option<u64>)> = completed.iter().map(|each| (each.task.id.as_str(), each.completed_at)).collect();
    assert_eq!(
        found,
        [("L1|with-time", Some(ms_of(2026, 11, 15, 10, 0))), ("L1|midnight-late", Some(ms_of(2026, 11, 15, 21, 0))), ("L1|day-before-late", Some(ms_of(2026, 11, 14, 23, 0)))]
    );
    assert!(completed.iter().all(|each| each.task.checked));
    // The date filter was refused once; the status alone is asked from then on.
    let again = run(source.completed_between(&secret, since, until)).unwrap();
    assert_eq!(again.len(), 3);
    let asked = api(&script);
    assert_eq!(asked.iter().filter(|path| path.contains("completedDateTime")).count(), 1);
    assert_eq!(asked.iter().filter(|path| path.ends_with("/lists?$top=100")).count(), 1);
}

#[test]
fn with_no_filter_taken_at_all_the_completed_tasks_are_picked_from_every_task() {
    let since = ms_of(2026, 11, 14, 22, 0);
    let until = ms_of(2026, 11, 15, 22, 0);
    let dated = "$filter=status%20eq%20'completed'%20and%20completedDateTime/dateTime%20ge%20'2026-11-13T08:00:00'&$top=100";
    let refused = || vec![script::error(400, "BadRequest", "Invalid filter clause")];
    let script = Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists?$top=100", vec![lists(&[("L1", "Tasks", "defaultList")], None)])
        .on(Method::Get, &tasks_of("L1", dated), refused())
        .on(Method::Get, &tasks_of("L1", "$filter=status%20eq%20'completed'&$top=100"), refused())
        .on(
            Method::Get,
            &tasks_of("L1", "$top=100"),
            vec![page(
                vec![
                    json!({ "id": "done", "title": "done", "status": "completed", "completedDateTime": { "dateTime": "2026-11-15T10:00:00.0000000", "timeZone": "UTC" } }),
                    json!({ "id": "open", "title": "open", "status": "notStarted" }),
                    json!({ "id": "old", "title": "old", "status": "completed", "completedDateTime": { "dateTime": "2026-11-01T10:00:00.0000000", "timeZone": "UTC" } }),
                ],
                None,
                None,
            )],
        );
    let (source, script, secret) = todo_source(script);
    let completed = run(source.completed_between(&secret, since, until)).unwrap();
    let found: Vec<&str> = completed.iter().map(|each| each.task.id.as_str()).collect();
    assert_eq!(found, ["L1|done"]);
    // Both filters were refused once; from then on every task is read straight away.
    let again = run(source.completed_between(&secret, since, until)).unwrap();
    assert_eq!(again.len(), 1);
    let asked = api(&script);
    assert_eq!(asked.iter().filter(|path| path.contains("$filter")).count(), 2);
}

#[test]
fn disconnecting_signs_out_here_and_says_where_microsoft_keeps_the_permission() {
    let (source, script, secret, store) = source_with(Script::new(), &every_scope());
    source.memo().started = true;
    let note = run(source.forget_account(Some(&secret))).unwrap();
    assert_eq!(note.as_deref(), Some(MICROSOFT_ACCESS_NOTE));
    assert!(store.secret(sign_in_entry(true)).is_none());
    assert!(store.secret(client_entry(true)).is_some());
    assert!(!source.memo().started);
    assert!(script.sent().is_empty());
    // An entry that cannot be removed stops the disconnect, with nothing changed.
    let (source, _, secret, store) = source_with(Script::new(), TASKS_SCOPE);
    store.stick(sign_in_entry(true));
    assert!(run(source.forget_account(Some(&secret))).is_err());
    assert!(store.secret(sign_in_entry(true)).is_some());
}
