//! The engine run against stand-in sources (`source::fake`) on Tauri's mock
//! runtime: no window, no network, and secrets in memory only.

use std::collections::HashSet;
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::test::{mock_app, MockRuntime};
use tauri::{App, AppHandle, Listener, Manager, State};

use super::*;
use crate::credentials::MemoryStore;
use crate::source::fake::{self, Call, FakeSource, Op};
use crate::source::model::DueInput;
use crate::source::{Change, ChangeKind, NewTask};

const TODOIST_SECRET: &str = "todoist-secret";
const NOTION_SECRET: &str = "notion-secret";
const GOOGLE_SECRET: &str = "google-secret";
const NOTICE_EVENT: &str = "task-notice";

struct Rig {
    app: App<MockRuntime>,
    todoist: Arc<FakeSource>,
    notion: Arc<FakeSource>,
    google: Arc<FakeSource>,
    secrets: Arc<MemoryStore>,
    dir: PathBuf,
    events: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn secret_of(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Todoist => TODOIST_SECRET,
        SourceKind::Notion => NOTION_SECRET,
        SourceKind::GoogleTasks => GOOGLE_SECRET,
    }
}

/// The entries the engine uses here: those of a test run, in memory.
fn entry(kind: SourceKind) -> &'static str {
    kind.credential_target(true)
}

/// Short waits, so that a test does not sit out five seconds of Undo.
fn quick() -> Timings {
    Timings {
        undo_window: Duration::from_millis(300),
        retry_delay: Duration::from_millis(50),
        exit_timeout: Duration::from_secs(2),
        settle_wait: Duration::from_millis(500),
        done_gap: Duration::ZERO,
    }
}

/// An Undo window long enough that no ticked task goes out on its own while a
/// test looks at what happens to it.
fn patient() -> Timings {
    Timings { undo_window: Duration::from_secs(60), ..quick() }
}

/// An engine with `active` in use and secrets saved for `saved`. Todoist's
/// stand-in can do what Todoist does; Notion's reads no add text.
fn rig(name: &str, active: SourceKind, saved: &[SourceKind]) -> Rig {
    rig_with(name, active, saved, quick())
}

fn rig_with(name: &str, active: SourceKind, saved: &[SourceKind], timings: Timings) -> Rig {
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    for kind in saved {
        secrets.put(entry(*kind), secret_of(*kind));
    }
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    let notion = Arc::new(FakeSource::plain(SourceKind::Notion, NOTION_SECRET));
    let google = Arc::new(FakeSource::plain(SourceKind::GoogleTasks, GOOGLE_SECRET));
    let sources = Sources::of(todoist.clone(), notion.clone(), google.clone());
    let engine = SyncEngine::with_parts(sources, secrets.clone(), true, dir.clone(), active, None, timings);

    let app = mock_app();
    app.manage(engine);
    let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    for name in [DATA_EVENT, STATUS_EVENT, FILTER_EVENT, DONE_EVENT, NOTICE_EVENT] {
        let events = events.clone();
        app.listen_any(name, move |event| {
            let payload = serde_json::from_str(event.payload()).unwrap_or(Value::Null);
            events.lock().unwrap().push((name.to_string(), payload));
        });
    }
    Rig { app, todoist, notion, google, secrets, dir, events }
}

/// An engine connected to `kind`, whose service holds `tasks`, and synced once.
fn connected(name: &str, kind: SourceKind, tasks: &[(&str, &str)]) -> Rig {
    connected_with(name, kind, tasks, quick())
}

fn connected_with(name: &str, kind: SourceKind, tasks: &[(&str, &str)], timings: Timings) -> Rig {
    let rig = rig_with(name, kind, &[], timings);
    for (id, content) in tasks {
        rig.fake(kind).put(fake::task(id, content));
    }
    run(rig.engine().connect_source(rig.handle(), kind, secret_of(kind).to_string())).unwrap();
    if !rig.engine().bundle().status.has_snapshot {
        run(rig.engine().cycle(rig.handle()));
    }
    rig
}

impl Rig {
    fn engine(&self) -> State<'_, SyncEngine> {
        self.app.state::<SyncEngine>()
    }

    fn handle(&self) -> &AppHandle<MockRuntime> {
        self.app.handle()
    }

    fn fake(&self, kind: SourceKind) -> &Arc<FakeSource> {
        match kind {
            SourceKind::Todoist => &self.todoist,
            SourceKind::Notion => &self.notion,
            SourceKind::GoogleTasks => &self.google,
        }
    }

    fn cache(&self, kind: SourceKind) -> PathBuf {
        self.dir.join(kind.cache_file())
    }

    /// The names of the tasks on show: in the snapshot and not ticked.
    fn shown(&self) -> Vec<String> {
        let data = self.engine().bundle().data;
        let ticked: HashSet<String> = data.closing.iter().map(|closing| closing.id.clone()).collect();
        let mut names: Vec<String> =
            data.snapshot.tasks.iter().filter(|task| !ticked.contains(&task.id)).map(|task| task.content.clone()).collect();
        names.sort();
        names
    }

    fn events(&self, name: &str) -> Vec<Value> {
        self.events.lock().unwrap().iter().filter(|(each, _)| each == name).map(|(_, payload)| payload.clone()).collect()
    }

    fn forget_events(&self) {
        self.events.lock().unwrap().clear();
    }
}

fn run<T>(future: impl Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

async fn pause(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Waits until `done` holds, five seconds at most.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..250 {
        if done() {
            return;
        }
        pause(20).await;
    }
    panic!("waited in vain for {what}");
}

fn edit(value: Value) -> TaskEdit {
    serde_json::from_value(value).unwrap()
}

/// The requests a stand-in was sent, leaving out the reads of its completed
/// tasks, which the engine makes in the background whenever it likes.
fn requests(fake: &FakeSource) -> Vec<Call> {
    fake.calls().into_iter().filter(|call| !matches!(call, Call::Completed)).collect()
}

fn closes(changes: &[Change]) -> Vec<&str> {
    changes
        .iter()
        .filter_map(|change| match &change.kind {
            ChangeKind::Close { task_id } => Some(task_id.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn connecting_shows_the_tasks_at_once_and_the_first_sync_reads_what_changed_since() {
    let rig = rig("connect", SourceKind::Todoist, &[]);
    rig.todoist.put(fake::task("1", "Call dentist"));
    rig.todoist.put(fake::task("2", "Buy milk"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // Todoist's own words, as they have always been; nothing is saved.
        assert_eq!(
            engine.connect_source(app, SourceKind::Todoist, "wrong".into()).await.unwrap_err(),
            "Todoist did not accept that token. Check that you copied all of it."
        );
        assert_eq!(engine.connect_source(app, SourceKind::Todoist, "  ".into()).await.unwrap_err(), "Paste your API token first.");
        rig.todoist.fail(Op::Check, ApiError::Network("no connection".into()));
        assert_eq!(
            engine.connect_source(app, SourceKind::Todoist, TODOIST_SECRET.into()).await.unwrap_err(),
            "Could not reach Todoist. Check your connection and try again."
        );
        assert!(rig.secrets.log().is_empty());
        assert!(!engine.source_infos()[0].connected);

        engine.connect_source(app, SourceKind::Todoist, format!(" {TODOIST_SECRET} ")).await.unwrap();
        // The check was a full sync, so the tasks show without another request.
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);
        assert!(!rig.events(DATA_EVENT).is_empty());
        assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));
        assert_eq!(rig.secrets.user(entry(SourceKind::Todoist)).as_deref(), Some("Todoist"));
        assert!(store::load(&rig.cache(SourceKind::Todoist)).is_loaded());
        assert!(engine.source_infos()[0].connected);

        rig.todoist.put(fake::task("3", "Water the plants"));
        assert_eq!(engine.cycle(app).await, POLL_INTERVAL);
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist", "Water the plants"]);
        let cursors: Vec<String> = rig.todoist.calls().into_iter().filter_map(|call| match call { Call::Sync { cursor } => Some(cursor), _ => None }).collect();
        assert_eq!(cursors.len(), 1);
        assert_ne!(cursors[0], FULL_SYNC_TOKEN);
        let status = engine.bundle().status;
        assert_eq!(serde_json::to_value(&status).unwrap()["setup"], Value::Null);
        assert_eq!((status.auth, status.phase, status.setup), (Auth::Ok, Phase::Idle, None));
    });
}

#[test]
fn a_tick_goes_out_after_the_undo_window_and_again_under_the_same_id_after_a_network_error() {
    let rig = connected("tick", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.complete(app, "1".into()).unwrap();
        // It leaves the list at once, with Undo on offer, and nothing has been sent.
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "1".into(), undoable: true }]);
        assert_eq!(rig.shown(), ["Buy milk"]);
        assert!(rig.todoist.sent_changes().is_empty());

        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        let sent = rig.todoist.sent_changes();
        assert_eq!(sent.len(), 2, "one attempt that failed and one that went through");
        assert_eq!(sent[0], sent[1], "the retry is the same change, under the same id");
        assert_eq!(closes(&sent[0]), ["1"]);
        assert_eq!(rig.shown(), ["Buy milk"]);
        assert!(rig.todoist.open_task("1").is_none());
        // Remembered for "done today".
        let remembered: Vec<String> = engine.lock().snapshot.closed_here.iter().map(|each| each.task.content.clone()).collect();
        assert_eq!(remembered, ["Call dentist"]);
        assert!(rig.events(NOTICE_EVENT).is_empty());
    });
}

#[test]
fn undo_within_the_window_sends_nothing() {
    let rig = connected("undo", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, "1".into()).unwrap();
        assert_eq!(rig.shown(), Vec::<String>::new());
        engine.undo_complete(app);
        assert_eq!(rig.shown(), ["Call dentist"]);
        // Well past the window.
        pause(700).await;
        assert!(rig.todoist.sent_changes().is_empty());
        assert!(rig.todoist.open_task("1").is_some());
        assert!(engine.bundle().data.closing.is_empty());
    });
}

#[test]
fn a_close_the_source_refuses_brings_the_task_back_with_a_notice() {
    let rig = connected("refused-close", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.refuse("1", "Item not found");
    run(async {
        engine.complete(app, "1".into()).unwrap();
        until("the notice", || !rig.events(NOTICE_EVENT).is_empty()).await;
        assert_eq!(rig.events(NOTICE_EVENT), [json!({ "tasks": ["Call dentist"], "reason": "Item not found." })]);
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);
        assert!(engine.bundle().data.closing.is_empty());
        assert!(engine.lock().snapshot.closed_here.is_empty());
    });
}

#[test]
fn an_edit_that_is_refused_or_cannot_be_sent_is_put_back() {
    let rig = connected("edit", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.todoist.refuse("1", "Item not found");
        let refused = engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap_err();
        assert_eq!(refused, "Todoist did not accept the change. Item not found.");
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);

        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        let failed = engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap_err();
        assert_eq!(failed, "Not saved. Todoist could not be reached.");
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);

        // And one that goes through stays, as the source now has it.
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk", "priority": 4 }))).await.unwrap();
        assert_eq!(rig.shown(), ["Buy oat milk", "Call dentist"]);
        assert_eq!(rig.todoist.open_task("2").unwrap().priority, 4);

        let gone = engine.update(app, edit(json!({ "id": "9", "content": "x" }))).await.unwrap_err();
        assert_eq!(gone, "That task is no longer in Todoist.");
    });
}

#[test]
fn of_several_edits_the_one_refused_is_named_and_put_back_and_the_rest_go_through() {
    let rig = connected("many", SourceKind::Todoist, &[("1", "Renew passport"), ("2", "Reply to Maria"), ("3", "Water the plants")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.refuse("2", "Item not found");
    run(async {
        let today = json!({ "date": "2026-11-12" });
        let edits = ["1", "2", "3"].map(|id| edit(json!({ "id": id, "due": today })));
        let unchanged = engine.update_many(app, edits.into()).await.unwrap();
        assert_eq!(unchanged, [Unchanged { id: "2".into(), name: "Reply to Maria".into(), reason: "Item not found.".into() }]);

        let due = |id: &str| engine.lock().snapshot.tasks[id].due.as_ref().map(|due| due.date.clone());
        assert_eq!(due("1").as_deref(), Some("2026-11-12"));
        assert_eq!(due("2"), None);
        assert_eq!(due("3").as_deref(), Some("2026-11-12"));
        // Sent together, in one request.
        let sent = rig.todoist.sent_changes();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].len(), 3);
    });
}

#[test]
fn a_source_that_reads_no_add_text_gets_the_date_and_project_as_given() {
    let rig = connected("add-plain", SourceKind::Notion, &[("p1", "Existing page")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let due: DueInput = serde_json::from_value(json!({ "date": "2026-11-12T09:00:00" })).unwrap();
        let added = engine.add(app, " Buy milk ".into(), Some(due.clone()), Some("work".into())).await.unwrap().unwrap();
        assert_eq!(added.content, "Buy milk");
        let asked = rig.notion.calls().into_iter().find_map(|call| match call { Call::Add(task) => Some(task), _ => None }).unwrap();
        assert_eq!(asked, NewTask { text: "Buy milk".into(), due: Some(due), project_id: Some("work".into()) });
        // It shows at once.
        assert_eq!(rig.shown(), ["Buy milk", "Existing page"]);

        // A date that cannot be read is stopped before anything is sent.
        let odd: DueInput = serde_json::from_value(json!({ "date": "tomorrow" })).unwrap();
        assert_eq!(engine.add(app, "Call mum".into(), Some(odd), None).await.unwrap_err(), "That date could not be read.");
        assert_eq!(engine.add(app, "   ".into(), None, None).await.unwrap_err(), "Type a task first.");
        let adds = rig.notion.calls().into_iter().filter(|call| matches!(call, Call::Add(_))).count();
        assert_eq!(adds, 1);
    });
}

#[test]
fn todoist_gets_the_add_text_as_typed_and_the_core_does_not_read_the_date() {
    let rig = connected("add-todoist", SourceKind::Todoist, &[]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // What an older page sends: no date, no project.
        engine.add(app, "Call dentist tomorrow 9am #Personal".into(), None, None).await.unwrap();
        let asked = rig.todoist.calls().into_iter().find_map(|call| match call { Call::Add(task) => Some(task), _ => None }).unwrap();
        assert_eq!(asked, NewTask { text: "Call dentist tomorrow 9am #Personal".into(), due: None, project_id: None });
    });
}

#[test]
fn done_today_merges_the_source_s_list_with_what_was_completed_here_and_a_completion_can_be_restored() {
    let rig = connected("done", SourceKind::Todoist, &[("a", "Done on the phone"), ("b", "Done here"), ("c", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.todoist.complete_elsewhere("a", now_ms() - 60 * 60 * 1000);
        engine.complete(app, "b".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        until("both completions to be listed", || engine.done_today().items.len() == 2).await;

        let done = engine.done_today();
        let ids: Vec<&str> = done.items.iter().map(|each| each.id.as_str()).collect();
        // Newest first; the one done here is listed once, though both lists have it.
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(done.source, done::DoneSource::Source);
        assert!(done.ready && done.problem.is_none());
        assert!(done.items.iter().all(|each| each.no_restore.is_none()));
        assert!(!rig.events(DONE_EVENT).is_empty());

        // Taking "b" back: it shows again at once and the source is told.
        let key = done.items[0].key.clone();
        engine.restore(app, key).await.unwrap();
        assert_eq!(rig.shown(), ["Done here", "Still open"]);
        assert!(rig.todoist.open_task("b").is_some());
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert!(matches!(&last[0].kind, ChangeKind::Uncomplete { task_id } if task_id == "b"));
        let left: Vec<String> = engine.done_today().items.iter().map(|each| each.id.clone()).collect();
        assert_eq!(left, ["a"]);
        assert_eq!(engine.restore(app, "b@1".into()).await.unwrap_err(), "That task is no longer among the ones completed lately.");
    });
}

#[test]
fn switching_sends_the_ticks_and_leaves_the_other_source_alone_and_back_again_shows_its_copy_at_once() {
    let rig = rig("switch", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion]);
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.todoist.put(fake::task("t2", "Ticked just now"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        assert_eq!(rig.shown(), ["Ticked just now", "Todoist task"]);
        let infos = engine.source_infos();
        assert_eq!(
            infos.iter().map(|info| (info.kind, info.connected, info.active)).collect::<Vec<_>>(),
            [(SourceKind::Todoist, true, true), (SourceKind::Notion, true, false), (SourceKind::GoogleTasks, false, false)]
        );
        assert_eq!(infos[1].token_entry, "Tickpane (mock API): Notion integration token");
        assert_eq!(engine.token_entry(), "Tickpane (mock API): Todoist API token");

        // Ticked a moment before the switch: it goes to Todoist first, without waiting.
        engine.complete(app, "t2".into()).unwrap();
        rig.forget_events();
        engine.set_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!(closes(&rig.todoist.sent_changes().concat()), ["t2"]);
        assert!(rig.todoist.open_task("t2").is_none());
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        assert_eq!(engine.token_entry(), "Tickpane (mock API): Notion integration token");
        // Every page is told; Notion has nothing on this PC yet.
        for name in [FILTER_EVENT, DATA_EVENT, DONE_EVENT, STATUS_EVENT] {
            assert!(!rig.events(name).is_empty(), "{name}");
        }
        assert_eq!(rig.events(FILTER_EVENT)[0], Value::Null);
        assert!(!engine.bundle().status.has_snapshot);
        assert!(engine.bundle().data.closing.is_empty());

        // Todoist's copy was saved as it was left: without the task that was ticked.
        let kept = store::load(&rig.cache(SourceKind::Todoist));
        assert_eq!(kept.tasks.keys().collect::<Vec<_>>(), ["t1"]);
        assert_eq!(kept.closed_here.len(), 1);
        let todoist_copy = fs::read(rig.cache(SourceKind::Todoist)).unwrap();
        let todoist_calls = rig.todoist.calls().len();
        let todoist_requests = requests(&rig.todoist).len();

        // Notion in use: read, ticked, synced again.
        engine.cycle(app).await;
        assert_eq!(rig.shown(), ["Notion page"]);
        engine.complete(app, "n1".into()).unwrap();
        until("the Notion close to be settled", || engine.bundle().data.closing.is_empty()).await;
        engine.cycle(app).await;
        assert!(rig.cache(SourceKind::Notion).exists());

        // Nothing of Todoist's was touched meanwhile: not its file, not its secret, not the service.
        assert_eq!(fs::read(rig.cache(SourceKind::Todoist)).unwrap(), todoist_copy);
        assert_eq!(rig.todoist.calls().len(), todoist_calls);
        assert!(rig.secrets.log().is_empty());
        assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));

        // Back to Todoist: its copy shows at once, before any request.
        rig.todoist.put(fake::task("t3", "Added on the phone"));
        engine.set_source(app, SourceKind::Todoist).await.unwrap();
        assert_eq!(rig.shown(), ["Todoist task"]);
        assert!(engine.bundle().status.has_snapshot);
        assert_eq!(requests(&rig.todoist).len(), todoist_requests);
        // Its first read is a full one, which puts right anything the switch left half done.
        engine.cycle(app).await;
        assert!(matches!(requests(&rig.todoist).last(), Some(Call::Sync { cursor }) if cursor == FULL_SYNC_TOKEN));
        assert_eq!(rig.shown(), ["Added on the phone", "Todoist task"]);
        // And Notion's copy waits for it in turn.
        assert!(store::load(&rig.cache(SourceKind::Notion)).is_loaded());
        assert!(rig.secrets.log().is_empty());
    });
}

#[test]
fn switching_to_a_source_with_no_secret_shows_its_connect_screen() {
    let rig = connected("switch-empty", SourceKind::Todoist, &[("t1", "Todoist task")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.set_source(app, SourceKind::Notion).await.unwrap();
        let status = engine.bundle().status;
        assert_eq!((status.auth, status.has_snapshot), (Auth::Missing, false));
        assert_eq!(engine.cycle(app).await, WAIT_FOR_TOKEN);
        assert!(rig.notion.calls().is_empty());
        // Connecting it now makes it the one in use, with its tasks.
        rig.notion.put(fake::task("n1", "Notion page"));
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        engine.cycle(app).await;
        assert_eq!(rig.shown(), ["Notion page"]);
        // Switching to the one already in use changes nothing.
        engine.set_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        assert_eq!(rig.shown(), ["Notion page"]);
    });
}

#[test]
fn disconnecting_one_source_leaves_the_other_s_secret_and_copy() {
    let rig = rig("disconnect", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion]);
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        engine.set_source(app, SourceKind::Notion).await.unwrap();
        engine.cycle(app).await;
        assert!(rig.cache(SourceKind::Todoist).exists() && rig.cache(SourceKind::Notion).exists());

        // Todoist, not in use: its secret and copy go; what is on show stays.
        assert_eq!(engine.disconnect_source(app, SourceKind::Todoist).await.unwrap(), (None, false));
        assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)), None);
        assert!(!rig.cache(SourceKind::Todoist).exists());
        assert_eq!(rig.shown(), ["Notion page"]);
        assert_eq!(rig.secrets.secret(entry(SourceKind::Notion)).as_deref(), Some(NOTION_SECRET));
        assert!(rig.cache(SourceKind::Notion).exists());
        assert!(!engine.source_infos()[0].connected);

        // Connected again while not in use: the check's full sync becomes its copy.
        engine.connect_source(app, SourceKind::Todoist, TODOIST_SECRET.into()).await.unwrap();
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        assert_eq!(rig.shown(), ["Notion page"]);
        assert_eq!(store::load(&rig.cache(SourceKind::Todoist)).tasks.keys().collect::<Vec<_>>(), ["t1"]);
        let todoist_copy = fs::read(rig.cache(SourceKind::Todoist)).unwrap();

        // Notion, in use: its tasks leave the widget too, and Todoist's stay where they are.
        assert_eq!(engine.disconnect_source(app, SourceKind::Notion).await.unwrap(), (None, true));
        assert_eq!(rig.secrets.secret(entry(SourceKind::Notion)), None);
        assert!(!rig.cache(SourceKind::Notion).exists());
        assert_eq!(rig.shown(), Vec::<String>::new());
        assert_eq!(engine.bundle().status.auth, Auth::Missing);
        assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));
        assert_eq!(fs::read(rig.cache(SourceKind::Todoist)).unwrap(), todoist_copy);
        let infos = engine.source_infos();
        assert!(infos[0].connected && !infos[1].connected);
        let deleted: Vec<String> = rig.secrets.log().into_iter().filter(|each| each.starts_with("delete")).collect();
        assert_eq!(deleted, [format!("delete {}", entry(SourceKind::Todoist)), format!("delete {}", entry(SourceKind::Notion))]);
    });
}

#[test]
fn a_setup_problem_is_shown_and_the_loop_waits_until_it_is_woken() {
    let rig = rig("setup", SourceKind::Notion, &[SourceKind::Notion]);
    let (engine, app) = (rig.engine(), rig.handle());
    let problem = "Choose a Notion database in Settings.";
    rig.notion.fail(Op::Sync, ApiError::Setup(problem.into()));
    run(async {
        let wait = engine.cycle(app).await;
        assert_eq!(wait, WAIT_FOR_SETUP);
        // Asked again by itself before long, for a change made in the service.
        assert_eq!(wait, Duration::from_secs(5 * 60));
        let status = engine.bundle().status;
        assert_eq!((status.auth, status.phase), (Auth::Ok, Phase::Error));
        assert_eq!(status.setup.as_deref(), Some(problem));
        assert_eq!(status.error.as_deref(), Some(problem));
        assert_eq!(rig.events(STATUS_EVENT).last().unwrap()["setup"], problem);
        assert_eq!(engine.source_infos()[1].setup.as_deref(), Some(problem));
        // Only the source in use says so.
        assert_eq!(engine.source_infos()[0].setup, None);

        // Once it is put right, the next read clears it.
        rig.notion.put(fake::task("n1", "Notion page"));
        assert_eq!(engine.cycle(app).await, POLL_INTERVAL);
        let status = engine.bundle().status;
        assert_eq!((status.phase, status.setup, status.error), (Phase::Idle, None, None));
        assert_eq!(rig.shown(), ["Notion page"]);

        // A change the source cannot take for the same reason says so too, in its own words.
        rig.notion.fail(Op::Apply, ApiError::Setup(problem.into()));
        let refused = engine.update(app, edit(json!({ "id": "n1", "content": "Renamed" }))).await.unwrap_err();
        assert_eq!(refused, format!("Not saved. {problem}"));
        assert_eq!(engine.bundle().status.setup.as_deref(), Some(problem));
        assert_eq!(rig.shown(), ["Notion page"]);
    });
}

#[test]
fn texts_name_the_source_in_use() {
    let rig = connected("names", SourceKind::Notion, &[("n1", "Notion page")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.notion.fail(Op::Apply, ApiError::Network("no connection".into()));
        let failed = engine.update(app, edit(json!({ "id": "n1", "content": "Renamed" }))).await.unwrap_err();
        assert_eq!(failed, "Not saved. Notion could not be reached.");
        assert_eq!(engine.update(app, edit(json!({ "id": "x", "content": "y" }))).await.unwrap_err(), "That task is no longer in Notion.");
        assert_eq!(
            engine.connect_source(app, SourceKind::Notion, "wrong".into()).await.unwrap_err(),
            "Notion did not accept the integration token. Check that you copied all of it."
        );
        assert_eq!(engine.connect_source(app, SourceKind::Notion, "".into()).await.unwrap_err(), "Paste your integration token first.");
        rig.notion.fail(Op::Sync, ApiError::Network("no connection".into()));
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.error.as_deref(), Some("Could not reach Notion: no connection."));
        assert_eq!(engine.bundle().status.phase, Phase::Offline);

        engine.disconnect_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!(engine.complete(app, "n1".into()).unwrap_err(), "Connect your Notion account first.");
    });
}

#[test]
fn a_description_comes_with_the_task_or_from_the_source_when_asked() {
    let todoist = connected("description-inline", SourceKind::Todoist, &[]);
    let mut described = fake::task("1", "Call dentist");
    described.description = "Ask about [the bill](https://example.com/bill)".into();
    todoist.todoist.put(described);
    run(async {
        todoist.engine().cycle(todoist.handle()).await;
        let text = todoist.engine().description(todoist.handle(), "1").await.unwrap();
        assert_eq!(text.as_deref(), Some("Ask about [the bill](https://example.com/bill)"));
        // Todoist is not asked: the description came with the task.
        assert!(!todoist.todoist.calls().iter().any(|call| matches!(call, Call::Description(_))));
    });

    let notion = connected("description-asked", SourceKind::Notion, &[("p1", "Notion page")]);
    run(async {
        let text = notion.engine().description(notion.handle(), "p1").await.unwrap();
        assert_eq!(text.as_deref(), Some("About [p1](https://example.com/p1)"));
        assert_eq!(notion.engine().description(notion.handle(), "nope").await.unwrap_err(), "That task is no longer in Notion.");
        notion.notion.fail(Op::Description, ApiError::Server("it answered 502".into()));
        let failed = notion.engine().description(notion.handle(), "p1").await.unwrap_err();
        assert_eq!(failed, "The description could not be read. Notion had a problem. Try again in a moment.");
    });
}

#[test]
fn a_notion_mapping_is_put_in_use_and_the_copy_of_another_database_goes() {
    use crate::notion::client::script::{self, Script};
    use crate::notion::client::Method;
    use crate::source::notion::{DoneMapping, NotionMapping, NotionSource, ProjectKind, ProjectMapping, PropertyRef};

    // The database as Notion describes it, under either data source id.
    let schema = |data_source: &str| {
        json!({
            "object": "data_source", "id": data_source, "title": [{ "plain_text": "Tasks" }],
            "parent": { "type": "database_id", "database_id": format!("db-{data_source}") },
            "properties": {
                "Name": { "id": "title", "name": "Name", "type": "title", "title": {} },
                "Due": { "id": "d", "name": "Due", "type": "date", "date": {} },
                "Done": { "id": "x", "name": "Done", "type": "checkbox", "checkbox": {} },
                "Project": { "id": "p", "name": "Project", "type": "select", "select": { "options": [{ "id": "o1", "name": "Home", "color": "green" }] } }
            }
        })
    };
    let not_shared = "The Notion database “Tasks” is not shared with the Tickpane integration any more. In Notion, open it, choose ··· → Connections and add the integration, or choose another database in Settings.";
    let notion_api = Arc::new(
        Script::new()
            .on(Method::Get, "data_sources/ds1", vec![script::error(404, "object_not_found", "Could not find data_source with ID: ds1."), script::ok(schema("ds1"))])
            .on(Method::Get, "data_sources/ds2", vec![script::ok(schema("ds2"))])
            .on(Method::Post, "search", vec![script::ok(json!({ "object": "list", "results": [schema("ds1")], "next_cursor": null, "has_more": false }))]),
    );

    let property = |id: &str, name: &str| PropertyRef { id: id.into(), name: name.into() };
    let mapping = |data_source: &str, project: bool| NotionMapping {
        data_source_id: data_source.into(),
        database_id: format!("db-{data_source}"),
        database_name: "Tasks".into(),
        title: property("title", "Name"),
        date: property("d", "Due"),
        done: DoneMapping::Checkbox { property: property("x", "Done") },
        priority: None,
        project: project.then(|| ProjectMapping { kind: ProjectKind::Select, property: property("p", "Project") }),
        tags: None,
    };
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-notion-mapping", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let secrets = Arc::new(MemoryStore::default());
    secrets.put(entry(SourceKind::Notion), NOTION_SECRET);
    let notion = Arc::new(NotionSource::with_transport(Some(mapping("ds1", false)), notion_api.clone(), script::QUICK));
    let sources = Sources::with_notion(Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET)), notion.clone());
    let mut copy = Snapshot::default();
    copy.apply(SyncDelta { sync_token: "notion1|full=1".into(), full_sync: true, tasks: vec![fake::task("p1", "Page")], ..SyncDelta::default() }, 100);
    store::save(&dir.join(SourceKind::Notion.cache_file()), &copy).unwrap();

    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), true, dir.clone(), SourceKind::Notion, None, quick()));
    let (engine, handle) = (app.state::<SyncEngine>(), app.handle());
    run(async {
        // The database is not shared any more: the loop waits for something to change in Settings.
        assert_eq!(engine.cycle(handle).await, WAIT_FOR_SETUP);
        assert_eq!(engine.bundle().status.setup.as_deref(), Some(not_shared));
        assert_eq!(engine.source_infos()[1].setup.as_deref(), Some(not_shared));
        assert_eq!(engine.notion_databases().await.unwrap()[0].name, "Tasks");
        assert_eq!(engine.notion_schema("ds1").await.unwrap().suggested.date, property("d", "Due"));
        assert!(!engine.source_infos()[1].capabilities.projects);

        // A mapping that does not fit the database as it is now is refused, and nothing changes.
        let mut wrong = mapping("ds1", true);
        wrong.date = property("x", "Done");
        assert_eq!(
            engine.set_notion_mapping(handle, wrong).await.unwrap_err(),
            "The property “Done” of the Notion database “Tasks” is not a date property."
        );
        assert_eq!(notion.mapping(), Some(mapping("ds1", false)));
        assert_eq!(engine.bundle().status.setup.as_deref(), Some(not_shared));

        // The same database, now with a project: what Notion can do follows, and its copy stays.
        engine.set_notion_mapping(handle, mapping("ds1", true)).await.unwrap();
        assert!(engine.source_infos()[1].capabilities.projects);
        assert_eq!(notion.mapping(), Some(mapping("ds1", true)));
        assert_eq!(engine.bundle().status.setup, None);
        assert!(dir.join(SourceKind::Notion.cache_file()).exists());
        assert_eq!(engine.bundle().data.snapshot.tasks.len(), 1);

        // Another database: the copy of the first one goes.
        engine.set_notion_mapping(handle, mapping("ds2", true)).await.unwrap();
        assert!(!dir.join(SourceKind::Notion.cache_file()).exists());
        assert!(engine.bundle().data.snapshot.tasks.is_empty());
        assert!(!engine.bundle().status.has_snapshot);
        // The secret was not touched, and every check was made with it.
        assert!(secrets.log().is_empty());
        assert!(notion_api.sent().iter().all(|sent| sent.token == NOTION_SECRET));
    });
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_switch_waits_until_the_ticked_tasks_have_reached_the_source_in_use() {
    let rig = rig_with("switch-unsent", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion], patient());
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.todoist.put(fake::task("t2", "Ticked just now"));
    rig.todoist.put(fake::task("t3", "Ticked too"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        engine.complete(app, "t2".into()).unwrap();
        engine.complete(app, "t3".into()).unwrap();
        rig.todoist.fail(Op::Send, ApiError::Network("no connection".into()));
        // An event sent while another is being handled on another thread arrives a moment later.
        pause(100).await;
        rig.forget_events();

        let refused = engine.set_source(app, SourceKind::Notion).await.unwrap_err();
        assert_eq!(refused, "2 ticked tasks could not be sent to Todoist yet. Try again when Todoist can be reached.");
        // Nothing has changed: the same source, the same tasks, still ticked and Undo still on offer.
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        assert_eq!(engine.token_entry(), entry(SourceKind::Todoist));
        assert_eq!(rig.shown(), ["Todoist task"]);
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "t2".into(), undoable: true }, ClosingTask { id: "t3".into(), undoable: true }]);
        assert!(rig.events(DATA_EVENT).is_empty() && rig.events(FILTER_EVENT).is_empty());
        assert!(rig.todoist.open_task("t2").is_some());
        assert!(requests(&rig.notion).is_empty());

        // Todoist can be reached again: the ticks go first, under the same ids, and then the switch.
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        assert!(rig.todoist.open_task("t2").is_none() && rig.todoist.open_task("t3").is_none());
        let sends: Vec<Vec<Change>> = rig
            .todoist
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Send { changes } => Some(changes),
                _ => None,
            })
            .collect();
        assert_eq!(sends.len(), 2);
        assert_eq!(sends[0], sends[1]);
        assert_eq!(closes(&sends[1]), ["t2", "t3"]);
        let kept = store::load(&rig.cache(SourceKind::Todoist));
        assert_eq!(kept.tasks.keys().collect::<Vec<_>>(), ["t1"]);
    });
}

#[test]
fn disconnecting_goes_ahead_and_names_the_ticked_tasks_that_could_not_be_sent() {
    let rig = connected_with("disconnect-unsent", SourceKind::Notion, &[("n1", "Notion page"), ("n2", "Another")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, "n1".into()).unwrap();
        rig.notion.fail(Op::Send, ApiError::Server("it answered 503".into()));
        let (note, active) = engine.disconnect_source(app, SourceKind::Notion).await.unwrap();
        assert!(active);
        assert_eq!(note.as_deref(), Some("1 ticked task could not be sent to Notion before it was disconnected, so it is still open there."));
        // The token went all the same, and the tasks with it.
        assert_eq!(rig.secrets.secret(entry(SourceKind::Notion)), None);
        assert!(!rig.cache(SourceKind::Notion).exists());
        assert_eq!(engine.bundle().status.auth, Auth::Missing);
        assert!(engine.bundle().data.closing.is_empty());
        assert!(rig.notion.open_task("n1").is_some());

        // Two that could not be sent, and then none at all.
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        engine.cycle(app).await;
        engine.complete(app, "n1".into()).unwrap();
        engine.complete(app, "n2".into()).unwrap();
        rig.notion.fail(Op::Send, ApiError::Network("no connection".into()));
        let (note, _) = engine.disconnect_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!(note.as_deref(), Some("2 ticked tasks could not be sent to Notion before it was disconnected, so they are still open there."));
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        engine.cycle(app).await;
        assert_eq!(engine.disconnect_source(app, SourceKind::Notion).await.unwrap(), (None, true));
    });
}

#[test]
fn another_notion_database_waits_until_the_ticked_tasks_have_been_sent() {
    use crate::notion::client::script::{self, Script};
    use crate::notion::client::Method;
    use crate::source::notion::{DoneMapping, NotionMapping, NotionSource, PropertyRef};

    let schema = |data_source: &str| {
        json!({
            "object": "data_source", "id": data_source, "title": [{ "plain_text": "Tasks" }],
            "parent": { "type": "database_id", "database_id": format!("db-{data_source}") },
            "properties": {
                "Name": { "id": "title", "name": "Name", "type": "title", "title": {} },
                "Due": { "id": "d", "name": "Due", "type": "date", "date": {} },
                "Done": { "id": "x", "name": "Done", "type": "checkbox", "checkbox": {} }
            }
        })
    };
    let done_page = json!({
        "object": "page", "id": "p1", "in_trash": false,
        "properties": {
            "Name": { "id": "title", "type": "title", "title": [{ "plain_text": "Page" }] },
            "Due": { "id": "d", "type": "date", "date": null },
            "Done": { "id": "x", "type": "checkbox", "checkbox": true }
        }
    });
    let notion_api = Arc::new(
        Script::new()
            .on(Method::Get, "data_sources/ds2", vec![script::ok(schema("ds2"))])
            .on(Method::Patch, "pages/p1", vec![script::error(503, "service_unavailable", "Unavailable."), script::ok(done_page)]),
    );
    let property = |id: &str, name: &str| PropertyRef { id: id.into(), name: name.into() };
    let mapping = |data_source: &str| NotionMapping {
        data_source_id: data_source.into(),
        database_id: format!("db-{data_source}"),
        database_name: "Tasks".into(),
        title: property("title", "Name"),
        date: property("d", "Due"),
        done: DoneMapping::Checkbox { property: property("x", "Done") },
        priority: None,
        project: None,
        tags: None,
    };
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-notion-unsent", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let cache = dir.join(SourceKind::Notion.cache_file());
    let secrets = Arc::new(MemoryStore::default());
    secrets.put(entry(SourceKind::Notion), NOTION_SECRET);
    let notion = Arc::new(NotionSource::with_transport(Some(mapping("ds1")), notion_api.clone(), script::QUICK));
    let sources = Sources::with_notion(Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET)), notion.clone());
    let mut copy = Snapshot::default();
    copy.apply(SyncDelta { sync_token: "notion1|full=1".into(), full_sync: true, tasks: vec![fake::task("p1", "Page")], ..SyncDelta::default() }, 100);
    store::save(&cache, &copy).unwrap();

    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets, true, dir.clone(), SourceKind::Notion, None, patient()));
    let (engine, handle) = (app.state::<SyncEngine>(), app.handle());
    run(async {
        engine.complete(handle, "p1".into()).unwrap();
        let refused = engine.set_notion_mapping(handle, mapping("ds2")).await.unwrap_err();
        assert_eq!(refused, "1 ticked task could not be sent to Notion yet. Try again when Notion can be reached.");
        // Nothing has changed: the same database, its copy, the tick.
        assert_eq!(notion.mapping(), Some(mapping("ds1")));
        assert!(cache.exists());
        assert_eq!(engine.bundle().data.snapshot.tasks.len(), 1);
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "p1".into(), undoable: true }]);

        // Notion answers again: the tick goes first, then the other database is put in use.
        engine.set_notion_mapping(handle, mapping("ds2")).await.unwrap();
        assert_eq!(notion.mapping(), Some(mapping("ds2")));
        assert!(!cache.exists());
        assert!(engine.bundle().data.closing.is_empty());
        let patches: Vec<String> = notion_api.sent().into_iter().filter(|sent| sent.method == Method::Patch).map(|sent| sent.path).collect();
        assert_eq!(patches, ["pages/p1", "pages/p1"]);
    });
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_setup_problem_is_asked_about_again_within_minutes_and_a_refused_token_still_waits() {
    let rig = rig("setup-again", SourceKind::Notion, &[SourceKind::Notion]);
    rig.notion.put(fake::task("n1", "Notion page"));
    rig.notion.fail(Op::Sync, ApiError::Setup("The Notion database “Tasks” is not shared with the Tickpane integration any more.".into()));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        assert_eq!(engine.cycle(app).await, Duration::from_secs(5 * 60));
        assert!(engine.bundle().status.setup.is_some());
        // Shared again in Notion: the read the timer makes finds it, with nothing woken.
        assert_eq!(engine.cycle(app).await, POLL_INTERVAL);
        assert_eq!(engine.bundle().status.setup, None);
        assert_eq!(rig.shown(), ["Notion page"]);
        // A token the source turns down is another matter: only a new one helps.
        rig.notion.fail(Op::Sync, ApiError::Unauthorized);
        assert_eq!(engine.cycle(app).await, Duration::from_secs(60 * 60));
    });
}

#[test]
fn choosing_the_source_already_in_use_changes_nothing() {
    let rig = connected("switch-same", SourceKind::Todoist, &[("t1", "Todoist task")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let asked = requests(&rig.todoist).len();
        pause(100).await;
        rig.forget_events();
        assert!(!engine.set_source(app, SourceKind::Todoist).await.unwrap());
        // Not a switch: the pages are told nothing and the source is asked nothing.
        for name in [DATA_EVENT, STATUS_EVENT, FILTER_EVENT] {
            assert!(rig.events(name).is_empty(), "{name}");
        }
        assert_eq!(requests(&rig.todoist).len(), asked);
        assert!(requests(&rig.notion).is_empty());
        assert_eq!(rig.shown(), ["Todoist task"]);
        assert!(engine.bundle().status.has_snapshot);
        // Another source is a switch.
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!(engine.active_kind(), SourceKind::Notion);
    });
}

#[test]
fn a_write_that_reads_nothing_back_does_not_count_as_a_sync() {
    let rig = connected("writes-only", SourceKind::Notion, &[("n1", "Notion page")]);
    rig.notion.answer_writes_only();
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let read_at = engine.bundle().status.synced_at.unwrap();
        let cursor = engine.lock().snapshot.sync_token.clone();
        pause(20).await;
        engine.update(app, edit(json!({ "id": "n1", "content": "Renamed" }))).await.unwrap();
        // The answer shows, but the footer and the reminders still go by the last read.
        assert_eq!(rig.shown(), ["Renamed"]);
        assert_eq!(engine.bundle().status.synced_at, Some(read_at));
        assert_eq!(rig.events(STATUS_EVENT).last().unwrap()["syncedAt"], read_at);
        assert_eq!(engine.lock().snapshot.sync_token, cursor);
        // A read moves it on.
        engine.cycle(app).await;
        assert!(engine.bundle().status.synced_at.unwrap() > read_at);
    });

    // Todoist reads back with its writes, so they count, as they always have.
    let todoist = connected("writes-read-back", SourceKind::Todoist, &[("t1", "Todoist task")]);
    run(async {
        let read_at = todoist.engine().bundle().status.synced_at.unwrap();
        pause(20).await;
        todoist.engine().update(todoist.handle(), edit(json!({ "id": "t1", "content": "Renamed" }))).await.unwrap();
        assert!(todoist.engine().bundle().status.synced_at.unwrap() > read_at);
    });
}

#[test]
fn a_change_the_source_turns_down_itself_is_not_blamed_on_the_service() {
    let rig = connected("refused-here", SourceKind::Notion, &[("n1", "Notion page"), ("n2", "Another")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.notion.refuse_here("n1", "No option of “Priority” stands for P2.");
    rig.notion.refuse("n2", "Could not find page");
    run(async {
        let refused = engine.update(app, edit(json!({ "id": "n1", "priority": 3 }))).await.unwrap_err();
        assert_eq!(refused, "Not changed. No option of “Priority” stands for P2.");
        assert_eq!(engine.lock().snapshot.tasks["n1"].priority, 1);
        // One the service turns down is still its own.
        let refused = engine.update(app, edit(json!({ "id": "n2", "content": "Renamed" }))).await.unwrap_err();
        assert_eq!(refused, "Notion did not accept the change. Could not find page.");
        assert_eq!(rig.shown(), ["Another", "Notion page"]);
        // Of several, each reason stands on its own, as before.
        let unchanged = engine.update_many(app, vec![edit(json!({ "id": "n1", "priority": 3 }))]).await.unwrap();
        assert_eq!(unchanged, [Unchanged { id: "n1".into(), name: "Notion page".into(), reason: "No option of “Priority” stands for P2.".into() }]);
    });
}

// ---------------------------------------------------------------- Google Tasks

#[test]
fn a_source_that_refuses_the_switch_is_not_put_in_use() {
    let rig = connected("switch-refused", SourceKind::Todoist, &[("t1", "Todoist task")]);
    let (engine, app) = (rig.engine(), rig.handle());
    let reason = "Google Tasks was not allowed when you signed in. Sign in with Google again and leave Tasks ticked.";
    rig.google.refuse_switch(reason);
    rig.secrets.put(entry(SourceKind::GoogleTasks), GOOGLE_SECRET);
    run(async {
        assert_eq!(engine.set_source(app, SourceKind::GoogleTasks).await.unwrap_err(), reason);
        // Nothing changed: the same source, the same tasks, and nothing asked of Google Tasks.
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        assert_eq!(rig.shown(), ["Todoist task"]);
        assert_eq!(engine.bundle().status.auth, Auth::Ok);
        assert!(rig.google.calls().is_empty());
    });
}

#[test]
fn disconnecting_ends_the_account_with_its_source_before_the_secret_goes() {
    let rig = connected_with("forget-account", SourceKind::GoogleTasks, &[("g1", "Google task")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // A source that cannot end the account stops the disconnect, and nothing more changes.
        rig.google.answer_forget(Err("Could not remove the sign-in.".into()));
        assert_eq!(engine.disconnect_source(app, SourceKind::GoogleTasks).await.unwrap_err(), "Could not remove the sign-in.");
        assert_eq!(rig.secrets.secret(entry(SourceKind::GoogleTasks)).as_deref(), Some(GOOGLE_SECRET));
        assert_eq!(rig.shown(), ["Google task"]);

        // Its note comes after the one about ticked tasks that could not be sent.
        engine.complete(app, "g1".into()).unwrap();
        rig.google.fail(Op::Send, ApiError::Network("no connection".into()));
        rig.google.answer_forget(Ok(Some("Signed out on this PC.".into())));
        let (note, active) = engine.disconnect_source(app, SourceKind::GoogleTasks).await.unwrap();
        assert!(active);
        assert_eq!(
            note.as_deref(),
            Some("1 ticked task could not be sent to Google Tasks before it was disconnected, so it is still open there. Signed out on this PC.")
        );
        // The source was given the secret in use; it and the copy are gone.
        assert_eq!(rig.google.forgotten(), [Some(GOOGLE_SECRET.to_string()), Some(GOOGLE_SECRET.to_string())]);
        assert_eq!(rig.secrets.secret(entry(SourceKind::GoogleTasks)), None);
        assert!(!rig.cache(SourceKind::GoogleTasks).exists());
        assert_eq!(engine.bundle().status.auth, Auth::Missing);

        // Not in use: the saved secret is handed over, or none when there is none.
        rig.secrets.put(entry(SourceKind::GoogleTasks), GOOGLE_SECRET);
        rig.google.answer_forget(Ok(None));
        engine.connect_source(app, SourceKind::Todoist, TODOIST_SECRET.into()).await.unwrap();
        engine.set_source(app, SourceKind::Todoist).await.unwrap();
        assert_eq!(engine.disconnect_source(app, SourceKind::GoogleTasks).await.unwrap(), (None, false));
        assert_eq!(engine.disconnect_source(app, SourceKind::GoogleTasks).await.unwrap(), (None, false));
        assert_eq!(rig.google.forgotten()[2..], [Some(GOOGLE_SECRET.to_string()), None]);
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
    });
}

/// An engine with the real Google Tasks source on a scripted Google, its
/// sign-in (with `scope`) in the same store in memory as the other secrets.
struct GoogleRig {
    app: App<MockRuntime>,
    secrets: Arc<MemoryStore>,
    script: Arc<crate::google::http::script::Script>,
    auth: Arc<GoogleAuth>,
    todoist: Arc<FakeSource>,
    dir: PathBuf,
}

impl Drop for GoogleRig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn google_rig(name: &str, active: SourceKind, script: crate::google::http::script::Script, scope: Option<&str>) -> GoogleRig {
    use crate::google::http::script::{self, Script};
    use crate::google::http::Method;
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let script: Arc<Script> = Arc::new(script.on(Method::Post, "/token", vec![script::access("access-1")]));
    let secrets = crate::google::testing::store(scope.map(|scope| ("refresh-1", scope)));
    secrets.put(entry(SourceKind::Todoist), TODOIST_SECRET);
    let auth = crate::google::testing::auth(&secrets, &script);
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    todoist.put(fake::task("t1", "Todoist task"));
    let google = Arc::new(crate::source::google_tasks::GoogleTasksSource::new(auth.clone()));
    let sources = Sources::of(todoist.clone(), Arc::new(FakeSource::plain(SourceKind::Notion, NOTION_SECRET)), google);
    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), true, dir.clone(), active, None, patient()));
    GoogleRig { app, secrets, script, auth, todoist, dir }
}

fn google_lists() -> crate::google::http::script::Script {
    use crate::google::http::script::{self, Script};
    use crate::google::http::Method;
    Script::new()
        .on(Method::Get, "/tasks/v1/users/@me/lists", vec![script::ok(json!({ "items": [{ "id": "l1", "title": "My Tasks" }] }))])
        .on(Method::Get, "/tasks/v1/lists/l1/tasks", vec![script::ok(json!({ "items": [{ "id": "g1", "title": "Google task", "status": "needsAction" }] }))])
}

#[test]
fn signing_out_of_google_sends_the_ticks_then_revokes_then_removes_the_sign_in_and_the_copy() {
    use crate::google::http::script;
    use crate::google::http::Method;
    let lists = google_lists()
        .on(Method::Patch, "/tasks/v1/lists/l1/tasks/g1", vec![script::ok(json!({ "id": "g1", "title": "Google task", "status": "completed" }))])
        .on(Method::Post, "/revoke", vec![script::ok(json!({}))]);
    let rig = google_rig("google-sign-out", SourceKind::GoogleTasks, lists, Some(crate::google::TASKS_SCOPE));
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    run(async {
        engine.cycle(app).await;
        assert!(rig.dir.join(SourceKind::GoogleTasks.cache_file()).exists());
        engine.complete(app, "g1".into()).unwrap();
        let (note, active) = engine.disconnect_source(app, SourceKind::GoogleTasks).await.unwrap();
        assert_eq!((note, active), (None, true));
    });
    // The tick went out before the sign-in was revoked (the engine may read the done list meanwhile).
    let paths = rig.script.paths();
    let patch = paths.iter().position(|path| path == "Patch /tasks/v1/lists/l1/tasks/g1").expect("the tick was sent");
    let revoke = paths.iter().position(|path| path == "Post /revoke").expect("the sign-in was revoked");
    assert!(patch < revoke, "{paths:?}");
    assert_eq!(rig.script.sent()[revoke].form("token"), Some("refresh-1"));
    // The sign-in and the Google Tasks copy are gone; the OAuth client and Todoist stay.
    assert_eq!(rig.secrets.secret(crate::google::sign_in_entry(true)), None);
    assert!(rig.secrets.secret(crate::google::client_entry(true)).is_some());
    assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));
    assert!(!rig.dir.join(SourceKind::GoogleTasks.cache_file()).exists());
    assert!(!rig.auth.status().signed_in);
    assert_eq!(rig.app.state::<SyncEngine>().bundle().status.auth, Auth::Missing);
}

#[test]
fn signing_out_of_google_that_cannot_be_reached_says_so_and_signs_out_here() {
    use crate::google::http::Method;
    let script = crate::google::http::script::Script::new().on_results(Method::Post, "/revoke", vec![Err("no connection".into())]);
    let rig = google_rig("google-sign-out-offline", SourceKind::Todoist, script, Some(crate::google::TASKS_SCOPE));
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    let (note, active) = run(engine.disconnect_source(app, SourceKind::GoogleTasks)).unwrap();
    assert!(!active);
    assert_eq!(note.as_deref(), Some(crate::google::REVOKE_FAILED));
    assert_eq!(rig.secrets.secret(crate::google::sign_in_entry(true)), None);
    assert!(rig.secrets.secret(crate::google::client_entry(true)).is_some());
    assert!(!engine.source_infos()[2].connected);
}

#[test]
fn switching_to_google_tasks_signed_in_without_tasks_is_refused_with_what_to_do() {
    use crate::google::{CALENDAR_EVENTS_SCOPE, CALENDAR_LIST_SCOPE};
    let scope = format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}");
    let rig = google_rig("google-not-allowed", SourceKind::Todoist, google_lists(), Some(&scope));
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    let not_allowed = "Google Tasks was not allowed when you signed in. Sign in with Google again and leave Tasks ticked.";
    run(async {
        engine.cycle(app).await;
        assert_eq!(engine.set_source(app, SourceKind::GoogleTasks).await.unwrap_err(), not_allowed);
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
    });
    let google = &engine.source_infos()[2];
    assert_eq!((google.kind, google.name, google.connected), (SourceKind::GoogleTasks, "Google Tasks", true));
    assert_eq!(google.setup.as_deref(), Some(not_allowed));
    assert!(google.capabilities.edit_descriptions && google.capabilities.choose_project_on_add);
    // Nothing was asked of Google.
    assert!(rig.script.sent().is_empty());
    assert!(!rig.todoist.calls().is_empty());
}

#[test]
fn a_google_sign_in_is_put_in_use_with_its_tasks_or_with_what_stands_in_the_way() {
    use crate::google::{CALENDAR_EVENTS_SCOPE, CALENDAR_LIST_SCOPE, TASKS_SCOPE};
    // Signed in for the first time while Google Tasks is the source: its tasks show at once.
    let rig = google_rig("google-take", SourceKind::GoogleTasks, google_lists(), None);
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    assert_eq!(engine.bundle().status.auth, Auth::Missing);
    let secret = crate::google::testing::entry("refresh-1", TASKS_SCOPE);
    rig.secrets.put(crate::google::sign_in_entry(true), &secret);
    assert_eq!(run(engine.take_secret(app, SourceKind::GoogleTasks, secret.clone())), None);
    let bundle = engine.bundle();
    assert_eq!((bundle.status.auth, bundle.status.has_snapshot), (Auth::Ok, true));
    let names: Vec<&str> = bundle.data.snapshot.tasks.iter().map(|task| task.content.as_str()).collect();
    assert_eq!(names, ["Google task"]);
    assert!(engine.source_infos()[2].connected);
    // The secret was saved by the sign-in, not again here.
    assert!(!rig.secrets.log().iter().any(|each| each == &format!("save {}", crate::google::sign_in_entry(true))));

    // Signed in again for the calendar only: in use all the same, saying why the tasks cannot be read.
    let calendar = crate::google::testing::entry("refresh-2", &format!("{CALENDAR_LIST_SCOPE} {CALENDAR_EVENTS_SCOPE}"));
    let problem = run(engine.take_secret(app, SourceKind::GoogleTasks, calendar)).unwrap();
    assert_eq!(problem, "Google Tasks was not allowed when you signed in. Sign in with Google again and leave Tasks ticked.");
    assert!(!engine.bundle().status.has_snapshot);
    assert_eq!(run(engine.cycle(app)), WAIT_FOR_SETUP);
    assert_eq!(engine.bundle().status.setup.as_deref(), Some(problem.as_str()));
}
