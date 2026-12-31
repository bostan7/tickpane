//! The engine run against stand-in sources (`source::fake`) on Tauri's mock
//! runtime: no window, no network, and secrets in memory only.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::test::{mock_app, MockRuntime};
use tauri::{App, AppHandle, Listener, Manager, State};

use super::done::DONE_EVENT;
use super::*;
use crate::credentials::MemoryStore;
use crate::google::GoogleAuth;
use crate::source::fake::{self, Call, FakeSource, Op};
use crate::source::model::DueInput;
use crate::source::{Change, ChangeKind, NewTask, Source};

const TODOIST_SECRET: &str = "todoist-secret";
const NOTION_SECRET: &str = "notion-secret";
const GOOGLE_SECRET: &str = "google-secret";
const MARKDOWN_SECRET: &str = r"D:\Notes\Stand-in";
const NOTICE_EVENT: &str = "task-notice";

/// Every event the engine of an app has sent, in order, with what it said:
/// what the pages hear. Kept in the app's managed state; `emit` writes each
/// down itself (`record`), in the thread that sends it.
///
/// Not heard through Tauri's `listen_any`. While one thread is in the middle
/// of sending an event, any event, what another thread sends is put aside for
/// the listeners on this side. It reaches them late, after newer ones: right
/// after the event being sent if that one has a listener too, else only after
/// a later event that has one, or never. The pages are not told that way (an
/// event goes to the web views before it comes to these listeners), so a test
/// that listened so would see faults that are not there.
#[derive(Default)]
struct Sent(Mutex<Vec<(String, Value)>>);

/// Writes an event down once it has been sent, for an app that keeps a record.
pub(super) fn record<R: Runtime>(app: &AppHandle<R>, event: &str, payload: &impl Serialize) {
    if let Some(sent) = app.try_state::<Sent>() {
        sent.0.lock().unwrap().push((event.to_string(), serde_json::to_value(payload).unwrap()));
    }
}

/// What the events of this name have said so far, in the order they were sent.
fn sent(app: &AppHandle<MockRuntime>, name: &str) -> Vec<Value> {
    app.state::<Sent>().0.lock().unwrap().iter().filter(|(each, _)| each == name).map(|(_, payload)| payload.clone()).collect()
}

/// Waits until the pages have been sent an event of this name that `says` so.
/// To wait for what the engine holds is not enough before events are counted
/// or forgotten: an event is sent after what it tells of is in place.
async fn heard(app: &AppHandle<MockRuntime>, what: &str, name: &str, says: impl Fn(&Value) -> bool) {
    until(what, || sent(app, name).iter().any(&says)).await;
}

struct Rig {
    app: App<MockRuntime>,
    todoist: Arc<FakeSource>,
    notion: Arc<FakeSource>,
    google: Arc<FakeSource>,
    markdown: Arc<FakeSource>,
    microsoft: Arc<FakeSource>,
    secrets: Arc<MemoryStore>,
    /// The config folder's file of secrets that are none (`LocalStore`), in memory.
    local: Arc<MemoryStore>,
    dir: PathBuf,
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
        SourceKind::Markdown => MARKDOWN_SECRET,
        SourceKind::MicrosoftTodo => fake::MICROSOFT_SECRET,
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
    shown_rig(name, &[active], active, saved, timings)
}

/// An engine showing `shown`, new tasks going to `default`, with secrets saved for `saved`.
fn shown_rig(name: &str, shown: &[SourceKind], default: SourceKind, saved: &[SourceKind], timings: Timings) -> Rig {
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    let local = Arc::new(MemoryStore::default());
    for kind in saved {
        let store = if kind.keeps_secret_locally() { &local } else { &secrets };
        store.put(entry(*kind), secret_of(*kind));
    }
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    let notion = Arc::new(FakeSource::plain(SourceKind::Notion, NOTION_SECRET));
    let google = Arc::new(FakeSource::plain(SourceKind::GoogleTasks, GOOGLE_SECRET));
    let markdown = Arc::new(FakeSource::plain(SourceKind::Markdown, MARKDOWN_SECRET));
    let microsoft = Arc::new(FakeSource::plain(SourceKind::MicrosoftTodo, fake::MICROSOFT_SECRET));
    let sources = Sources::of_five(todoist.clone(), notion.clone(), google.clone(), markdown.clone(), microsoft.clone());
    let engine = SyncEngine::with_parts(sources, secrets.clone(), local.clone(), true, dir.clone(), shown, default, None, timings);

    let app = mock_app();
    app.manage(engine);
    app.manage(Sent::default());
    Rig { app, todoist, notion, google, markdown, microsoft, secrets, local, dir }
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
            SourceKind::Markdown => &self.markdown,
            SourceKind::MicrosoftTodo => &self.microsoft,
        }
    }

    fn cache(&self, kind: SourceKind) -> PathBuf {
        self.dir.join(kind.cache_file())
    }

    fn queue(&self, kind: SourceKind) -> PathBuf {
        self.dir.join(kind.queue_file())
    }

    /// A second engine on the same folder, secrets and services: what the
    /// next start of the app finds.
    fn restart(&self, active: SourceKind, timings: Timings) -> App<MockRuntime> {
        let sources = Sources::of_five(self.todoist.clone(), self.notion.clone(), self.google.clone(), self.markdown.clone(), self.microsoft.clone());
        let app = mock_app();
        app.manage(SyncEngine::with_parts(sources, self.secrets.clone(), self.local.clone(), true, self.dir.clone(), &[active], active, None, timings));
        app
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
        sent(self.handle(), name)
    }

    fn forget_events(&self) {
        self.app.state::<Sent>().0.lock().unwrap().clear();
    }

    async fn heard(&self, what: &str, name: &str, says: impl Fn(&Value) -> bool) {
        heard(self.handle(), what, name, says).await;
    }

    /// Waits until the page has been sent a done list read since `id` was
    /// completed, and returns the completion's key in it. Until that list has
    /// been read, a task completed here is listed with the time noted here,
    /// which may be a moment later than the service's: the key changes.
    async fn listed(&self, kind: SourceKind, id: &str) -> String {
        until("the task to be completed", || self.fake(kind).completed_at(id).is_some()).await;
        let key = format!("{id}@{}", self.fake(kind).completed_at(id).unwrap());
        let lists = |done: &Value| done["items"].as_array().is_some_and(|items| items.iter().any(|item| item["key"] == key.as_str()));
        self.heard("the completion to be listed", DONE_EVENT, lists).await;
        key
    }
}

/// What the tests of one source ask of the engine, in the shapes they asked
/// the engine of 0.18.0: what concerns one source goes to the default lane,
/// which, with one source shown, is the only one.
impl SyncEngine {
    fn bundle(&self) -> DataBundle {
        self.default_lane().bundle()
    }

    async fn cycle<R: Runtime>(&self, app: &AppHandle<R>) -> Duration {
        self.default_lane().cycle(app).await
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.default_lane().lock()
    }

    fn active_kind(&self) -> SourceKind {
        self.default_kind()
    }

    fn default_done(&self) -> DoneToday {
        self.default_lane().done_today()
    }

    async fn add<R: Runtime>(&self, app: &AppHandle<R>, text: String, due: Option<DueInput>, project_id: Option<String>) -> Result<Option<Task>, String> {
        self.add_with(app, None, text, due, project_id, None, Vec::new()).await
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
fn an_unreachable_source_is_tried_at_least_every_half_minute_while_changes_wait() {
    let rig = connected("retry", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // With nothing waiting, the waits grow as before.
        for expected in [15, 30, 60, 120, 120] {
            rig.todoist.fail(Op::Sync, ApiError::Network("no connection".into()));
            assert_eq!(engine.cycle(app).await, std::time::Duration::from_secs(expected));
        }
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.complete(app, None, "1".into()).unwrap();
        until("the close to join the queue", || engine.bundle().status.pending == 1).await;
        // A change waits: the source is asked again within half a minute.
        rig.todoist.fail(Op::Sync, ApiError::Network("no connection".into()));
        assert_eq!(engine.cycle(app).await, std::time::Duration::from_secs(30));
    });
}

#[test]
fn a_tick_goes_out_after_the_undo_window_and_after_a_network_error_waits_in_the_queue_for_the_next_sync() {
    let rig = connected("tick", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.complete(app, None, "1".into()).unwrap();
        // It leaves the list at once, with Undo on offer, and nothing has been sent.
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "1".into(), undoable: true }]);
        assert_eq!(rig.shown(), ["Buy milk"]);
        assert!(rig.todoist.sent_changes().is_empty());

        // In the queue, then in its file, and then the page is told.
        rig.heard("the close to join the queue", STATUS_EVENT, |status| status["pending"] == 1).await;
        // Still out of sight, past its Undo, written down, and not tried again before a sync.
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "1".into(), undoable: false }]);
        assert!(engine.bundle().data.closed.is_empty(), "nothing has gone through yet");
        assert_eq!(engine.bundle().data.pending[0].kind, queue::PendingKind::Close);
        assert_eq!(rig.shown(), ["Buy milk"]);
        assert!(rig.queue(SourceKind::Todoist).exists());
        assert_eq!(engine.bundle().status.pending_error.as_deref(), Some("Could not reach Todoist: no connection."));
        assert_eq!(engine.pending_items()[0].label, "Complete “Call dentist”");
        assert_eq!(engine.pending_items()[0].attempts, 1);
        pause(200).await;
        assert_eq!(rig.todoist.sent_changes().len(), 1);
        assert!(rig.events(NOTICE_EVENT).is_empty());
        assert_eq!(rig.events(STATUS_EVENT).last().unwrap()["pending"], 1);

        // The next sync sends it, under the same id.
        engine.cycle(app).await;
        let sent = rig.todoist.sent_changes();
        assert_eq!(sent.len(), 2, "one attempt that failed and one that went through");
        assert_eq!(sent[0], sent[1], "sent again as the same change, under the same id");
        assert_eq!(closes(&sent[0]), ["1"]);
        assert!(engine.bundle().data.closing.is_empty());
        assert_eq!((engine.bundle().status.pending, engine.bundle().status.pending_error), (0, None));
        assert_eq!(rig.shown(), ["Buy milk"]);
        assert!(rig.todoist.open_task("1").is_none());
        assert!(!rig.queue(SourceKind::Todoist).exists());
        // Remembered for "done today", and the page hears that it went through.
        let remembered: Vec<String> = engine.lock().snapshot.closed_here.iter().map(|each| each.task.content.clone()).collect();
        assert_eq!(remembered, ["Call dentist"]);
        assert_eq!(engine.bundle().data.closed.iter().map(|each| each.id.as_str()).collect::<Vec<_>>(), ["1"]);
        assert!(rig.events(NOTICE_EVENT).is_empty());
    });
}

#[test]
fn undo_within_the_window_sends_nothing() {
    let rig = connected("undo", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, None, "1".into()).unwrap();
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
        engine.complete(app, None, "1".into()).unwrap();
        until("the notice", || !rig.events(NOTICE_EVENT).is_empty()).await;
        assert_eq!(rig.events(NOTICE_EVENT), [json!({ "tasks": ["Call dentist"], "reason": "Item not found." })]);
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);
        let data = engine.bundle().data;
        assert!(data.closing.is_empty() && data.closed.is_empty(), "back, and not as one that was done");
        assert!(engine.lock().snapshot.closed_here.is_empty());
    });
}

#[test]
fn an_edit_that_is_refused_is_put_back_and_one_that_cannot_be_sent_waits_in_the_queue() {
    let rig = connected("edit", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.todoist.refuse("1", "Item not found");
        let refused = engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap_err();
        assert_eq!(refused, "Todoist did not accept the change. Item not found.");
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist"]);
        assert_eq!(engine.bundle().status.pending, 0);

        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        // It shows, marked as waiting; the snapshot keeps what Todoist said.
        assert_eq!(rig.shown(), ["Buy oat milk", "Call dentist"]);
        assert_eq!(engine.lock().snapshot.tasks["2"].content, "Buy milk");
        let data = engine.bundle().data;
        assert_eq!(data.pending.len(), 1);
        assert_eq!((data.pending[0].id.as_str(), data.pending[0].kind), ("2", queue::PendingKind::Edit));
        assert_eq!(rig.events(DATA_EVENT).last().unwrap()["pending"][0]["kind"], "edit");
        assert_eq!(engine.pending_items()[0].label, "Rename “Buy milk”");

        // The next sync sends it.
        engine.cycle(app).await;
        assert_eq!(rig.todoist.open_task("2").unwrap().content, "Buy oat milk");
        assert!(engine.bundle().data.pending.is_empty());
        assert_eq!(rig.shown(), ["Buy oat milk", "Call dentist"]);

        // And one that goes through at once stays, as the source now has it.
        engine.update(app, edit(json!({ "id": "2", "priority": 4 }))).await.unwrap();
        assert_eq!(rig.todoist.open_task("2").unwrap().priority, 4);
        assert_eq!(engine.bundle().status.pending, 0);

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
        let asked = rig.notion.calls().into_iter().find_map(|call| match call { Call::Add(task, _) => Some(task), _ => None }).unwrap();
        assert_eq!(asked, NewTask { text: "Buy milk".into(), due: Some(due), project_id: Some("work".into()), ..NewTask::default() });
        // It shows at once.
        assert_eq!(rig.shown(), ["Buy milk", "Existing page"]);

        // A date that cannot be read is stopped before anything is sent.
        let odd: DueInput = serde_json::from_value(json!({ "date": "tomorrow" })).unwrap();
        assert_eq!(engine.add(app, "Call mum".into(), Some(odd), None).await.unwrap_err(), "That date could not be read.");
        assert_eq!(engine.add(app, "   ".into(), None, None).await.unwrap_err(), "Type a task first.");
        let adds = rig.notion.calls().into_iter().filter(|call| matches!(call, Call::Add(..))).count();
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
        let asked = rig.todoist.calls().into_iter().find_map(|call| match call { Call::Add(task, _) => Some(task), _ => None }).unwrap();
        assert_eq!(asked, NewTask { text: "Call dentist tomorrow 9am #Personal".into(), due: None, project_id: None, ..NewTask::default() });
    });
}

#[test]
fn done_today_merges_the_source_s_list_with_what_was_completed_here_and_a_completion_can_be_restored() {
    let rig = connected("done", SourceKind::Todoist, &[("a", "Done on the phone"), ("b", "Done here"), ("c", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.todoist.complete_elsewhere("a", now_ms() - 60 * 60 * 1000);
        engine.complete(app, None, "b".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        // The page is told once Todoist's list has been read again.
        let key = rig.listed(SourceKind::Todoist, "b").await;

        let done = engine.default_done();
        let ids: Vec<&str> = done.items.iter().map(|each| each.id.as_str()).collect();
        // Newest first; the one done here is listed once, though both lists have it.
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(done.source, done::DoneSource::Source);
        assert!(done.ready && done.problem.is_none());
        assert!(done.items.iter().all(|each| each.no_restore.is_none()));
        assert_eq!(done.items[0].key, key);

        // Taking "b" back: it shows again at once and the source is told.
        engine.restore(app, None, key).await.unwrap();
        assert_eq!(rig.shown(), ["Done here", "Still open"]);
        assert!(rig.todoist.open_task("b").is_some());
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert!(matches!(&last[0].kind, ChangeKind::Uncomplete { task_id } if task_id == "b"));
        let left: Vec<String> = engine.default_done().items.iter().map(|each| each.id.clone()).collect();
        assert_eq!(left, ["a"]);
        assert_eq!(engine.restore(app, None, "b@1".into()).await.unwrap_err(), "That task is no longer among the ones completed lately.");
    });
}

/// The keys of what a done list holds, newest first.
fn done_keys(done: &DoneToday) -> Vec<String> {
    done.items.iter().map(|each| each.key.clone()).collect()
}

#[test]
fn a_task_completed_again_soon_after_its_restore_is_listed_and_handed_to_the_history() {
    let rig = connected("done-again", SourceKind::Todoist, &[("a", "Done here"), ("b", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    // The keys of each list as the done history gets it (`History::start`).
    let handed: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    {
        let handed = handed.clone();
        engine.on_done_today(move |list| handed.lock().unwrap().push(done_keys(list)));
    }
    run(async {
        engine.complete(app, None, "a".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        let first = rig.listed(SourceKind::Todoist, "a").await;
        engine.restore(app, None, first.clone()).await.unwrap();
        assert!(engine.default_done().items.is_empty());

        // Seconds later it is done again: a completion the restore did not take back.
        engine.complete(app, None, "a".into()).unwrap();
        until("the close to be settled again", || engine.bundle().data.closing.is_empty()).await;
        let second = rig.listed(SourceKind::Todoist, "a").await;
        assert_ne!(first, second);
        assert_eq!(done_keys(&engine.default_done()), [second.clone()]);
        until("the history to be handed it", || handed.lock().unwrap().last() == Some(&vec![second.clone()])).await;
    });
}

#[test]
fn a_restore_and_a_new_completion_sent_together_from_the_queue_leave_the_new_one_listed() {
    let rig = connected("queue-restore-done-again", SourceKind::Todoist, &[("a", "Done here"), ("b", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, None, "a".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        let first = rig.listed(SourceKind::Todoist, "a").await;
        // Offline: the restore waits, and the new completion behind it.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.restore(app, None, first.clone()).await.unwrap();
        engine.complete(app, None, "a".into()).unwrap();
        until("the new tick to join the queue", || engine.bundle().status.pending == 2).await;
        assert!(engine.default_done().items.is_empty());

        engine.cycle(app).await;
        assert_eq!(kinds_of(&rig.todoist.sent_changes().pop().unwrap()), [("uncomplete", "a".to_string()), ("close", "a".to_string())]);
        let second = rig.listed(SourceKind::Todoist, "a").await;
        assert_ne!(first, second);
        assert_eq!(done_keys(&engine.default_done()), [second]);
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
        // Todoist's done list, read in the background, is asked for no more after this.
        rig.heard("the done list to be read", DONE_EVENT, |done| done["ready"] == true).await;
        assert_eq!(rig.shown(), ["Ticked just now", "Todoist task"]);
        let infos = engine.source_infos();
        assert_eq!(
            infos.iter().map(|info| (info.kind, info.connected, info.active)).collect::<Vec<_>>(),
            [
                (SourceKind::Todoist, true, true),
                (SourceKind::Notion, true, false),
                (SourceKind::GoogleTasks, false, false),
                (SourceKind::Markdown, false, false),
                (SourceKind::MicrosoftTodo, false, false)
            ]
        );
        assert_eq!(infos[1].token_entry, "Tickpane (mock API): Notion integration token");
        assert_eq!(engine.token_entry(), "Tickpane (mock API): Todoist API token");

        // Ticked a moment before the switch: it goes to Todoist first, without waiting.
        engine.complete(app, None, "t2".into()).unwrap();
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
        engine.complete(app, None, "n1".into()).unwrap();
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
        engine.update(app, edit(json!({ "id": "n1", "content": "Renamed" }))).await.unwrap();
        assert_eq!(engine.bundle().status.pending_error.as_deref(), Some("Could not reach Notion: no connection."));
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

        let (note, _) = engine.disconnect_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!(note.as_deref(), Some("1 change waiting for Notion was dropped."));
        assert_eq!(engine.complete(app, None, "n1".into()).unwrap_err(), "Connect your Notion account first.");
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
        let text = todoist.engine().description(todoist.handle(), None, "1").await.unwrap();
        assert_eq!(text.as_deref(), Some("Ask about [the bill](https://example.com/bill)"));
        // Todoist is not asked: the description came with the task.
        assert!(!todoist.todoist.calls().iter().any(|call| matches!(call, Call::Description(_))));
    });

    let notion = connected("description-asked", SourceKind::Notion, &[("p1", "Notion page")]);
    run(async {
        let text = notion.engine().description(notion.handle(), None, "p1").await.unwrap();
        assert_eq!(text.as_deref(), Some("About [p1](https://example.com/p1)"));
        assert_eq!(notion.engine().description(notion.handle(), None, "nope").await.unwrap_err(), "That task is no longer in Notion.");
        notion.notion.fail(Op::Description, ApiError::Server("it answered 502".into()));
        let failed = notion.engine().description(notion.handle(), None, "p1").await.unwrap_err();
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
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), Arc::new(MemoryStore::default()), true, dir.clone(), &[SourceKind::Notion], SourceKind::Notion, None, quick()));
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
        engine.complete(app, None, "t2".into()).unwrap();
        engine.complete(app, None, "t3".into()).unwrap();
        rig.todoist.fail(Op::Send, ApiError::Network("no connection".into()));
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
        engine.complete(app, None, "n1".into()).unwrap();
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
        engine.complete(app, None, "n1".into()).unwrap();
        engine.complete(app, None, "n2".into()).unwrap();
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
    app.manage(SyncEngine::with_parts(sources, secrets, Arc::new(MemoryStore::default()), true, dir.clone(), &[SourceKind::Notion], SourceKind::Notion, None, patient()));
    let (engine, handle) = (app.state::<SyncEngine>(), app.handle());
    run(async {
        engine.complete(handle, None, "p1".into()).unwrap();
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
        engine.complete(app, None, "g1".into()).unwrap();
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
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), Arc::new(MemoryStore::default()), true, dir.clone(), &[active], active, None, patient()));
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
        engine.complete(app, None, "g1".into()).unwrap();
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

/// An engine with the real Microsoft To Do source on a scripted Microsoft,
/// its sign-in (with `scope`) in the same store in memory as the other secrets.
struct MicrosoftRig {
    app: App<MockRuntime>,
    secrets: Arc<MemoryStore>,
    script: Arc<crate::microsoft::http::script::Script>,
    auth: Arc<crate::microsoft::MicrosoftAuth>,
    dir: PathBuf,
}

impl Drop for MicrosoftRig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn microsoft_rig(name: &str, active: SourceKind, script: crate::microsoft::http::script::Script, scope: Option<&str>) -> MicrosoftRig {
    use crate::microsoft::http::script::{self, Script};
    use crate::microsoft::http::Method;
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let script: Arc<Script> = Arc::new(script.on(Method::Post, "/common/oauth2/v2.0/token", vec![script::access("access-1", "refresh-1")]));
    let secrets = crate::microsoft::testing::store(scope.map(|scope| ("refresh-1", scope)));
    secrets.put(entry(SourceKind::Todoist), TODOIST_SECRET);
    let auth = crate::microsoft::testing::auth(&secrets, &script);
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    todoist.put(fake::task("t1", "Todoist task"));
    let microsoft = Arc::new(crate::source::microsoft_todo::MicrosoftTodoSource::new(auth.clone()));
    let sources = Sources::of_five(
        todoist,
        Arc::new(FakeSource::plain(SourceKind::Notion, NOTION_SECRET)),
        Arc::new(FakeSource::plain(SourceKind::GoogleTasks, GOOGLE_SECRET)),
        Arc::new(FakeSource::plain(SourceKind::Markdown, MARKDOWN_SECRET)),
        microsoft,
    );
    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), Arc::new(MemoryStore::default()), true, dir.clone(), &[active], active, None, patient()));
    MicrosoftRig { app, secrets, script, auth, dir }
}

fn microsoft_lists() -> crate::microsoft::http::script::Script {
    use crate::microsoft::http::script::{self, Script};
    use crate::microsoft::http::Method;
    Script::new()
        .on(Method::Get, "/v1.0/me/todo/lists", vec![script::ok(json!({ "value": [{ "id": "L1", "displayName": "Tasks", "wellknownListName": "defaultList" }] }))])
        .on(Method::Get, "/v1.0/me/todo/lists/L1/tasks", vec![script::ok(json!({ "value": [{ "id": "m1", "title": "To Do task", "status": "notStarted" }] }))])
}

#[test]
fn signing_out_of_microsoft_sends_the_ticks_then_removes_the_sign_in_the_copy_and_the_queue() {
    use crate::microsoft::http::script;
    use crate::microsoft::http::Method;
    let lists = microsoft_lists().on(Method::Patch, "/v1.0/me/todo/lists/L1/tasks/m1", vec![script::ok(json!({ "id": "m1", "title": "To Do task", "status": "completed" }))]);
    let rig = microsoft_rig("microsoft-sign-out", SourceKind::MicrosoftTodo, lists, Some(crate::microsoft::TASKS_SCOPE));
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    run(async {
        engine.cycle(app).await;
        assert!(rig.dir.join(SourceKind::MicrosoftTodo.cache_file()).exists());
        let names: Vec<String> = engine.bundle().data.snapshot.tasks.iter().map(|task| task.id.clone()).collect();
        assert_eq!(names, ["L1|m1"]);
        engine.complete(app, None, "L1|m1".into()).unwrap();
        let (note, active) = engine.disconnect_source(app, SourceKind::MicrosoftTodo).await.unwrap();
        assert_eq!((note.as_deref(), active), (Some(crate::microsoft::MICROSOFT_ACCESS_NOTE), true));
    });
    // The tick went out before the sign-in was removed.
    assert!(rig.script.paths().iter().any(|path| path == "Patch /v1.0/me/todo/lists/L1/tasks/m1"), "{:?}", rig.script.paths());
    // The sign-in, the copy and the queue file are gone; the app registration and Todoist stay.
    assert_eq!(rig.secrets.secret(crate::microsoft::sign_in_entry(true)), None);
    assert!(rig.secrets.secret(crate::microsoft::client_entry(true)).is_some());
    assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));
    assert!(!rig.dir.join(SourceKind::MicrosoftTodo.cache_file()).exists());
    assert!(!rig.dir.join(SourceKind::MicrosoftTodo.queue_file()).exists());
    assert!(!rig.auth.status().signed_in);
    assert_eq!(rig.app.state::<SyncEngine>().bundle().status.auth, Auth::Missing);
    // Nothing was asked of Microsoft to end the sign-in: it has no way to.
    assert!(!rig.script.paths().iter().any(|path| path.contains("logout") || path.contains("revoke")));
}

#[test]
fn a_microsoft_sign_in_is_put_in_use_and_without_to_do_allowed_switching_to_it_is_refused() {
    use crate::microsoft::{CALENDAR_SCOPE, TASKS_SCOPE};
    // Signed in for the first time while Microsoft To Do is the source: its tasks show at once.
    let rig = microsoft_rig("microsoft-take", SourceKind::MicrosoftTodo, microsoft_lists(), None);
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    assert_eq!(engine.bundle().status.auth, Auth::Missing);
    let secret = crate::microsoft::testing::entry("refresh-1", TASKS_SCOPE);
    rig.secrets.put(crate::microsoft::sign_in_entry(true), &secret);
    assert_eq!(run(engine.take_secret(app, SourceKind::MicrosoftTodo, secret)), None);
    let bundle = engine.bundle();
    assert_eq!((bundle.status.auth, bundle.status.has_snapshot), (Auth::Ok, true));
    let names: Vec<&str> = bundle.data.snapshot.tasks.iter().map(|task| task.content.as_str()).collect();
    assert_eq!(names, ["To Do task"]);
    let infos = engine.source_infos();
    let microsoft = infos.iter().find(|info| info.kind == SourceKind::MicrosoftTodo).unwrap();
    assert_eq!((microsoft.name, microsoft.connected, microsoft.active), ("Microsoft To Do", true, true));
    assert_eq!(infos.len(), 5);
    assert_eq!(infos.last().unwrap().kind, SourceKind::MicrosoftTodo);

    // Signed in with the calendar only, while Todoist is the source: switching to To Do says what to do.
    let rig = microsoft_rig("microsoft-not-allowed", SourceKind::Todoist, microsoft_lists(), Some(CALENDAR_SCOPE));
    let (engine, app) = (rig.app.state::<SyncEngine>(), rig.app.handle());
    let not_allowed = "Microsoft To Do was not allowed when you signed in. Sign in with Microsoft again and leave Microsoft To Do ticked.";
    run(async {
        engine.cycle(app).await;
        assert_eq!(engine.set_source(app, SourceKind::MicrosoftTodo).await.unwrap_err(), not_allowed);
    });
    let microsoft = engine.source_infos().into_iter().find(|info| info.kind == SourceKind::MicrosoftTodo).unwrap();
    assert_eq!((microsoft.connected, microsoft.setup.as_deref()), (true, Some(not_allowed)));
    assert!(rig.script.sent().is_empty());
}

// ------------------------------------------------------- changes made offline

use super::queue::{PendingKind, Queued};

/// What each change of a request does, and to which task.
fn kinds_of(changes: &[Change]) -> Vec<(&'static str, String)> {
    changes.iter().map(|change| (queue::word_of(&change.kind), queue::task_of(&change.kind).to_string())).collect()
}

fn due_at(date: &str) -> DueInput {
    serde_json::from_value(json!({ "date": date })).unwrap()
}

#[test]
fn changes_made_offline_show_at_once_and_go_out_in_order_after_the_next_sync() {
    let rig = connected("queue-order", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk"), ("3", "Renew passport")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        engine.complete(app, None, "1".into()).unwrap();
        until("the tick to join the queue", || engine.bundle().status.pending == 2).await;
        let unchanged = engine.update_many(app, vec![edit(json!({ "id": "3", "due": { "date": "2026-11-12" } }))]).await.unwrap();
        assert!(unchanged.is_empty());
        engine.update(app, edit(json!({ "id": "2", "projectId": "work" }))).await.unwrap();

        // One request failed; what came after waits behind it, untried.
        assert_eq!(rig.todoist.sent_changes().len(), 1);
        let data = engine.bundle().data;
        assert_eq!(data.closing, [ClosingTask { id: "1".into(), undoable: false }]);
        assert_eq!(rig.shown(), ["Buy oat milk", "Renew passport"]);
        let shown = |id: &str| data.snapshot.tasks.iter().find(|task| task.id == id).cloned().unwrap();
        assert_eq!(shown("2").project_id.as_deref(), Some("work"));
        assert_eq!(shown("3").due.unwrap().date, "2026-11-12");
        let marks: Vec<(String, PendingKind)> = data.pending.iter().map(|mark| (mark.id.clone(), mark.kind)).collect();
        assert_eq!(
            marks,
            [("2".into(), PendingKind::Edit), ("1".into(), PendingKind::Close), ("3".into(), PendingKind::Edit), ("2".into(), PendingKind::Move)]
        );
        let labels: Vec<String> = engine.pending_items().into_iter().map(|item| item.label).collect();
        assert_eq!(labels, ["Rename “Buy milk”", "Complete “Call dentist”", "Reschedule “Renew passport”", "Move “Buy oat milk”"]);
        // The snapshot is still what Todoist said.
        assert_eq!(engine.lock().snapshot.tasks["2"].content, "Buy milk");

        // Todoist answers again: one request, in the order they were made.
        engine.cycle(app).await;
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert_eq!(
            kinds_of(&last),
            [("update", "2".to_string()), ("close", "1".to_string()), ("update", "3".to_string()), ("move", "2".to_string())]
        );
        let status = engine.bundle().status;
        assert_eq!((status.pending, status.pending_error), (0, None));
        assert!(engine.bundle().data.pending.is_empty() && engine.bundle().data.closing.is_empty());
        assert!(rig.todoist.open_task("1").is_none());
        let two = rig.todoist.open_task("2").unwrap();
        assert_eq!((two.content.as_str(), two.project_id.as_deref()), ("Buy oat milk", Some("work")));
        assert_eq!(rig.todoist.open_task("3").unwrap().due.unwrap().date, "2026-11-12");
        assert_eq!(rig.shown(), ["Buy oat milk", "Renew passport"]);
        assert!(!rig.queue(SourceKind::Todoist).exists());
        assert!(rig.events(NOTICE_EVENT).is_empty());
    });
}

#[test]
fn a_task_renamed_offline_and_then_back_is_sent_both_renames() {
    let rig = connected("queue-rename-back", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap();
        // Worked out against the task as it shows: the name it had is a change again.
        engine.update(app, edit(json!({ "id": "1", "content": "Call dentist" }))).await.unwrap();
        assert_eq!(rig.shown(), ["Call dentist"]);
        assert_eq!(engine.bundle().status.pending, 2);

        engine.cycle(app).await;
        let last = rig.todoist.sent_changes().pop().unwrap();
        let names: Vec<Option<&str>> = last
            .iter()
            .map(|change| match &change.kind {
                ChangeKind::Update { content, .. } => content.as_deref(),
                _ => None,
            })
            .collect();
        assert_eq!(names, [Some("Call the dentist"), Some("Call dentist")]);
        assert_eq!(rig.todoist.open_task("1").unwrap().content, "Call dentist");
        assert_eq!(engine.bundle().status.pending, 0);
    });
}

#[test]
fn an_add_that_cannot_be_sent_shows_a_temporary_task_and_goes_out_later_under_the_same_key() {
    let rig = connected("queue-add", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // Todoist makes the task, but its answer is lost on the way back.
        rig.todoist.lose(Op::Add);
        let temporary = engine.add(app, "Call mum".into(), None, None).await.unwrap().unwrap();
        assert!(temporary.id.starts_with("pending:"), "{}", temporary.id);
        assert_eq!(temporary.content, "Call mum");
        assert_eq!(rig.shown(), ["Call dentist", "Call mum"]);
        let item = engine.pending_items().remove(0);
        assert_eq!((item.kind, item.label.as_str(), item.uncertain, item.attempts), (PendingKind::Add, "Add “Call mum”", true, 1));
        assert_eq!(item.task_id.as_deref(), Some(temporary.id.as_str()));
        assert_eq!(engine.bundle().data.pending[0].id, temporary.id);

        // It cannot be ticked or changed before it is added.
        let waiting = "That task is still waiting to be added to Todoist.";
        assert_eq!(engine.complete(app, None, temporary.id.clone()).unwrap_err(), waiting);
        assert_eq!(engine.update(app, edit(json!({ "id": temporary.id, "content": "x" }))).await.unwrap_err(), waiting);
        let unchanged = engine.update_many(app, vec![edit(json!({ "id": temporary.id, "due": { "date": "2026-11-12" } }))]).await.unwrap();
        assert_eq!(unchanged, [Unchanged { id: temporary.id.clone(), name: "Call mum".into(), reason: waiting.into() }]);

        // The next attempt fails too: it stays, tried twice now.
        rig.todoist.fail(Op::Add, ApiError::Server("it answered 502".into()));
        engine.cycle(app).await;
        assert_eq!(engine.pending_items()[0].attempts, 2);
        // And the one after goes through: Todoist knows the key and hands back the task it made the first time.
        engine.cycle(app).await;
        let keys = rig.todoist.add_keys();
        assert_eq!(keys.len(), 3);
        assert!(keys.iter().all(|key| *key == keys[0]), "{keys:?}");
        assert_eq!(format!("pending:{}", keys[0]), temporary.id);
        assert_eq!(rig.todoist.open_names(), ["Call dentist", "Call mum"]);
        assert_eq!(rig.shown(), ["Call dentist", "Call mum"]);
        assert_eq!(engine.bundle().status.pending, 0);
        assert!(!engine.bundle().data.snapshot.tasks.iter().any(|task| task.id.starts_with("pending:")));
    });
}

#[test]
fn an_add_whose_answer_was_lost_is_found_at_a_source_without_keys_and_not_made_twice() {
    let rig = connected("queue-adopt", SourceKind::Notion, &[("n1", "Notion page")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.notion.lose(Op::Add);
        let asked_at = now_ms();
        let temporary = engine.add(app, "Call mum".into(), Some(due_at("2026-11-12")), Some("work".into())).await.unwrap().unwrap();
        assert_eq!((temporary.project_id.as_deref(), temporary.due.as_ref().map(|due| due.date.as_str())), (Some("work"), Some("2026-11-12")));
        engine.cycle(app).await;

        // Notion was asked whether the first attempt made it, from a little before that attempt, and it had.
        let looked: Vec<(NewTask, u64)> = rig
            .notion
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::FindAdded(task, since) => Some((task, since)),
                _ => None,
            })
            .collect();
        assert_eq!(looked.len(), 1);
        assert_eq!(looked[0].0.text, "Call mum");
        assert!(looked[0].1 <= asked_at.saturating_sub(100_000), "{} {asked_at}", looked[0].1);
        assert_eq!(rig.notion.add_keys().len(), 1);
        assert_eq!(rig.notion.open_names(), ["Call mum", "Notion page"]);
        assert_eq!(rig.shown(), ["Call mum", "Notion page"]);
        assert_eq!(engine.bundle().status.pending, 0);
    });
}

#[test]
fn a_waiting_change_can_be_discarded_and_nothing_of_it_is_sent() {
    let rig = connected("queue-discard", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        rig.todoist.fail(Op::Add, ApiError::Network("no connection".into()));
        engine.add(app, "Call mum".into(), None, None).await.unwrap().unwrap();
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap();
        let items = engine.pending_items();
        assert_eq!(items.len(), 2);
        // The request may have arrived: the page asks before it is discarded.
        assert!(items[0].uncertain && !items[1].uncertain);

        rig.forget_events();
        engine.discard_pending(app, None, &items[0].id).unwrap();
        assert_eq!(rig.shown(), ["Call the dentist"]);
        assert!(!rig.events(DATA_EVENT).is_empty());
        assert_eq!(rig.events(STATUS_EVENT).last().unwrap()["pending"], 1);
        assert_eq!(engine.discard_pending(app, None, &items[0].id).unwrap_err(), "That change is no longer waiting to be sent.");
        engine.discard_pending(app, None, &items[1].id).unwrap();
        assert_eq!(rig.shown(), ["Call dentist"]);
        assert!(!rig.queue(SourceKind::Todoist).exists());

        engine.cycle(app).await;
        assert!(rig.todoist.sent_changes().is_empty());
        assert_eq!(rig.todoist.add_keys().len(), 1);
        assert_eq!(rig.todoist.open_names(), ["Call dentist"]);
    });
}

#[test]
fn a_waiting_change_that_is_refused_or_was_overtaken_elsewhere_is_dropped_with_a_notice() {
    let rig = connected("queue-refused", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk"), ("3", "Renew passport")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap();
        engine.update(app, edit(json!({ "id": "2", "due": { "date": "2026-11-13" } }))).await.unwrap();
        engine.update(app, edit(json!({ "id": "3", "content": "Renew the passport", "priority": 4 }))).await.unwrap();
        // Meanwhile Todoist turns down changes to the first, and the second is rescheduled on the phone.
        rig.todoist.refuse("1", "Item not found");
        let mut moved = fake::task("2", "Buy milk");
        moved.due = Some(due_at("2026-11-20").preview());
        rig.todoist.put(moved);

        engine.cycle(app).await;
        let notices = rig.events(NOTICE_EVENT);
        assert!(
            notices.contains(&json!({ "tasks": ["Buy milk"], "reason": "It was changed elsewhere while Tickpane could not reach Todoist; the new date was not applied." })),
            "{notices:?}"
        );
        assert!(notices.contains(&json!({ "tasks": ["Call dentist"], "reason": "Item not found." })), "{notices:?}");
        // The second was not sent over the phone's date; the others went in one request.
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert_eq!(kinds_of(&last), [("update", "1".to_string()), ("update", "3".to_string())]);
        assert_eq!(rig.todoist.open_task("2").unwrap().due.unwrap().date, "2026-11-20");
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist", "Renew the passport"]);
        assert_eq!(engine.bundle().status.pending, 0);

        // Refused as a whole: it leaves the queue too, with the reason.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "3", "content": "Renew it" }))).await.unwrap();
        rig.todoist.fail(Op::Apply, ApiError::Rejected { status: 400, message: "Invalid request".into() });
        rig.forget_events();
        engine.cycle(app).await;
        assert_eq!(rig.events(NOTICE_EVENT), [json!({ "tasks": ["Renew the passport"], "reason": "Invalid request." })]);
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.shown(), ["Buy milk", "Call dentist", "Renew the passport"]);
    });
}

#[test]
fn a_failure_that_may_pass_keeps_the_item_counts_the_attempt_and_holds_the_queue_until_a_sync() {
    let rig = connected("queue-again", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap();
        // Todoist answers the sync, but not the change.
        rig.todoist.fail(Op::Apply, ApiError::Server("it answered 503".into()));
        engine.cycle(app).await;
        let item = engine.pending_items().remove(0);
        assert_eq!((item.attempts, item.last_error.as_deref()), (2, Some("Todoist had a problem: it answered 503.")));
        assert_eq!(engine.bundle().status.pending_error.as_deref(), Some("Todoist had a problem: it answered 503."));
        assert_eq!(rig.shown(), ["Buy milk", "Call the dentist"]);
        let file = store_queue(&rig);
        assert_eq!((file[0].attempts, file[0].last_error.as_deref()), (2, Some("Todoist had a problem: it answered 503.")));

        // Until a sync goes through, a new change waits behind it and nothing is tried.
        let tried = rig.todoist.sent_changes().len();
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        pause(100).await;
        assert_eq!(rig.todoist.sent_changes().len(), tried);
        assert_eq!(engine.bundle().status.pending, 2);
        rig.todoist.fail(Op::Sync, ApiError::Network("no connection".into()));
        engine.cycle(app).await;
        assert_eq!(rig.todoist.sent_changes().len(), tried);
        assert_eq!(engine.bundle().status.phase, Phase::Offline);

        // The token is turned down as they are sent: they stay, and the reconnect screen shows.
        rig.todoist.fail(Op::Apply, ApiError::Unauthorized);
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.auth, Auth::Invalid);
        assert_eq!(engine.bundle().status.pending, 2);
        // Connected again: they go out, checked against what the account holds.
        engine.connect_source(app, SourceKind::Todoist, TODOIST_SECRET.into()).await.unwrap();
        assert_eq!(engine.bundle().status.pending, 2);
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.todoist.open_names(), ["Buy oat milk", "Call the dentist"]);
    });
}

/// The queue file as the next start would read it.
fn store_queue(rig: &Rig) -> Vec<Queued> {
    queue::load(&rig.queue(SourceKind::Todoist)).0
}

#[test]
fn a_switch_waits_until_the_queue_is_sent_and_the_other_source_s_waiting_changes_show_when_it_is_put_in_use() {
    let rig = rig("queue-switch", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion]);
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.notion.put(fake::task("n1", "Notion page"));
    // Notion's own waiting change, from an earlier run, in its own file.
    let rename = Change::update("n1", Some("Renamed in the widget"), None, None, None).unwrap();
    queue::save(&rig.queue(SourceKind::Notion), &[Queued::change(rename, Some(fake::task("n1", "Notion page")), None, 1)]).unwrap();
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "t1", "content": "Renamed" }))).await.unwrap();

        // Still out of reach when the switch is asked for: refused, and nothing changes.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        let refused = engine.set_source(app, SourceKind::Notion).await.unwrap_err();
        assert_eq!(refused, "1 change could not be sent to Todoist yet. Try again when Todoist can be reached, or discard them in the pending list.");
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        assert_eq!(rig.shown(), ["Renamed"]);
        assert_eq!(engine.bundle().status.pending, 1);
        assert!(requests(&rig.notion).is_empty());

        // Reachable again: the queue goes first, then the switch.
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!(rig.todoist.open_task("t1").unwrap().content, "Renamed");
        assert!(!rig.queue(SourceKind::Todoist).exists());
        // Notion's waiting change is in use now, and goes out after its first sync.
        assert_eq!(engine.bundle().status.pending, 1);
        assert_eq!(engine.pending_items()[0].label, "Rename “Notion page”");
        engine.cycle(app).await;
        assert_eq!(rig.notion.open_task("n1").unwrap().content, "Renamed in the widget");
        assert_eq!(rig.shown(), ["Renamed in the widget"]);
        assert_eq!(engine.bundle().status.pending, 0);
        assert!(!rig.queue(SourceKind::Notion).exists());
    });
}

#[test]
fn disconnecting_drops_the_waiting_changes_and_their_file_and_says_how_many() {
    let rig = connected("queue-disconnect", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(async {
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist" }))).await.unwrap();
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        assert!(rig.queue(SourceKind::Todoist).exists());
        let (note, active) = engine.disconnect_source(app, SourceKind::Todoist).await.unwrap();
        assert!(active);
        assert_eq!(note.as_deref(), Some("2 changes waiting for Todoist were dropped."));
        assert!(!rig.queue(SourceKind::Todoist).exists());
        assert_eq!(engine.bundle().status.pending, 0);
        assert!(engine.pending_items().is_empty());
        assert_eq!(rig.todoist.open_names(), ["Buy milk", "Call dentist"]);

        // A source not in use: its file goes with it too.
        queue::save(&rig.queue(SourceKind::Notion), &[Queued::change(Change::close("n1"), None, None, 1)]).unwrap();
        // And one kept aside as unreadable, which may name its tasks.
        let aside = queue::aside_path(&rig.queue(SourceKind::Notion));
        fs::write(&aside, "{ half a file").unwrap();
        rig.secrets.put(entry(SourceKind::Notion), NOTION_SECRET);
        let (note, active) = engine.disconnect_source(app, SourceKind::Notion).await.unwrap();
        assert_eq!((note.as_deref(), active), (Some("1 change waiting for Notion was dropped."), false));
        assert!(!rig.queue(SourceKind::Notion).exists());
        assert!(!aside.exists());
    });
}

#[test]
fn at_exit_the_ticked_tasks_join_the_queue_file_before_anything_is_sent_and_the_next_start_sends_what_did_not_go() {
    let rig = connected_with("queue-exit", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk"), ("3", "Renew passport")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    // A change already waiting, and two tasks ticked a moment ago, still in their Undo window.
    rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
    run(engine.update(app, edit(json!({ "id": "3", "content": "Renew the passport" })))).unwrap();
    engine.complete(app, None, "1".into()).unwrap();
    engine.complete(app, None, "2".into()).unwrap();
    // What the file holds as the request goes out.
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (path, record) = (rig.queue(SourceKind::Todoist), seen.clone());
    rig.todoist.on_send(move || {
        let items = queue::load(&path).0;
        *record.lock().unwrap() = items.iter().map(|item| format!("{} {}", item.word(), item.task_id())).collect();
    });

    // Todoist cannot be reached as the app ends.
    rig.todoist.fail(Op::Send, ApiError::Network("no connection".into()));
    engine.finish_closes();
    engine.flush();
    assert_eq!(*seen.lock().unwrap(), ["update 3", "close 1", "close 2"]);
    // Only the closes were sent, and they wait in the file with the rest.
    let sends: Vec<Vec<Change>> = rig.todoist.calls().into_iter().filter_map(|call| match call { Call::Send { changes } => Some(changes), _ => None }).collect();
    assert_eq!(sends.len(), 1);
    assert_eq!(closes(&sends[0]), ["1", "2"]);
    assert_eq!(store_queue(&rig).len(), 3);

    // The next start shows them at once, from the cache and the file, and its first sync sends them.
    let next = rig.restart(SourceKind::Todoist, quick());
    let (engine, app) = (next.state::<SyncEngine>(), next.handle());
    let data = engine.bundle().data;
    assert_eq!(data.closing, [ClosingTask { id: "1".into(), undoable: false }, ClosingTask { id: "2".into(), undoable: false }]);
    assert!(data.snapshot.tasks.iter().any(|task| task.content == "Renew the passport"));
    assert_eq!(engine.bundle().status.pending, 3);
    // Before the first sync has read the tasks as they are now, a new change waits behind them.
    let sent = rig.todoist.sent_changes().len();
    run(async {
        engine.update(app, edit(json!({ "id": "3", "priority": 4 }))).await.unwrap();
        pause(100).await;
    });
    assert_eq!(rig.todoist.sent_changes().len(), sent);
    assert_eq!(engine.bundle().status.pending, 4);
    run(engine.cycle(app));
    assert_eq!(engine.bundle().status.pending, 0);
    assert_eq!(kinds_of(&rig.todoist.sent_changes().pop().unwrap()).len(), 4);
    assert_eq!(rig.todoist.open_names(), ["Renew the passport"]);
    assert_eq!(rig.todoist.open_task("3").unwrap().priority, 4);
    assert!(!rig.queue(SourceKind::Todoist).exists());

    // When Todoist answers at exit, what went through leaves the file.
    engine.complete(app, None, "3".into()).unwrap();
    engine.finish_closes();
    assert!(rig.todoist.open_task("3").is_none());
    assert!(!rig.queue(SourceKind::Todoist).exists());
    let remembered: Vec<String> = engine.lock().snapshot.closed_here.iter().map(|each| each.task.content.clone()).collect();
    assert_eq!(remembered.iter().filter(|name| *name == "Renew the passport").count(), 1, "{remembered:?}");
}

#[test]
fn while_nothing_waits_every_write_goes_out_at_once_as_it_always_has() {
    use crate::todoist::Command;
    let rig = connected("queue-empty", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let before = requests(&rig.todoist).len();
        engine.update(app, edit(json!({ "id": "1", "content": "Call the dentist", "priority": 4 }))).await.unwrap();
        engine.complete(app, None, "2".into()).unwrap();
        until("the tick to be settled", || engine.bundle().data.closing.is_empty()).await;
        engine.add(app, "Call mum tomorrow".into(), None, None).await.unwrap();

        // One request each, in the very shapes Todoist has always been sent.
        let calls = requests(&rig.todoist)[before..].to_vec();
        assert_eq!(calls.len(), 3, "{calls:?}");
        let Call::Apply { changes, .. } = &calls[0] else { panic!("{calls:?}") };
        assert_eq!(
            serde_json::to_string(&Command::from(&changes[0])).unwrap(),
            format!(r#"{{"type":"item_update","uuid":"{}","args":{{"content":"Call the dentist","id":"1","priority":4}}}}"#, changes[0].id)
        );
        let Call::Apply { changes, .. } = &calls[1] else { panic!("{calls:?}") };
        assert_eq!(serde_json::to_string(&Command::from(&changes[0])).unwrap(), format!(r#"{{"type":"item_close","uuid":"{}","args":{{"id":"2"}}}}"#, changes[0].id));
        assert!(matches!(&calls[2], Call::Add(task, _) if task.text == "Call mum tomorrow"), "{calls:?}");
        // Nothing waited and nothing was written down.
        assert_eq!(engine.bundle().status.pending, 0);
        assert!(engine.bundle().data.pending.is_empty());
        assert!(!rig.queue(SourceKind::Todoist).exists());
        assert!(rig.events(STATUS_EVENT).iter().all(|status| status["pending"] == 0));
    });
}

#[test]
fn a_restore_that_cannot_be_sent_waits_in_the_queue_and_shows_the_task_meanwhile() {
    let rig = connected("queue-restore", SourceKind::Todoist, &[("a", "Done here"), ("b", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, None, "a".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        let key = rig.listed(SourceKind::Todoist, "a").await;

        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.restore(app, None, key).await.unwrap();
        assert_eq!(rig.shown(), ["Done here", "Still open"]);
        assert!(engine.default_done().items.is_empty());
        assert_eq!(engine.pending_items()[0].label, "Restore “Done here”");
        assert_eq!(engine.bundle().data.pending[0].kind, PendingKind::Restore);
        assert!(!engine.lock().snapshot.tasks.contains_key("a"));

        engine.cycle(app).await;
        assert!(rig.todoist.open_task("a").is_some());
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.shown(), ["Done here", "Still open"]);
    });
}

/// An edit made from the page on its own task, as a click would start one.
fn spawn_update(app: &AppHandle<MockRuntime>, value: Value) -> tauri::async_runtime::JoinHandle<Result<(), String>> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { app.state::<SyncEngine>().update(&app, edit(value)).await })
}

#[test]
fn two_changes_on_their_way_when_the_connection_drops_wait_in_the_order_they_were_made_and_neither_is_lost() {
    let rig = connected("queue-in-flight", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // The rename is held on its way, and the connection drops under it.
        let go_on = rig.todoist.hold(Op::Apply);
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        let first = spawn_update(app, json!({ "id": "1", "content": "Call the dentist" }));
        until("the rename to be on its way", || rig.todoist.holding() == 1).await;
        // Meanwhile the priority is changed too, on the task as it shows, renamed.
        let second = spawn_update(app, json!({ "id": "1", "priority": 4 }));
        until("the priority to show", || engine.lock().snapshot.tasks["1"].priority == 4).await;
        go_on.notify_one();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();

        // Both wait, in the order they were made: the second was not sent past the first.
        assert_eq!(rig.todoist.sent_changes().len(), 1);
        let items = engine.pending_items();
        let listed: Vec<(&str, u32)> = items.iter().map(|item| (item.label.as_str(), item.attempts)).collect();
        assert_eq!(listed, [("Rename “Call dentist”", 1), ("Change “Call the dentist”", 0)]);
        let seqs: Vec<u64> = store_queue(&rig).iter().map(|item| item.seq).collect();
        assert!(seqs[0] < seqs[1], "{seqs:?}");
        // The snapshot is what Todoist holds; what shows has both.
        let known = engine.lock().snapshot.tasks["1"].clone();
        assert_eq!((known.content.as_str(), known.priority), ("Call dentist", 1));
        let shown = engine.bundle().data.snapshot.tasks.into_iter().find(|task| task.id == "1").unwrap();
        assert_eq!((shown.content.as_str(), shown.priority), ("Call the dentist", 4));

        // Todoist answers again: both go out, in that order, and neither is lost.
        rig.todoist.forget_failures();
        engine.cycle(app).await;
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert_eq!(kinds_of(&last), [("update", "1".to_string()), ("update", "1".to_string())]);
        let task = rig.todoist.open_task("1").unwrap();
        assert_eq!((task.content.as_str(), task.priority), ("Call the dentist", 4));
        assert_eq!(engine.bundle().status.pending, 0);
        assert!(rig.events(NOTICE_EVENT).is_empty(), "{:?}", rig.events(NOTICE_EVENT));
    });
}

#[test]
fn a_tick_keeps_its_place_in_the_order_from_when_the_task_was_ticked() {
    let rig = connected("queue-tick-order", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, None, "1".into()).unwrap();
        // Within the Undo window, a rename that cannot be sent.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        until("the tick to join the queue", || engine.bundle().status.pending == 2).await;
        let kinds: Vec<PendingKind> = engine.pending_items().iter().map(|item| item.kind).collect();
        assert_eq!(kinds, [PendingKind::Close, PendingKind::Edit]);
        engine.cycle(app).await;
        let last = rig.todoist.sent_changes().pop().unwrap();
        assert_eq!(kinds_of(&last), [("close", "1".to_string()), ("update", "2".to_string())]);
        assert_eq!(rig.todoist.open_names(), ["Buy oat milk"]);
    });
}

#[test]
fn an_add_whose_attempt_failed_does_not_take_a_task_of_its_name_completed_since_for_its_own() {
    let rig = connected("queue-add-same-name", SourceKind::GoogleTasks, &[("g1", "Buy milk"), ("g2", "Water the plants")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // Offline, another "Buy milk": its attempt does not get through, though it might have.
        rig.google.fail(Op::Add, ApiError::Network("no connection".into()));
        let temporary = engine.add(app, "Buy milk".into(), None, None).await.unwrap().unwrap();
        assert!(engine.pending_items()[0].uncertain);
        // The one from before is completed on the phone meanwhile.
        rig.google.complete_elsewhere("g1", now_ms());
        engine.cycle(app).await;

        // Google Tasks was asked, and the one from before was not taken for the new one: that is added.
        assert!(rig.google.calls().iter().any(|call| matches!(call, Call::FindAdded(..))));
        assert_eq!(rig.google.open_names(), ["Buy milk", "Water the plants"]);
        assert!(rig.google.open_task("g1").is_none());
        let key = temporary.id.trim_start_matches("pending:");
        assert_eq!(rig.google.add_keys(), [key, key]);
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.shown(), ["Buy milk", "Water the plants"]);
    });
}

#[test]
fn two_adds_of_one_name_whose_answers_were_lost_stay_two() {
    let rig = connected("queue-two-adds", SourceKind::Notion, &[("n1", "Notion page")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // The first is made, but its answer is lost; the second waits behind it.
        rig.notion.lose(Op::Add);
        engine.add(app, "Buy milk".into(), None, None).await.unwrap().unwrap();
        engine.add(app, "Buy milk".into(), None, None).await.unwrap().unwrap();
        assert_eq!(engine.bundle().status.pending, 2);

        // Back: the first is found made; the second's first attempt does not get through.
        rig.notion.fail(Op::Add, ApiError::Network("no connection".into()));
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.pending, 1);
        assert!(engine.pending_items()[0].uncertain);
        assert_eq!(rig.notion.open_names(), ["Buy milk", "Notion page"]);
        // The next time, the task the first made is not taken for the second: it is added.
        engine.cycle(app).await;
        assert_eq!(rig.notion.open_names(), ["Buy milk", "Buy milk", "Notion page"]);
        assert_eq!(rig.shown(), ["Buy milk", "Buy milk", "Notion page"]);
        assert_eq!(engine.bundle().status.pending, 0);
    });
}

#[test]
fn a_waiting_restore_that_is_discarded_puts_the_completion_back_in_done_today_to_be_restored_again() {
    let rig = connected("queue-restore-discard", SourceKind::Todoist, &[("a", "Done here"), ("b", "Still open")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, None, "a".into()).unwrap();
        until("the close to be settled", || engine.bundle().data.closing.is_empty()).await;
        let key = rig.listed(SourceKind::Todoist, "a").await;

        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.restore(app, None, key.clone()).await.unwrap();
        assert!(engine.default_done().items.is_empty());
        let item = engine.pending_items().remove(0);
        assert_eq!(item.kind, PendingKind::Restore);
        // While it waits, the completion cannot be restored a second time.
        assert_eq!(engine.restore(app, None, key.clone()).await.unwrap_err(), "That task is no longer among the ones completed lately.");

        rig.forget_events();
        engine.discard_pending(app, None, &item.id).unwrap();
        // Listed again, restorable, and the page is told.
        let listed = engine.default_done().items;
        assert_eq!(listed.iter().map(|each| each.key.as_str()).collect::<Vec<_>>(), [key.as_str()]);
        assert!(listed[0].no_restore.is_none());
        assert_eq!(rig.events(DONE_EVENT).last().unwrap()["items"][0]["key"], key.as_str());
        assert_eq!(rig.shown(), ["Still open"]);

        // And restored again, now that Todoist answers.
        engine.restore(app, None, key).await.unwrap();
        assert!(rig.todoist.open_task("a").is_some());
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.shown(), ["Done here", "Still open"]);
        assert!(engine.default_done().items.is_empty());
    });
}

#[test]
fn a_queue_file_another_program_holds_at_start_is_not_written_over_until_it_can_be_kept_aside() {
    use std::os::windows::fs::OpenOptionsExt;
    let rig = connected("queue-held", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk")]);
    // What waited when the app last ended, in a file another program holds as the app starts.
    let path = rig.queue(SourceKind::Todoist);
    let rename = Change::update("1", Some("Renamed before"), None, None, None).unwrap();
    queue::save(&path, &[Queued::change(rename, Some(fake::task("1", "Call dentist")), None, 1).ordered(1)]).unwrap();
    let before = fs::read(&path).unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    let next = rig.restart(SourceKind::Todoist, quick());
    let (engine, app) = (next.state::<SyncEngine>(), next.handle());
    run(async {
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.pending, 0);
        // A change that cannot be sent waits, but the file there is not written over.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "2", "content": "Buy oat milk" }))).await.unwrap();
        assert_eq!(engine.bundle().status.pending, 1);
    });
    drop(held);
    assert_eq!(fs::read(&path).unwrap(), before);
    // Let go: the next write keeps it aside, whole, and then writes the queue.
    run(engine.update(app, edit(json!({ "id": "2", "priority": 4 })))).unwrap();
    assert_eq!(fs::read(queue::aside_path(&path)).unwrap(), before);
    assert_eq!(queue::load(&path).0.len(), 2);
}

#[test]
fn a_reminder_goes_by_the_task_as_it_shows_and_counts_a_waiting_completion_as_ticked() {
    let rig = connected("queue-reminder", SourceKind::Todoist, &[]);
    for (id, name, at) in [("1", "Call dentist", "2026-11-12T09:00:00"), ("2", "Buy milk", "2026-11-12T10:00:00")] {
        let mut dated = fake::task(id, name);
        dated.due = Some(due_at(at).preview());
        rig.todoist.put(dated);
    }
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "2", "due": { "date": "2026-11-12T11:00:00" } }))).await.unwrap();
        // Moved while offline: the new time is the one that holds.
        assert_eq!(engine.occurrence(None, "2", "2026-11-12T11:00:00"), Occurrence::Open);
        assert_eq!(engine.occurrence(None, "2", "2026-11-12T10:00:00"), Occurrence::Gone);
        // Ticked while offline, behind it in the queue: counted as ticked.
        engine.complete(app, None, "1".into()).unwrap();
        until("the tick to join the queue", || engine.bundle().status.pending == 2).await;
        assert_eq!(engine.occurrence(None, "1", "2026-11-12T09:00:00"), Occurrence::Closing);
    });
}

// ---------------------------------------------------------------------------
// The engine with this build's Markdown source, on a vault in the checkout's
// `.tickpane-test\unit` (never anywhere else).

struct NotesRig {
    app: App<MockRuntime>,
    dir: crate::markdown::testdir::TestDir,
    secrets: Arc<MemoryStore>,
    local: Arc<MemoryStore>,
}

impl NotesRig {
    fn engine(&self) -> State<'_, SyncEngine> {
        self.app.state::<SyncEngine>()
    }

    fn handle(&self) -> &AppHandle<MockRuntime> {
        self.app.handle()
    }

    fn folder(&self) -> String {
        self.dir.path().join("vault").display().to_string()
    }

    fn note(&self, relative: &str) -> PathBuf {
        self.dir.path().join("vault").join(relative)
    }

    /// The note's text; empty for the instant `ReplaceFileW` swaps it in (it may be missing or held then).
    fn text(&self, relative: &str) -> String {
        fs::read_to_string(self.note(relative)).unwrap_or_default()
    }

    fn cache(&self) -> PathBuf {
        self.dir.path().join("cache")
    }

    fn shown(&self) -> Vec<String> {
        let data = self.engine().bundle().data;
        let ticked: HashSet<String> = data.closing.iter().map(|closing| closing.id.clone()).collect();
        let mut names: Vec<String> = data.snapshot.tasks.iter().filter(|task| !ticked.contains(&task.id)).map(|task| task.content.clone()).collect();
        names.sort();
        names
    }

    fn id_of(&self, content: &str) -> String {
        self.engine().bundle().data.snapshot.tasks.iter().find(|task| task.content == content).map(|task| task.id.clone()).unwrap_or_else(|| panic!("{content} not shown"))
    }
}

fn notes_rig(name: &str, notes: &[(&str, &str)]) -> NotesRig {
    use crate::source::markdown::{Folders, MarkdownOptions, MarkdownSource};
    let dir = crate::markdown::testdir::TestDir::new(name);
    for (relative, text) in notes {
        dir.write(&format!("vault/{relative}"), text);
    }
    fs::create_dir_all(dir.path().join("vault")).unwrap();
    let cache = dir.path().join("cache");
    fs::create_dir_all(&cache).unwrap();
    let secrets = Arc::new(MemoryStore::default());
    secrets.put(entry(SourceKind::Todoist), TODOIST_SECRET);
    let local = Arc::new(MemoryStore::default());
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    todoist.put(fake::task("t1", "Todoist task"));
    // A test run: only folders inside the test's own folder.
    let markdown = Arc::new(MarkdownSource::new(cache.clone(), MarkdownOptions::default(), Folders::inside(Some(dir.path().to_path_buf()))));
    let notion = Arc::new(FakeSource::plain(SourceKind::Notion, NOTION_SECRET));
    let google = Arc::new(FakeSource::plain(SourceKind::GoogleTasks, GOOGLE_SECRET));
    let sources = Sources::with_markdown(todoist, notion, google, markdown);
    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets.clone(), local.clone(), true, cache, &[SourceKind::Markdown], SourceKind::Markdown, None, quick()));
    app.manage(Sent::default());
    NotesRig { app, dir, secrets, local }
}

#[test]
fn the_engine_reads_ticks_switches_and_disconnects_a_notes_folder() {
    let rig = notes_rig("engine-notes", &[("Tasks.md", "# Today\n- [ ] Call the plumber\n- [ ] Buy bread\n")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // Not connected yet: the connect screen, and the words for the folder.
        assert_eq!(engine.bundle().status.auth, Auth::Missing);
        assert_eq!(engine.connect_source(app, SourceKind::Markdown, "  ".into()).await.unwrap_err(), "Choose your notes folder first.");
        let outside = std::env::temp_dir().display().to_string();
        assert_eq!(
            engine.connect_source(app, SourceKind::Markdown, outside).await.unwrap_err(),
            "This test run opens only folders inside its test folder for Markdown notes."
        );
        let missing = rig.dir.path().join("no such folder").display().to_string();
        assert_eq!(engine.connect_source(app, SourceKind::Markdown, missing).await.unwrap_err(), SourceKind::Markdown.rejected_on_connect());

        // Connected: the tasks show at once, and the folder is kept beside the settings, not in Credential Manager.
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        assert_eq!(rig.shown(), ["Buy bread", "Call the plumber"]);
        assert_eq!(rig.local.secret(entry(SourceKind::Markdown)), Some(rig.folder()));
        assert!(rig.secrets.log().iter().all(|each| !each.contains("Markdown")), "{:?}", rig.secrets.log());
        assert_eq!(engine.local_secret(SourceKind::Markdown), Some(rig.folder()));
        assert_eq!(engine.local_secret(SourceKind::Todoist), None, "a real secret is never handed out");
        let info = &engine.source_infos()[3];
        assert_eq!((info.kind, info.connected, info.active), (SourceKind::Markdown, true, true));
        assert!(!info.capabilities.move_tasks && info.capabilities.repeating);
        assert!(engine.source_infos()[..3].iter().all(|info| info.capabilities.move_tasks));

        // Ticked: written to the note once the Undo window has passed.
        let plumber = rig.id_of("Call the plumber");
        let ticking = std::time::Instant::now();
        engine.complete(app, None, plumber.clone()).unwrap();
        let meanwhile = rig.text("Tasks.md");
        // (On a busy PC the window may be over by the time the note is read.)
        if ticking.elapsed() < quick().undo_window {
            assert_eq!(meanwhile, "# Today\n- [ ] Call the plumber\n- [ ] Buy bread\n");
        }
        until("the tick to reach the note", || rig.text("Tasks.md").contains("- [x] Call the plumber ✅ ")).await;
        until("the close to settle", || engine.bundle().data.closing.is_empty()).await;
        assert_eq!(rig.shown(), ["Buy bread"]);
        assert_eq!(rig.text("Tasks.md"), format!("# Today\n- [x] Call the plumber ✅ {}\n- [ ] Buy bread\n", crate::markdown::clock::today()));

        // An edit made in Obsidian shows at the next read.
        fs::write(rig.note("Tasks.md"), rig.text("Tasks.md") + "- [ ] Fix the tap 🔼\n").unwrap();
        engine.cycle(app).await;
        assert_eq!(rig.shown(), ["Buy bread", "Fix the tap"]);
        assert_eq!(engine.bundle().data.snapshot.tasks.iter().find(|task| task.content == "Fix the tap").map(|task| task.priority), Some(2));

        // Away to Todoist and back: each shows its own tasks at once.
        assert!(engine.set_source(app, SourceKind::Todoist).await.unwrap());
        assert_eq!(engine.bundle().status.auth, Auth::Ok);
        assert!(engine.set_source(app, SourceKind::Markdown).await.unwrap());
        assert_eq!(rig.shown(), ["Buy bread", "Fix the tap"]);
        engine.cycle(app).await;
        assert_eq!(rig.shown(), ["Buy bread", "Fix the tap"]);
        assert_eq!(engine.labels(None), Vec::<String>::new());

        // Disconnected: the folder, the cache and the index go; the notes stay as they are.
        let index = rig.cache().join(crate::source::markdown::INDEX_FILE);
        assert!(index.exists() && rig.cache().join(SourceKind::Markdown.cache_file()).exists());
        let before = rig.text("Tasks.md");
        assert_eq!(engine.disconnect_source(app, SourceKind::Markdown).await.unwrap(), (None, true));
        assert_eq!(rig.local.secret(entry(SourceKind::Markdown)), None);
        assert!(!index.exists());
        assert!(!rig.cache().join(SourceKind::Markdown.cache_file()).exists());
        assert_eq!(engine.bundle().status.auth, Auth::Missing);
        assert_eq!(rig.text("Tasks.md"), before);
        assert_eq!(rig.secrets.secret(entry(SourceKind::Todoist)).as_deref(), Some(TODOIST_SECRET));
    });
}

#[test]
fn a_repeating_task_with_only_a_start_date_is_listed_done_today_and_can_be_restored() {
    let today = crate::markdown::clock::today();
    let original = format!("- [ ] Water the plants 🔁 every week 🛫 {today}\n");
    let rig = notes_rig("engine-notes-start-only", &[("Home.md", original.as_str())]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        heard(app, "the notes to be read for what was done", DONE_EVENT, |done| done["ready"] == true).await;
        let plants = rig.id_of("Water the plants");
        // Its date is the start date, as a repeating task's.
        let shown = engine.bundle().data.snapshot.tasks.iter().find(|task| task.id == plants).and_then(|task| task.due.clone()).unwrap();
        assert_eq!((shown.date, shown.is_recurring), (today.to_string(), true));
        engine.complete(app, None, plants.clone()).unwrap();
        until("the tick to reach the note", || rig.text("Home.md").contains('✅')).await;
        until("the close to settle", || engine.bundle().data.closing.is_empty()).await;
        engine.refresh_done(app);
        // Sent once the notes have been read again: the list from here gives
        // it the time noted here, and its key changes when the notes' comes.
        heard(app, "the completion to be listed", DONE_EVENT, |done| done["items"][0]["id"] == plants.as_str()).await;
        let done = engine.default_done().items[0].clone();
        assert_eq!(done.id, plants);
        assert!(done.repeats && done.no_restore.is_none(), "{done:?}");
        // Restored: the added line goes and the ticked one opens again, as it was.
        engine.restore(app, None, done.key).await.unwrap();
        until("the restore to reach the note", || rig.text("Home.md") == original).await;
    });
}

#[test]
fn a_repeating_note_task_done_early_that_gets_the_date_it_had_comes_with_its_completion() {
    let today = crate::markdown::clock::today();
    let tomorrow = today.add_days(1);
    let line = |date| format!("- [ ] Stretch 🔁 every day when done 📅 {date}\n");
    let rig = notes_rig("engine-notes-same-date", &[("Home.md", line(tomorrow).as_str())]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        let stretch = rig.id_of("Stretch");
        let due = |data: &Value| data["tasks"].as_array().unwrap().iter().find(|task| task["id"] == stretch.as_str()).map(|task| task["due"]["date"].clone());
        engine.complete(app, None, stretch.clone()).unwrap();
        heard(app, "the completion to go through", DATA_EVENT, |data| data["closed"][0]["id"] == stretch.as_str()).await;
        // The next one counts from today, so it is tomorrow's again.
        assert_eq!(rig.text("Home.md"), line(tomorrow) + &format!("- [x] Stretch 🔁 every day when done 📅 {tomorrow} ✅ {today}\n"));

        // From the tick to its end the page is told that it is under way, and in the very event in
        // which that is over, that it went through. The date it is given with is the one it had.
        let told = sent(app, DATA_EVENT);
        let ticked = told.iter().position(|data| data["closing"][0]["id"] == stretch.as_str()).unwrap();
        let settled = told[ticked..].iter().position(|data| data["closing"].as_array().unwrap().is_empty()).unwrap() + ticked;
        assert!(told[..settled].iter().all(|data| data["closed"].as_array().unwrap().is_empty()));
        assert_eq!(told[settled]["closed"].as_array().unwrap().len(), 1);
        assert_eq!(told[settled]["closed"][0]["id"], stretch.as_str());
        assert!(told[settled]["closed"][0]["at"].as_u64().is_some_and(|at| at > 0));
        assert_eq!((due(&told[ticked]), due(&told[settled])), (Some(json!(tomorrow.to_string())), Some(json!(tomorrow.to_string()))));
    });
}

#[test]
fn a_repeating_note_task_renamed_in_obsidian_after_it_was_done_here_is_listed_done_today_once() {
    let today = crate::markdown::clock::today();
    let rig = notes_rig("engine-notes-renamed", &[("Home.md", &format!("- [ ] Water the plants 🔁 every week 📅 {today}\n"))]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        let plants = rig.id_of("Water the plants");
        engine.complete(app, None, plants.clone()).unwrap();
        until("the tick to reach the note", || rig.text("Home.md").contains('✅')).await;
        until("the close to settle", || engine.bundle().data.closing.is_empty()).await;
        // In Obsidian the open line, the first, gets another name, and another task is ticked.
        let edited = rig.text("Home.md").replacen("Water the plants", "Water the plants and the herbs", 1) + &format!("- [x] Feed the cat ✅ {today}\n");
        fs::write(rig.note("Home.md"), &edited).unwrap();
        engine.cycle(app).await;
        engine.refresh_done(app);
        // A list that has the cat was read after the rename.
        let has_cat = |done: &Value| done["items"].as_array().is_some_and(|items| items.iter().any(|item| item["content"] == "Feed the cat"));
        heard(app, "the note to be read for what was done", DONE_EVENT, has_cat).await;
        let done = engine.default_done();
        let mut names: Vec<&str> = done.items.iter().map(|each| each.content.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Feed the cat", "Water the plants"]);
        // It cannot be taken back any more, which is said, and the note stays as the user left it.
        let watered = done.items.iter().find(|each| each.id == plants).unwrap();
        assert_eq!(
            engine.restore(app, None, watered.key.clone()).await.unwrap_err(),
            "Not restored. This completion cannot be taken back from here: the lines in “Home.md” are not as Tickpane left them. Take it back in Obsidian."
        );
        assert_eq!(rig.text("Home.md"), edited);
        assert_eq!(rig.shown(), ["Water the plants and the herbs"]);
    });
}

#[test]
fn a_repeating_note_task_ticked_in_obsidian_twice_in_a_day_has_two_rows_of_its_own_in_done_today() {
    let today = crate::markdown::clock::today();
    let (yesterday, tomorrow) = (today.add_days(-1), today.add_days(1));
    let done = |due: String| format!("- [x] Water the plants 🔁 every day 📅 {due} ✅ {today}\n");
    let note = format!("- [ ] Water the plants 🔁 every day 📅 {tomorrow}\n") + &done(today.to_string()) + &done(yesterday.to_string());
    let rig = notes_rig("engine-notes-twice", &[("Home.md", note.as_str())]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        heard(app, "both to be listed", DONE_EVENT, |done| done["items"].as_array().is_some_and(|items| items.len() == 2)).await;
        let plants = rig.id_of("Water the plants");
        let items = engine.default_done().items;
        assert!(items.iter().all(|each| each.id == plants && each.repeats), "{items:?}");
        // The page has a row for each by its key, and two rows cannot share one.
        assert_ne!(items[0].key, items[1].key);
    });
}

#[test]
fn restoring_the_later_of_two_completions_of_a_repeating_task_leaves_the_earlier_one_listed() {
    let today = crate::markdown::clock::today();
    let line = |due| format!("- [ ] Water the plants 🔁 every day 📅 {due}\n");
    let rig = notes_rig("engine-notes-earlier", &[("Home.md", line(today.add_days(-1)).as_str())]);
    let (engine, app) = (rig.engine(), rig.handle());
    let ticks = || rig.text("Home.md").matches('✅').count();
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        let plants = rig.id_of("Water the plants");
        // Yesterday's, and seconds later today's.
        for count in 1..=2 {
            engine.complete(app, None, plants.clone()).unwrap();
            until("the tick to reach the note", || ticks() == count).await;
            until("the close to settle", || engine.bundle().data.closing.is_empty()).await;
        }
        // Until the notes have been read again they are listed with the times noted
        // here, and their keys change when the notes' own times come.
        let notes = engine.markdown().unwrap().completed_between(&rig.folder(), now_ms() - 86_400_000, now_ms() + 3_600_000).await.unwrap();
        let keys: Vec<String> = notes.iter().map(|each| format!("{}@{}", each.task.id, each.completed_at.unwrap())).collect();
        assert_eq!(keys.len(), 2);
        engine.refresh_done(app);
        let has = |done: &Value, key: &String| done["items"].as_array().is_some_and(|items| items.iter().any(|item| item["key"] == key.as_str()));
        heard(app, "both to be listed", DONE_EVENT, |done| keys.iter().all(|key| has(done, key))).await;
        let items = engine.default_done().items;
        assert!(items.len() == 2 && items.iter().all(|each| each.id == plants && each.repeats), "{items:?}");
        assert!(items[0].no_restore.is_none() && items[1].no_restore.is_some(), "only the later one can be taken back: {items:?}");

        engine.restore(app, None, items[0].key.clone()).await.unwrap();
        until("the restore to reach the note", || ticks() == 1).await;
        // Only the later one is gone, and the earlier one can be taken back now.
        let left = engine.default_done();
        assert_eq!(done_keys(&left), [items[1].key.clone()]);
        assert!(left.items[0].no_restore.is_none(), "{left:?}");
        // So it is once the notes have been read again.
        app.state::<Sent>().0.lock().unwrap().clear();
        engine.refresh_done(app);
        heard(app, "the notes to be read again", DONE_EVENT, |done| done["ready"] == true).await;
        assert!(sent(app, DONE_EVENT).iter().all(|done| done["items"][0]["key"] == items[1].key.as_str()));
        assert_eq!(done_keys(&engine.default_done()), [items[1].key.clone()]);
    });
}

#[test]
fn an_edit_that_moves_a_task_between_notes_is_refused_whole_and_writes_nothing() {
    let rig = notes_rig("engine-notes-move", &[("Tasks.md", "- [ ] Call the plumber\n"), ("Other.md", "- [ ] Buy bread\n")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        let plumber = rig.id_of("Call the plumber");
        let other = engine.bundle().data.snapshot.tasks.iter().find(|task| task.content == "Buy bread").and_then(|task| task.project_id.clone()).unwrap();
        // A rename and a move in one edit: neither is made, rather than the rename alone.
        let refused = engine.update(app, edit(json!({ "id": plumber, "content": "Call the electrician", "projectId": other }))).await.unwrap_err();
        assert_eq!(refused, "Not changed. Move the line to another note in Obsidian.");
        let unchanged = engine.update_many(app, vec![edit(json!({ "id": plumber, "content": "Call the electrician", "projectId": other }))]).await.unwrap();
        assert_eq!(unchanged.len(), 1);
        assert_eq!(unchanged[0].reason, "Move the line to another note in Obsidian.");
        engine.cycle(app).await;
        assert_eq!(rig.text("Tasks.md"), "- [ ] Call the plumber\n");
        assert_eq!(rig.text("Other.md"), "- [ ] Buy bread\n");
        assert_eq!(engine.bundle().status.pending, 0);
        // A rename alone is made.
        engine.update(app, edit(json!({ "id": plumber, "content": "Call the electrician" }))).await.unwrap();
        until("the rename to reach the note", || rig.text("Tasks.md") == "- [ ] Call the electrician\n").await;
    });
}

#[test]
fn a_tick_in_a_note_in_use_waits_in_the_queue_and_goes_in_once_the_note_is_free() {
    use std::os::windows::fs::OpenOptionsExt;
    let rig = notes_rig("engine-notes-locked", &[("Daily.md", "- [ ] Take out the bins\n- [ ] Feed the cat\n")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, rig.folder()).await.unwrap();
        let bins = rig.id_of("Take out the bins");
        // Obsidian or OneDrive holds the note while the tick goes out.
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(rig.note("Daily.md")).unwrap();
        engine.complete(app, None, bins).unwrap();
        until("the tick to wait in the queue", || engine.bundle().status.pending == 1).await;
        let error = engine.bundle().status.pending_error.unwrap();
        assert!(error.contains("“Daily.md” is in use by another program"), "{error}");
        assert_eq!(rig.shown(), ["Feed the cat"]);
        // A read meanwhile keeps the note's tasks as they were.
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.pending, 1);
        drop(held);
        assert_eq!(rig.text("Daily.md"), "- [ ] Take out the bins\n- [ ] Feed the cat\n");
        // Free again: the next read sends it, once.
        engine.cycle(app).await;
        assert_eq!(engine.bundle().status.pending, 0);
        assert_eq!(rig.text("Daily.md"), format!("- [x] Take out the bins ✅ {}\n- [ ] Feed the cat\n", crate::markdown::clock::today()));
        assert_eq!(rig.shown(), ["Feed the cat"]);
        engine.cycle(app).await;
        assert_eq!(rig.text("Daily.md").matches('✅').count(), 1);
        assert!(!rig.cache().join(SourceKind::Markdown.queue_file()).exists());
    });
}

#[test]
fn any_connected_follows_the_saved_secrets_of_every_source() {
    // Nothing saved anywhere: what a first start that has not chosen finds.
    let none = rig("any-none", SourceKind::Todoist, &[]);
    assert!(!none.engine().any_connected());
    // A secret of a source not in use counts too, the notes folder included.
    let other = rig("any-other", SourceKind::Todoist, &[SourceKind::Markdown]);
    assert!(other.engine().any_connected());
    // Connecting counts at once, without a switch; disconnecting the last one undoes it.
    let (engine, app) = (none.engine(), none.handle());
    run(async {
        engine.connect_source(app, SourceKind::Markdown, MARKDOWN_SECRET.into()).await.unwrap();
        assert!(engine.any_connected());
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        engine.disconnect_source(app, SourceKind::Markdown).await.unwrap();
        assert!(!engine.any_connected());
    });
}

// ------------------------------------------------------ several sources at once

const BOTH: [SourceKind; 2] = [SourceKind::Todoist, SourceKind::Notion];

/// An engine showing Todoist and Notion (new tasks going to Todoist), both
/// connected, each holding `todoist` and `notion` tasks, each synced once.
fn both_rig(name: &str, todoist: &[(&str, &str)], notion: &[(&str, &str)], timings: Timings) -> Rig {
    let rig = shown_rig(name, &BOTH, SourceKind::Todoist, &BOTH, timings);
    for (id, content) in todoist {
        rig.todoist.put(fake::task(id, content));
    }
    for (id, content) in notion {
        rig.notion.put(fake::task(id, content));
    }
    run(async {
        for kind in BOTH {
            rig.engine().lane(kind).cycle(rig.handle()).await;
        }
    });
    rig
}

impl Rig {
    /// The names of one source's tasks on show.
    fn shown_in(&self, kind: SourceKind) -> Vec<String> {
        let data = self.engine().lane(kind).bundle().data;
        let ticked: HashSet<String> = data.closing.iter().map(|closing| closing.id.clone()).collect();
        let mut names: Vec<String> = data.snapshot.tasks.iter().filter(|task| !ticked.contains(&task.id)).map(|task| task.content.clone()).collect();
        names.sort();
        names
    }

    /// The sources the events of this name were sent for, in order.
    fn sources_of(&self, name: &str) -> Vec<String> {
        self.events(name).iter().filter_map(|payload| payload["source"].as_str().map(str::to_string)).collect()
    }
}

#[test]
fn two_shown_sources_each_sync_on_their_own_and_say_which_they_are() {
    let rig = shown_rig("both-sync", &BOTH, SourceKind::Todoist, &BOTH, quick());
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // Each lane is read by itself, with its own secret.
        assert_eq!(engine.lane(SourceKind::Notion).cycle(app).await, POLL_INTERVAL);
        assert_eq!(rig.sources_of(DATA_EVENT), ["notion"]);
        assert!(rig.sources_of(STATUS_EVENT).iter().all(|source| source == "notion"));
        assert!(requests(&rig.todoist).is_empty());
        assert_eq!(engine.lane(SourceKind::Todoist).cycle(app).await, POLL_INTERVAL);
        assert_eq!(rig.sources_of(DATA_EVENT), ["notion", "todoist"]);
        assert!(rig.sources_of(STATUS_EVENT).contains(&"todoist".to_string()));
        assert_eq!(rig.shown_in(SourceKind::Todoist), ["Todoist task"]);
        assert_eq!(rig.shown_in(SourceKind::Notion), ["Notion page"]);

        // The page's start: every shown source, Todoist first, each saying which it is.
        let lanes = engine.lanes();
        assert_eq!(lanes.iter().map(|lane| lane.source).collect::<Vec<_>>(), BOTH);
        let first = serde_json::to_value(&lanes[0]).unwrap();
        assert_eq!((first["source"].clone(), first["data"]["source"].clone(), first["status"]["source"].clone()), (json!("todoist"), json!("todoist"), json!("todoist")));
        assert_eq!(serde_json::to_value(&lanes[1]).unwrap()["data"]["tasks"][0]["id"], "n1");
        // The ids are the services' own.
        assert!(engine.lane(SourceKind::Notion).bundle().data.snapshot.tasks.iter().all(|task| task.id == "n1"));

        // Both shown, Todoist the default; the others neither.
        let infos = engine.source_infos();
        let flags: Vec<(bool, bool)> = infos.iter().map(|info| (info.active, info.is_default)).collect();
        assert_eq!(flags, [(true, true), (true, false), (false, false), (false, false), (false, false)]);
        assert_eq!(serde_json::to_value(&infos[0]).unwrap()["isDefault"], true);
        assert_eq!(serde_json::to_value(&infos[1]).unwrap()["isDefault"], false);
        assert_eq!(engine.token_entry(), entry(SourceKind::Todoist));
        // Each done list names its source.
        let done: Vec<SourceKind> = engine.done_today().iter().map(|each| each.source_kind).collect();
        assert_eq!(done, BOTH);
        // The lanes not shown wait, asking nothing.
        assert_eq!(engine.lane(SourceKind::GoogleTasks).cycle(app).await, WAIT_FOR_TOKEN);
        assert!(rig.google.calls().is_empty());
        let diagnostics = engine.diagnostics();
        assert_eq!((diagnostics["shown"].clone(), diagnostics["default"].clone()), (json!(["Todoist", "Notion"]), json!("Todoist")));
        assert_eq!(diagnostics["lanes"][1]["source"], "Notion");
    });
}

#[test]
fn an_action_naming_a_source_reaches_only_it_and_one_naming_none_goes_by_the_id() {
    let rig = both_rig("both-route", &[("t1", "Todoist task")], &[("n1", "Notion page"), ("n2", "Another page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let todoist_before = requests(&rig.todoist).len();
        engine.update(app, edit(json!({ "id": "n1", "content": "Renamed page", "source": "notion" }))).await.unwrap();
        assert_eq!(rig.notion.open_task("n1").unwrap().content, "Renamed page");
        assert_eq!(requests(&rig.todoist).len(), todoist_before);

        // No source named: the lane that holds the id.
        let notion_before = requests(&rig.notion).len();
        engine.update(app, edit(json!({ "id": "t1", "content": "Renamed task" }))).await.unwrap();
        assert_eq!(rig.todoist.open_task("t1").unwrap().content, "Renamed task");
        assert_eq!(requests(&rig.notion).len(), notion_before);
        engine.complete(app, None, "n2".into()).unwrap();
        until("the Notion close", || rig.notion.open_task("n2").is_none()).await;
        assert!(closes(&rig.todoist.sent_changes().concat()).is_empty());
        let edits = vec![edit(json!({ "id": "t1", "priority": 4 })), edit(json!({ "id": "n1", "priority": 4, "source": "notion" }))];
        assert!(engine.update_many(app, edits).await.unwrap().is_empty());
        assert_eq!((rig.todoist.open_task("t1").unwrap().priority, rig.notion.open_task("n1").unwrap().priority), (4, 4));

        // Adds go to the source named, else to the default one.
        engine.add_with(app, Some(SourceKind::Notion), "Buy milk".into(), None, None, None, Vec::new()).await.unwrap();
        engine.add_with(app, None, "Call mum".into(), None, None, None, Vec::new()).await.unwrap();
        assert!(rig.notion.open_names().contains(&"Buy milk".to_string()));
        assert!(rig.todoist.open_names().contains(&"Call mum".to_string()));
        assert!(!rig.todoist.open_names().contains(&"Buy milk".to_string()));

        // A source that is not shown is asked nothing.
        let hidden = engine.complete(app, Some(SourceKind::GoogleTasks), "g1".into()).unwrap_err();
        assert_eq!(hidden, "Show Google Tasks' tasks in Settings first.");
        assert!(engine.add_with(app, Some(SourceKind::Markdown), "x".into(), None, None, None, Vec::new()).await.is_err());
        assert!(rig.google.calls().is_empty() && rig.markdown.calls().is_empty());
        // The projects asked for are the source's; a task opens with its own source.
        assert!(engine.projects(Some(SourceKind::GoogleTasks)).is_empty());
        assert_eq!(engine.source_of_task(None, "n1").unwrap().kind(), SourceKind::Notion);
        assert_eq!(engine.source_of_task(Some(SourceKind::Todoist), "n1").err().unwrap(), "That task is no longer in Todoist.");
        assert!(engine.shows_task(SourceKind::Notion, "n1") && !engine.shows_task(SourceKind::Todoist, "n1"));
    });
}

#[test]
fn one_source_offline_signed_out_or_needing_setup_leaves_the_other_syncing() {
    let rig = both_rig("both-trouble", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    let (todoist, notion) = (engine.lane(SourceKind::Todoist), engine.lane(SourceKind::Notion));
    run(async {
        rig.notion.fail(Op::Sync, ApiError::Network("no connection".into()));
        assert_eq!(notion.cycle(app).await, Duration::from_secs(15));
        rig.todoist.put(fake::task("t2", "Added on the phone"));
        assert_eq!(todoist.cycle(app).await, POLL_INTERVAL);
        let (t, n) = (todoist.bundle().status, notion.bundle().status);
        assert_eq!((t.phase, t.error), (Phase::Idle, None));
        assert_eq!((n.phase, n.error.as_deref()), (Phase::Offline, Some("Could not reach Notion: no connection.")));
        assert_eq!(rig.shown_in(SourceKind::Todoist), ["Added on the phone", "Todoist task"]);
        // Offline, its copy still shows.
        assert_eq!(rig.shown_in(SourceKind::Notion), ["Notion page"]);
        let offline = rig.events(STATUS_EVENT).into_iter().find(|status| status["phase"] == "offline").unwrap();
        assert_eq!(offline["source"], "notion");

        rig.notion.fail(Op::Sync, ApiError::Unauthorized);
        assert_eq!(notion.cycle(app).await, WAIT_FOR_TOKEN);
        assert_eq!(notion.bundle().status.auth, Auth::Invalid);
        engine.update(app, edit(json!({ "id": "t1", "content": "Still works" }))).await.unwrap();
        assert_eq!(rig.todoist.open_task("t1").unwrap().content, "Still works");
        assert_eq!(todoist.bundle().status.auth, Auth::Ok);

        // A new token for Notion, and then something to set up there: Notion's alone.
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        let problem = "Choose a Notion database in Settings.";
        rig.notion.fail(Op::Sync, ApiError::Setup(problem.into()));
        assert_eq!(notion.cycle(app).await, WAIT_FOR_SETUP);
        assert_eq!(todoist.cycle(app).await, POLL_INTERVAL);
        let infos = engine.source_infos();
        assert_eq!((infos[0].setup.as_deref(), infos[1].setup.as_deref()), (None, Some(problem)));
        assert_eq!((todoist.bundle().status.setup, notion.bundle().status.setup.as_deref()), (None, Some(problem)));
    });
}

#[test]
fn a_source_whose_ticks_or_queue_cannot_be_sent_is_not_hidden_and_nothing_changes() {
    let rig = both_rig("both-refuse", &[("t1", "Todoist task")], &[("n1", "Notion page"), ("n2", "Another page")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, Some(SourceKind::Notion), "n1".into()).unwrap();
        rig.notion.fail(Op::Send, ApiError::Network("no connection".into()));
        rig.forget_events();
        let refused = engine.set_shown(app, vec![SourceKind::Todoist], SourceKind::Todoist).await.unwrap_err();
        assert_eq!(refused, "1 ticked task could not be sent to Notion yet. Try again when Notion can be reached.");
        assert_eq!(engine.shown(), BOTH);
        let notion = engine.lane(SourceKind::Notion).bundle();
        assert_eq!(notion.data.closing, [ClosingTask { id: "n1".into(), undoable: true }]);
        assert!(notion.status.has_snapshot && engine.lane(SourceKind::Notion).is_shown());
        assert!(rig.events(DATA_EVENT).is_empty() && rig.events(FILTER_EVENT).is_empty());

        // A change that waits and cannot be sent holds it back too.
        engine.undo_complete(app);
        rig.notion.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "n2", "content": "Renamed" }))).await.unwrap();
        assert_eq!(engine.pending_items().iter().map(|item| item.source).collect::<Vec<_>>(), [SourceKind::Notion]);
        rig.notion.fail(Op::Apply, ApiError::Network("no connection".into()));
        let refused = engine.set_shown(app, vec![SourceKind::Todoist], SourceKind::Todoist).await.unwrap_err();
        assert_eq!(refused, "1 change could not be sent to Notion yet. Try again when Notion can be reached, or discard them in the pending list.");
        assert_eq!(engine.shown(), BOTH);
        assert_eq!(engine.lane(SourceKind::Notion).bundle().status.pending, 1);
        assert_eq!(rig.shown_in(SourceKind::Notion), ["Notion page", "Renamed"]);
    });

    // Of three, one hidden before the one that refuses stays hidden, and nothing new is shown.
    let three = [SourceKind::Todoist, SourceKind::Notion, SourceKind::GoogleTasks];
    let rig = shown_rig("three-refuse", &three, SourceKind::Todoist, &three, patient());
    rig.todoist.put(fake::task("t1", "Todoist task"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        for kind in three {
            engine.lane(kind).cycle(app).await;
        }
        engine.complete(app, Some(SourceKind::Notion), "n1".into()).unwrap();
        rig.notion.fail(Op::Send, ApiError::Network("no connection".into()));
        let refused = engine.set_shown(app, vec![SourceKind::Markdown], SourceKind::Markdown).await.unwrap_err();
        assert!(refused.starts_with("1 ticked task could not be sent to Notion yet."), "{refused}");
        assert_eq!(engine.shown(), [SourceKind::Notion, SourceKind::GoogleTasks]);
        // Todoist was the default: it is the first still shown now.
        assert_eq!(engine.default_kind(), SourceKind::Notion);
        assert!(!engine.lane(SourceKind::Todoist).is_shown() && !engine.lane(SourceKind::Markdown).is_shown());
        assert_eq!(engine.lane(SourceKind::Todoist).bundle().status.auth, Auth::Missing);
        // Its copy was kept, for when it is shown again.
        assert!(store::load(&rig.cache(SourceKind::Todoist)).is_loaded());
        assert!(rig.markdown.calls().is_empty());
    });
}

#[test]
fn a_shown_source_whose_secret_is_gone_blocks_no_change_and_can_be_turned_off() {
    // Shown with Todoist when the app last ran, but its secret is not there at start.
    let rig = shown_rig("both-secret-gone", &BOTH, SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::GoogleTasks], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        assert_eq!(engine.shown(), BOTH.to_vec());
        assert!(!engine.lane(SourceKind::Notion).is_connected());
        let three = vec![SourceKind::Todoist, SourceKind::Notion, SourceKind::GoogleTasks];

        // Another source joins: only it has to be connected.
        assert!(engine.set_shown(app, three.clone(), SourceKind::Todoist).await.unwrap());
        assert_eq!(engine.shown(), three);
        // New tasks can go to another connected source, but not to Notion.
        assert!(engine.set_shown(app, three.clone(), SourceKind::GoogleTasks).await.unwrap());
        assert_eq!(engine.set_shown(app, three.clone(), SourceKind::Notion).await.unwrap_err(), "Connect Notion first.");
        assert_eq!((engine.shown(), engine.default_kind()), (three, SourceKind::GoogleTasks));

        // Notion can be turned off.
        assert!(engine.set_shown(app, vec![SourceKind::Todoist, SourceKind::GoogleTasks], SourceKind::GoogleTasks).await.unwrap());
        assert_eq!(engine.shown(), [SourceKind::Todoist, SourceKind::GoogleTasks]);
        assert!(!engine.lane(SourceKind::Notion).is_shown());
        // And not back on without its secret.
        assert_eq!(engine.set_shown(app, vec![SourceKind::Todoist, SourceKind::Notion], SourceKind::Todoist).await.unwrap_err(), "Connect Notion first.");
        assert!(rig.notion.calls().is_empty());
    });
}

#[test]
fn two_sources_are_shown_only_when_both_are_connected_and_the_default_alone_changes_no_lane() {
    let rig = connected("both-unconnected", SourceKind::Todoist, &[("t1", "Todoist task")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        let refused = engine.set_shown(app, BOTH.to_vec(), SourceKind::Todoist).await.unwrap_err();
        assert_eq!(refused, "Connect Notion first.");
        assert_eq!(engine.shown(), [SourceKind::Todoist]);
        assert!(rig.notion.calls().is_empty());

        rig.notion.put(fake::task("n1", "Notion page"));
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        // Given out of order, twice, and with a default not among them: kept in order, each once.
        assert!(engine.set_shown(app, vec![SourceKind::Notion, SourceKind::Todoist, SourceKind::Notion], SourceKind::Markdown).await.unwrap());
        assert_eq!((engine.shown(), engine.default_kind()), (BOTH.to_vec(), SourceKind::Todoist));
        // Notion's tasks come with its first read, which its own loop makes.
        assert_eq!(engine.lane(SourceKind::Notion).cycle(app).await, POLL_INTERVAL);
        assert_eq!(rig.shown_in(SourceKind::Notion), ["Notion page"]);
        // Todoist stayed as it was.
        assert_eq!(rig.shown_in(SourceKind::Todoist), ["Todoist task"]);

        let asked = (requests(&rig.todoist).len(), requests(&rig.notion).len());
        rig.forget_events();
        assert!(engine.set_shown(app, BOTH.to_vec(), SourceKind::Notion).await.unwrap());
        assert_eq!((engine.default_kind(), engine.token_entry()), (SourceKind::Notion, entry(SourceKind::Notion)));
        assert_eq!((requests(&rig.todoist).len(), requests(&rig.notion).len()), asked);
        assert!(rig.events(DATA_EVENT).is_empty());
        assert!(!engine.set_shown(app, BOTH.to_vec(), SourceKind::Notion).await.unwrap());
    });
}

#[test]
fn disconnecting_one_of_two_shown_sources_stops_showing_it_and_moves_the_default() {
    let rig = both_rig("both-disconnect", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.set_shown(app, BOTH.to_vec(), SourceKind::Notion).await.unwrap();
        assert_eq!(engine.disconnect_source(app, SourceKind::Notion).await.unwrap(), (None, true));
        assert_eq!((engine.shown(), engine.default_kind()), (vec![SourceKind::Todoist], SourceKind::Todoist));
        assert!(!engine.lane(SourceKind::Notion).is_shown());
        assert_eq!(rig.secrets.secret(entry(SourceKind::Notion)), None);
        assert!(!rig.cache(SourceKind::Notion).exists());
        let infos = engine.source_infos();
        assert_eq!((infos[1].connected, infos[1].active, infos[0].is_default), (false, false, true));
        assert_eq!(rig.shown_in(SourceKind::Todoist), ["Todoist task"]);
        assert_eq!(engine.lane(SourceKind::Notion).cycle(app).await, WAIT_FOR_TOKEN);

        // The only one shown stays, and shows its connect screen.
        assert_eq!(engine.disconnect_source(app, SourceKind::Todoist).await.unwrap(), (None, true));
        assert_eq!(engine.shown(), [SourceKind::Todoist]);
        assert_eq!(engine.lane(SourceKind::Todoist).bundle().status.auth, Auth::Missing);
    });
}

#[test]
fn from_two_shown_sources_to_one_the_other_leaves_as_a_switch_did_and_the_one_staying_is_left_alone() {
    // The tick must not go out by itself meanwhile, which sends the tasks again.
    let rig = both_rig("both-to-one", &[("t1", "Todoist task"), ("t2", "Ticked just now")], &[("n1", "Notion page")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.complete(app, Some(SourceKind::Todoist), "t2".into()).unwrap();
        let notion_asked = requests(&rig.notion).len();
        rig.forget_events();
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!((engine.shown(), engine.default_kind()), (vec![SourceKind::Notion], SourceKind::Notion));
        // The tick went to Todoist first, and its copy was saved for next time, to be read in full then.
        assert_eq!(closes(&rig.todoist.sent_changes().concat()), ["t2"]);
        let kept = store::load(&rig.cache(SourceKind::Todoist));
        assert_eq!(kept.tasks.keys().collect::<Vec<_>>(), ["t1"]);
        assert_eq!(kept.next_sync_token(), FULL_SYNC_TOKEN);
        assert!(engine.lane(SourceKind::Todoist).bundle().data.snapshot.tasks.is_empty());
        // Notion was shown already: nothing of it was asked again or sent anew.
        assert_eq!(requests(&rig.notion).len(), notion_asked);
        assert!(rig.events(DATA_EVENT).is_empty());
        assert_eq!(rig.shown(), ["Notion page"]);
    });
}

#[test]
fn a_task_is_not_moved_to_a_project_of_another_source_and_nothing_is_sent() {
    let rig = both_rig("both-move", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    let project = |id: &str| -> Project { serde_json::from_value(json!({ "id": id, "name": id })).unwrap() };
    engine.lane(SourceKind::Todoist).lock().snapshot.projects.insert("work".into(), project("work"));
    engine.lane(SourceKind::Notion).lock().snapshot.projects.insert("errands".into(), project("errands"));
    run(async {
        let asked = (requests(&rig.todoist).len(), requests(&rig.notion).len());
        let refused = engine.update(app, edit(json!({ "id": "t1", "projectId": "errands", "content": "Renamed" }))).await.unwrap_err();
        assert_eq!(refused, "Not changed. Tickpane cannot move a task from Todoist to Notion.");
        let unchanged = engine.update_many(app, vec![edit(json!({ "id": "n1", "projectId": "work", "source": "notion" }))]).await.unwrap();
        assert_eq!(unchanged, [Unchanged { id: "n1".into(), name: "Notion page".into(), reason: "Tickpane cannot move a task from Notion to Todoist.".into() }]);
        assert_eq!((requests(&rig.todoist).len(), requests(&rig.notion).len()), asked);
        assert_eq!(rig.shown_in(SourceKind::Todoist), ["Todoist task"]);
        // Within its own source the move goes as it always has.
        engine.update(app, edit(json!({ "id": "t1", "projectId": "work" }))).await.unwrap();
        assert_eq!(rig.todoist.open_task("t1").unwrap().project_id.as_deref(), Some("work"));
    });
}

#[test]
fn at_exit_the_shown_sources_send_their_ticks_at_once_within_one_exit_timeout() {
    let timings = Timings { undo_window: Duration::from_secs(60), exit_timeout: Duration::from_secs(1), ..quick() };
    let rig = both_rig("both-exit", &[("t1", "Todoist task")], &[("n1", "Notion page")], timings);
    let engine = rig.engine();
    engine.complete(rig.handle(), Some(SourceKind::Todoist), "t1".into()).unwrap();
    engine.complete(rig.handle(), Some(SourceKind::Notion), "n1".into()).unwrap();
    // Each source takes longer than the exit timeout to answer, and begins to
    // only once it hears that the other has been asked too. One after the
    // other, the first would wait for that in vain. (How long both take
    // together does not tell: on a busy PC they are late either way.)
    let slow = Duration::from_millis(1200);
    let together: Arc<Mutex<Vec<bool>>> = Arc::default();
    let answering = |say: mpsc::Sender<()>, hear: mpsc::Receiver<()>| {
        let together = together.clone();
        move || {
            let _ = say.send(());
            let heard = hear.recv_timeout(Duration::from_secs(10)).is_ok();
            together.lock().unwrap().push(heard);
            thread::sleep(slow);
        }
    };
    let (todoist_says, from_todoist) = mpsc::channel();
    let (notion_says, from_notion) = mpsc::channel();
    rig.todoist.on_send(answering(todoist_says, from_notion));
    rig.notion.on_send(answering(notion_says, from_todoist));

    let began = std::time::Instant::now();
    engine.finish_closes();
    assert!(began.elapsed() >= slow, "both answers were waited for");
    assert_eq!(*together.lock().unwrap(), [true, true], "both were asked at once");
    let sent = |fake: &FakeSource| -> Vec<String> {
        fake.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Send { changes } => Some(closes(&changes).concat()),
                _ => None,
            })
            .collect()
    };
    assert_eq!((sent(&rig.todoist), sent(&rig.notion)), (vec!["t1".to_string()], vec!["n1".to_string()]));
    // Both went through, and their queue files with them.
    assert!(!rig.queue(SourceKind::Todoist).exists() && !rig.queue(SourceKind::Notion).exists());
    engine.flush();
    assert!(store::load(&rig.cache(SourceKind::Todoist)).is_loaded() && store::load(&rig.cache(SourceKind::Notion)).is_loaded());
}

#[test]
fn a_change_of_several_tasks_is_not_held_up_by_another_source_that_does_not_answer() {
    let rig = both_rig("both-bulk", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let app = rig.handle().clone();
    run(async {
        // Notion receives its edit and does not answer for now.
        let go_on = rig.notion.hold(Op::Apply);
        let handle = app.clone();
        let changing = tauri::async_runtime::spawn(async move {
            // Notion's edit first: one source after the other, Todoist's would wait for it.
            let edits = vec![
                edit(json!({ "id": "n1", "content": "Notion renamed", "source": "notion" })),
                edit(json!({ "id": "t1", "content": "Todoist renamed", "source": "todoist" })),
            ];
            handle.state::<SyncEngine>().update_many(&handle, edits).await
        });
        until("Notion holding the edit", || rig.notion.holding() == 1).await;
        until("Todoist's edit made", || rig.todoist.open_task("t1").is_some_and(|task| task.content == "Todoist renamed")).await;
        assert_eq!(rig.notion.holding(), 1);

        go_on.notify_one();
        assert_eq!(changing.await.unwrap(), Ok(Vec::new()));
        assert_eq!(rig.notion.open_task("n1").unwrap().content, "Notion renamed");
    });
}

#[test]
fn a_change_of_several_tasks_keeps_the_rule_for_what_could_not_be_tried() {
    // Notion is shown with Todoist, but its secret is gone: it can try nothing.
    let rig = shown_rig("both-bulk-refused", &BOTH, SourceKind::Todoist, &[SourceKind::Todoist], quick());
    rig.todoist.put(fake::task("t1", "Todoist task"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.lane(SourceKind::Todoist).cycle(app).await;
        // Nothing could be tried anywhere: the reason alone, as with one source.
        let reason = engine.update_many(app, vec![edit(json!({ "id": "n1", "content": "Renamed", "source": "notion" }))]).await.unwrap_err();
        // With Todoist's edit beside it, Todoist's is made and Notion's comes back with that reason.
        let edits = vec![
            edit(json!({ "id": "n1", "content": "Renamed", "source": "notion" })),
            edit(json!({ "id": "t1", "content": "Todoist renamed", "source": "todoist" })),
        ];
        let unchanged = engine.update_many(app, edits).await.unwrap();
        assert_eq!(unchanged.iter().map(|each| (each.id.as_str(), each.reason.as_str())).collect::<Vec<_>>(), [("n1", reason.as_str())]);
        assert_eq!(rig.todoist.open_task("t1").unwrap().content, "Todoist renamed");
    });
}

#[test]
fn a_filter_view_runs_with_the_source_that_has_filters_and_with_none_shown_goes_nowhere() {
    let rig = both_rig("both-filter", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        assert_eq!(engine.filter_source(), Some(SourceKind::Todoist));
        engine.set_filter_query(app, Some("today".into()));
        rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        assert_eq!(engine.lane(SourceKind::Todoist).bundle().filter.unwrap().source, SourceKind::Todoist);
        assert!(engine.lane(SourceKind::Notion).bundle().filter.is_none());
        assert!(!rig.notion.calls().iter().any(|call| matches!(call, Call::Filter(_))));
        let result = rig.events(FILTER_EVENT).into_iter().find(|event| !event.is_null()).unwrap();
        assert_eq!(result["source"], "todoist");
        // A source that is not shown is not asked to sync, nor are its reminders' tasks open.
        engine.refresh_lane(SourceKind::GoogleTasks);
        assert!(rig.google.calls().is_empty());
        assert_eq!(engine.occurrence(Some(SourceKind::GoogleTasks), "n1", "x"), Occurrence::Gone);
        assert!(!engine.knows_project("nothing"));
    });
    // Without Todoist shown there is no filter to run, and the query goes nowhere.
    let notion = connected("notion-filter", SourceKind::Notion, &[("n1", "Notion page")]);
    assert_eq!(notion.engine().filter_source(), None);
    notion.engine().set_filter_query(notion.handle(), Some("today".into()));
    assert!(notion.engine().lane(SourceKind::Notion).lock().filter_query.is_none());
}

#[test]
fn another_sources_new_secret_leaves_the_filter_answer_of_the_source_that_runs_the_filter() {
    let rig = both_rig("both-filter-kept", &[("t1", "Todoist task")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.set_filter_query(app, Some("today".into()));
        rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        rig.forget_events();
        // Notion's token checked again in Settings, then a sign-in saved again:
        // Notion starts over, but it runs no filter, so the page hears nothing
        // about one, and Todoist's answer stays where it is.
        engine.connect_source(app, SourceKind::Notion, NOTION_SECRET.into()).await.unwrap();
        assert_eq!(engine.take_secret(app, SourceKind::Notion, NOTION_SECRET.into()).await, None);
        assert!(!rig.events(DATA_EVENT).is_empty());
        assert!(rig.events(FILTER_EVENT).is_empty(), "{:?}", rig.events(FILTER_EVENT));
        assert!(engine.lane(SourceKind::Todoist).bundle().filter.is_some());

        // Todoist's own new token clears its answer, as it always did, and its
        // filter runs again with the same query.
        engine.connect_source(app, SourceKind::Todoist, TODOIST_SECRET.into()).await.unwrap();
        assert_eq!(rig.events(FILTER_EVENT), [Value::Null]);
        assert!(engine.lane(SourceKind::Todoist).bundle().filter.is_none());
        engine.lane(SourceKind::Todoist).cycle(app).await;
        until("the filter run again", || engine.lane(SourceKind::Todoist).bundle().filter.is_some()).await;
        assert_eq!(engine.lane(SourceKind::Todoist).bundle().filter.unwrap().query, "today");
    });
}

#[test]
fn another_notion_database_leaves_the_filter_answer_of_the_source_that_runs_the_filter() {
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
    let notion_api = Arc::new(Script::new().on(Method::Get, "data_sources/ds2", vec![script::ok(schema("ds2"))]));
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
    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-both-notion-database", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let secrets = Arc::new(MemoryStore::default());
    secrets.put(entry(SourceKind::Todoist), TODOIST_SECRET);
    secrets.put(entry(SourceKind::Notion), NOTION_SECRET);
    let todoist = Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET));
    todoist.put(fake::task("t1", "Todoist task"));
    let notion = Arc::new(NotionSource::with_transport(Some(mapping("ds1")), notion_api, script::QUICK));
    let sources = Sources::with_notion(todoist, notion.clone());

    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets, Arc::new(MemoryStore::default()), true, dir.clone(), &BOTH, SourceKind::Todoist, None, quick()));
    app.manage(Sent::default());
    let (engine, handle) = (app.state::<SyncEngine>(), app.handle());
    run(async {
        engine.lane(SourceKind::Todoist).cycle(handle).await;
        engine.set_filter_query(handle, Some("today".into()));
        heard(handle, "the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        let before = sent(handle, FILTER_EVENT);

        engine.set_notion_mapping(handle, mapping("ds2")).await.unwrap();
        assert_eq!(notion.mapping(), Some(mapping("ds2")));
        // Notion starts over with the other database; the page hears nothing
        // about a filter, and Todoist's answer stays.
        assert_eq!(sent(handle, FILTER_EVENT), before);
        assert!(engine.lane(SourceKind::Todoist).bundle().filter.is_some());
    });
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_request_naming_no_source_finds_its_lane_by_any_id_it_holds() {
    let rig = both_rig("both-ids", &[("t1", "Todoist task")], &[("n1", "Notion page")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        // A completion listed in Notion's done list, by its key.
        rig.notion.complete_elsewhere("n1", now_ms() - 60_000);
        engine.lane(SourceKind::Notion).cycle(app).await;
        until("Notion's done list", || engine.lane(SourceKind::Notion).done_today().items.len() == 1).await;
        let key = engine.lane(SourceKind::Notion).done_today().items[0].key.clone();
        assert_eq!(engine.route(None, Some(&key)).unwrap().kind(), SourceKind::Notion);
        // A task still to be added, by its temporary id, and its waiting change by its id.
        rig.notion.fail(Op::Add, ApiError::Network("no connection".into()));
        let temporary = engine.add_with(app, Some(SourceKind::Notion), "Buy milk".into(), None, None, None, Vec::new()).await.unwrap().unwrap();
        assert!(queue::is_temp(&temporary.id));
        assert_eq!(engine.route(None, Some(&temporary.id)).unwrap().kind(), SourceKind::Notion);
        let waiting = engine.pending_items();
        assert_eq!((waiting.len(), waiting[0].source), (1, SourceKind::Notion));
        assert_eq!(serde_json::to_value(&waiting[0]).unwrap()["source"], "notion");
        assert_eq!(engine.route(None, Some(&waiting[0].id)).unwrap().kind(), SourceKind::Notion);
        engine.discard_pending(app, None, &waiting[0].id).unwrap();
        assert!(engine.pending_items().is_empty());
        // An id no shown source holds goes to the default one, which says so in its own words.
        assert_eq!(engine.route(None, Some("nowhere")).unwrap().kind(), SourceKind::Todoist);
        assert_eq!(engine.update(app, edit(json!({ "id": "nowhere", "content": "x" }))).await.unwrap_err(), "That task is no longer in Todoist.");
    });
}

#[test]
fn a_shown_set_is_kept_in_order_once_each_and_never_empty() {
    use super::hub::normalised;
    assert_eq!(normalised(&[], SourceKind::Notion), (vec![SourceKind::Notion], SourceKind::Notion));
    assert_eq!(
        normalised(&[SourceKind::MicrosoftTodo, SourceKind::Todoist, SourceKind::Todoist], SourceKind::MicrosoftTodo),
        (vec![SourceKind::Todoist, SourceKind::MicrosoftTodo], SourceKind::MicrosoftTodo)
    );
    assert_eq!(normalised(&[SourceKind::Markdown, SourceKind::Notion], SourceKind::Todoist), (vec![SourceKind::Notion, SourceKind::Markdown], SourceKind::Notion));
    // An engine started with a default not shown sends new tasks to the first shown.
    let rig = shown_rig("start-default", &[SourceKind::Notion, SourceKind::GoogleTasks], SourceKind::Todoist, &[], quick());
    assert_eq!((rig.engine().shown(), rig.engine().default_kind()), (vec![SourceKind::Notion, SourceKind::GoogleTasks], SourceKind::Notion));
}

#[test]
fn while_an_update_takes_over_ticks_and_adds_are_refused_until_it_is_called_off() {
    let rig = rig("leaving", SourceKind::Todoist, &[SourceKind::Todoist]);
    rig.todoist.put(fake::task("1", "Call dentist"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        // updates.rs: the setup is about to take over, and the program ends with it.
        engine.set_leaving(true);
        let ticked = engine.complete(app, Some(SourceKind::Todoist), "1".into());
        assert!(ticked.unwrap_err().contains("installing an update"));
        let added = engine.add_with(app, None, "Buy milk".into(), None, None, None, Vec::new()).await;
        assert!(added.unwrap_err().contains("installing an update"));
        // Edits, moves, restores and discards too: none goes out to be cut off.
        assert!(engine.update_many(app, Vec::new()).await.unwrap_err().contains("installing an update"));
        assert!(engine.restore(app, Some(SourceKind::Todoist), "1".into()).await.unwrap_err().contains("installing an update"));
        assert!(engine.discard_pending(app, Some(SourceKind::Todoist), "1").unwrap_err().contains("installing an update"));
        assert!(rig.todoist.calls().iter().all(|call| !matches!(call, Call::Send { .. })), "nothing was sent");
        // The setup did not start: taken again.
        engine.set_leaving(false);
        engine.complete(app, Some(SourceKind::Todoist), "1".into()).unwrap();
    });
}

// ------------------------------------------- what happens while a source is hidden

/// A switch to `kind` asked for from the page, while the test does something else.
fn spawn_switch(app: &AppHandle<MockRuntime>, kind: SourceKind) -> tauri::async_runtime::JoinHandle<Result<bool, String>> {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { app.state::<SyncEngine>().set_source(&app, kind).await })
}

/// From now on, as each request that makes changes at once (`send`) begins,
/// the next of `ids` is ticked in `kind`: a task ticked while those ticked
/// before it are on their way.
fn tick_on_send(rig: &Rig, kind: SourceKind, ids: &[&str]) {
    let app = rig.handle().clone();
    let ids: Mutex<VecDeque<String>> = Mutex::new(ids.iter().map(|id| id.to_string()).collect());
    rig.fake(kind).on_send(move || {
        if let Some(id) = ids.lock().unwrap().pop_front() {
            app.state::<SyncEngine>().complete(&app, Some(kind), id).unwrap();
        }
    });
}

/// The changes of each request that made changes at once (`send`), in order.
fn sends(fake: &FakeSource) -> Vec<Vec<Change>> {
    fake.calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::Send { changes } => Some(changes),
            _ => None,
        })
        .collect()
}

#[test]
fn a_change_that_joins_the_queue_while_a_hide_settles_holds_the_hide_back_and_stays_in_memory_and_in_its_file() {
    // The switch waits long enough for the answer, and for what it sends, on a busy PC too.
    let timings = Timings { settle_wait: Duration::from_secs(20), exit_timeout: Duration::from_secs(20), ..quick() };
    let rig = rig_with("hide-queued-meanwhile", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion], timings);
    rig.todoist.put(fake::task("1", "Call dentist"));
    rig.notion.put(fake::task("n1", "Notion page"));
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        // A rename on its way, held there. The connection drops under it, and
        // is still down when the hide tries to send it.
        let go_on = rig.todoist.hold(Op::Apply);
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        let rename = spawn_update(app, json!({ "id": "1", "content": "Call the dentist" }));
        until("the rename to be on its way", || rig.todoist.holding() == 1).await;

        // The switch: nothing waits and nothing is ticked yet, so it waits for
        // the answer to the rename, which then joins the queue.
        let switch = spawn_switch(app, SourceKind::Notion);
        pause(100).await;
        go_on.notify_one();
        rename.await.unwrap().unwrap();
        let refused = switch.await.unwrap().unwrap_err();
        assert_eq!(refused, "1 change could not be sent to Todoist yet. Try again when Todoist can be reached, or discard them in the pending list.");

        // Nothing has changed: Todoist is in use and the rename shows and
        // waits, in memory and in its file.
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        assert!(engine.lane(SourceKind::Todoist).is_shown() && !engine.lane(SourceKind::Notion).is_shown());
        assert_eq!(rig.shown(), ["Call the dentist"]);
        let waiting: Vec<String> = engine.pending_items().into_iter().map(|item| item.label).collect();
        assert_eq!(waiting, ["Rename “Call dentist”"]);
        let file = store_queue(&rig);
        assert_eq!(file.iter().map(|item| (item.word(), item.task_id())).collect::<Vec<_>>(), [("update", "1")]);
        assert!(requests(&rig.notion).is_empty());

        // Todoist answers again: the rename goes first, then the switch.
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!(rig.todoist.open_task("1").unwrap().content, "Call the dentist");
        assert!(!rig.queue(SourceKind::Todoist).exists());
        assert_eq!(engine.active_kind(), SourceKind::Notion);
    });
}

#[test]
fn a_task_ticked_while_a_hide_sends_the_ticks_goes_out_before_the_source_is_hidden() {
    let rig = rig_with("hide-ticked-meanwhile", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion], patient());
    for (id, content) in [("t1", "Todoist task"), ("t2", "Ticked first"), ("t3", "Ticked meanwhile")] {
        rig.todoist.put(fake::task(id, content));
    }
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        engine.complete(app, None, "t2".into()).unwrap();
        // The other is ticked while the first is on its way.
        tick_on_send(&rig, SourceKind::Todoist, &["t3"]);
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());

        // Both went to Todoist, one request each, before it was left.
        let sent = sends(&rig.todoist);
        assert_eq!(sent.iter().map(|changes| closes(changes)).collect::<Vec<_>>(), [["t2"], ["t3"]]);
        assert_eq!(rig.todoist.open_names(), ["Todoist task"]);
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        // Its copy was saved without either.
        let kept = store::load(&rig.cache(SourceKind::Todoist));
        assert_eq!(kept.tasks.keys().collect::<Vec<_>>(), ["t1"]);
    });
}

#[test]
fn ticks_that_keep_coming_while_a_hide_sends_hold_it_back_after_a_few_rounds_and_nothing_changes() {
    let rig = rig_with("hide-ticks-keep-coming", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion], patient());
    for (id, content) in [("t1", "Todoist task"), ("t2", "One"), ("t3", "Two"), ("t4", "Three"), ("t5", "Four")] {
        rig.todoist.put(fake::task(id, content));
    }
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        engine.complete(app, None, "t2".into()).unwrap();
        // Another is ticked under each send.
        tick_on_send(&rig, SourceKind::Todoist, &["t3", "t4", "t5"]);
        let refused = engine.set_source(app, SourceKind::Notion).await.unwrap_err();
        assert_eq!(refused, "1 ticked task could not be sent to Todoist yet. Try again when Todoist can be reached.");

        // What was sent went through. The last one ticked is still ticked,
        // with Undo on offer, and Todoist is still in use.
        let sent = sends(&rig.todoist);
        assert_eq!(sent.iter().map(|changes| closes(changes)).collect::<Vec<_>>(), [["t2"], ["t3"], ["t4"]]);
        assert_eq!(engine.active_kind(), SourceKind::Todoist);
        assert!(engine.lane(SourceKind::Todoist).is_shown() && !engine.lane(SourceKind::Notion).is_shown());
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "t5".into(), undoable: true }]);
        assert_eq!(rig.shown(), ["Todoist task"]);
        assert!(requests(&rig.notion).is_empty());

        // Once nothing more comes, it goes too, and then the switch.
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());
        assert_eq!(closes(&sends(&rig.todoist).concat()), ["t2", "t3", "t4", "t5"]);
        assert_eq!(rig.todoist.open_names(), ["Todoist task"]);
        assert_eq!(engine.active_kind(), SourceKind::Notion);
    });
}

#[test]
fn sending_the_ticked_tasks_at_once_keeps_one_ticked_while_they_were_on_their_way() {
    let rig = connected_with("send-ticks-meanwhile", SourceKind::Todoist, &[("1", "Call dentist"), ("2", "Buy milk"), ("3", "Renew passport")], patient());
    let (engine, app) = (rig.engine(), rig.handle());
    let lane = engine.lane(SourceKind::Todoist);
    run(async {
        engine.complete(app, None, "1".into()).unwrap();
        tick_on_send(&rig, SourceKind::Todoist, &["2"]);
        assert_eq!(lane.send_waiting_closes().await, 0);

        // The one sent is done with. The one ticked meanwhile is still
        // ticked, with Undo on offer, for the next send.
        assert_eq!(closes(&rig.todoist.sent_changes().concat()), ["1"]);
        assert_eq!(engine.bundle().data.closing, [ClosingTask { id: "2".into(), undoable: true }]);
        assert_eq!(rig.shown(), ["Renew passport"]);
        assert!(rig.todoist.open_task("2").is_some());
        // Undo still takes it back, and then nothing more is sent.
        engine.undo_complete(app);
        assert_eq!(rig.shown(), ["Buy milk", "Renew passport"]);
        assert_eq!(lane.send_waiting_closes().await, 0);
        assert_eq!(rig.todoist.sent_changes().len(), 1);
    });
}

#[test]
fn a_hide_with_nothing_happening_meanwhile_sends_what_it_always_sent() {
    let rig = rig_with("hide-ordinary", SourceKind::Todoist, &[SourceKind::Todoist, SourceKind::Notion], patient());
    for (id, content) in [("t1", "Todoist task"), ("t2", "Ticked just now")] {
        rig.todoist.put(fake::task(id, content));
    }
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.cycle(app).await;
        // A change that waits, and a task ticked a moment ago.
        rig.todoist.fail(Op::Apply, ApiError::Network("no connection".into()));
        engine.update(app, edit(json!({ "id": "t1", "content": "Renamed" }))).await.unwrap();
        engine.complete(app, None, "t2".into()).unwrap();
        let before = requests(&rig.todoist).len();
        assert!(engine.set_source(app, SourceKind::Notion).await.unwrap());

        // The queue with a sync, then the ticks on their own: two requests,
        // as 0.19.0 sent them, and nothing else.
        let calls = requests(&rig.todoist)[before..].to_vec();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(matches!(&calls[0], Call::Apply { changes, .. } if kinds_of(changes) == [("update", "t1".to_string())]), "{calls:?}");
        assert!(matches!(&calls[1], Call::Send { changes } if closes(changes) == ["t2"]), "{calls:?}");
        assert_eq!(rig.todoist.open_names(), ["Renamed"]);
        assert!(!rig.queue(SourceKind::Todoist).exists());
        let kept = store::load(&rig.cache(SourceKind::Todoist));
        assert_eq!(kept.tasks.values().map(|task| task.content.as_str()).collect::<Vec<_>>(), ["Renamed"]);
        assert_eq!(engine.active_kind(), SourceKind::Notion);
        let hidden = engine.lane(SourceKind::Todoist).bundle();
        assert!(!engine.lane(SourceKind::Todoist).is_shown());
        assert!(hidden.data.closing.is_empty() && hidden.status.pending == 0 && !hidden.status.has_snapshot);
    });
}

#[test]
fn a_task_ticked_while_another_notion_database_is_put_in_use_goes_to_the_one_in_use_first() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{OnceLock, Weak};

    use crate::notion::client::script::{self, Script};
    use crate::notion::client::{Method, Reply, Transport};
    use crate::source::notion::{DoneMapping, NotionMapping, NotionSource, PropertyRef};
    use crate::source::Fut;

    /// Notion's stand-in, with `probe` called as each request begins.
    struct Probed {
        script: Script,
        probe: Box<dyn Fn(Method, &str) + Send + Sync>,
    }

    impl Transport for Probed {
        fn send<'a>(&'a self, token: &'a str, method: Method, path: &'a str, body: Option<&'a Value>) -> Fut<'a, Result<Reply, ApiError>> {
            (self.probe)(method, path);
            self.script.send(token, method, path, body)
        }
    }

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
    let done_page = |id: &str, name: &str| {
        json!({
            "object": "page", "id": id, "in_trash": false,
            "properties": {
                "Name": { "id": "title", "type": "title", "title": [{ "plain_text": name }] },
                "Due": { "id": "d", "type": "date", "date": null },
                "Done": { "id": "x", "type": "checkbox", "checkbox": true }
            }
        })
    };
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

    // The database in use as each page is changed; and, as the first is,
    // the second is ticked.
    let app_cell: Arc<OnceLock<AppHandle<MockRuntime>>> = Arc::default();
    let notion_cell: Arc<OnceLock<Weak<NotionSource>>> = Arc::default();
    let in_use: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let probe = {
        let (app_cell, notion_cell, in_use, ticked) = (app_cell.clone(), notion_cell.clone(), in_use.clone(), AtomicBool::new(false));
        move |method: Method, path: &str| {
            if method != Method::Patch {
                return;
            }
            let notion = notion_cell.get().and_then(Weak::upgrade);
            let database = notion.and_then(|notion| notion.mapping()).map(|mapping| mapping.data_source_id).unwrap_or_default();
            in_use.lock().unwrap().push((path.to_string(), database));
            if path == "pages/p1" && !ticked.swap(true, Ordering::SeqCst) {
                let app = app_cell.get().unwrap();
                app.state::<SyncEngine>().complete(app, Some(SourceKind::Notion), "p2".into()).unwrap();
            }
        }
    };
    let answers = Script::new()
        .on(Method::Get, "data_sources/ds2", vec![script::ok(schema("ds2"))])
        .on(Method::Patch, "pages/p1", vec![script::ok(done_page("p1", "Page"))])
        .on(Method::Patch, "pages/p2", vec![script::ok(done_page("p2", "Another page"))]);
    let transport = Arc::new(Probed { script: answers, probe: Box::new(probe) });

    let dir = std::env::temp_dir().join(format!("tickpane-engine-{}-notion-ticked-meanwhile", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let cache = dir.join(SourceKind::Notion.cache_file());
    let secrets = Arc::new(MemoryStore::default());
    secrets.put(entry(SourceKind::Notion), NOTION_SECRET);
    let notion = Arc::new(NotionSource::with_transport(Some(mapping("ds1")), transport, script::QUICK));
    notion_cell.set(Arc::downgrade(&notion)).unwrap();
    let sources = Sources::with_notion(Arc::new(FakeSource::new(SourceKind::Todoist, TODOIST_SECRET)), notion.clone());
    let mut copy = Snapshot::default();
    let pages = vec![fake::task("p1", "Page"), fake::task("p2", "Another page")];
    copy.apply(SyncDelta { sync_token: "notion1|full=1".into(), full_sync: true, tasks: pages, ..SyncDelta::default() }, 100);
    store::save(&cache, &copy).unwrap();

    let app = mock_app();
    app.manage(SyncEngine::with_parts(sources, secrets, Arc::new(MemoryStore::default()), true, dir.clone(), &[SourceKind::Notion], SourceKind::Notion, None, patient()));
    app_cell.set(app.handle().clone()).unwrap();
    let (engine, handle) = (app.state::<SyncEngine>(), app.handle());
    run(async {
        engine.complete(handle, None, "p1".into()).unwrap();
        engine.set_notion_mapping(handle, mapping("ds2")).await.unwrap();

        // Both pages were completed in the database they are in, the second
        // ticked while the first was on its way; then the other database was
        // put in use.
        let changed = in_use.lock().unwrap().clone();
        assert_eq!(changed, [("pages/p1".to_string(), "ds1".to_string()), ("pages/p2".to_string(), "ds1".to_string())]);
        assert_eq!(notion.mapping(), Some(mapping("ds2")));
        assert!(engine.bundle().data.closing.is_empty());
        assert!(engine.bundle().data.snapshot.tasks.is_empty());
        assert!(!cache.exists());
    });
    let _ = fs::remove_dir_all(&dir);
}

// ----------------------------------- what the pages hear, from several threads

/// A run of the filter on show beside whatever else goes on, as a cycle or a
/// change makes one. On a thread of its own, so that one that has to wait for
/// its turn holds up no other task.
fn spawn_filter(app: &AppHandle<MockRuntime>) -> thread::JoinHandle<()> {
    let app = app.clone();
    thread::spawn(move || run(app.state::<SyncEngine>().lane(SourceKind::Todoist).fetch_filter(&app)))
}

/// As `until`, for a test that keeps someone waiting meanwhile. That may be a
/// thread of the runtime, and on a PC with few of them its timers, which
/// `until` goes by, would stand still.
fn watch(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("waited in vain for {what}");
}

/// Another filter chosen in the app, on its main thread: done at once,
/// whoever is telling the pages something just then.
fn choose_filter(app: &AppHandle<MockRuntime>, query: &str) {
    let (app, query) = (app.clone(), query.to_string());
    let choosing = thread::spawn(move || app.state::<SyncEngine>().set_filter_query(&app, Some(query)));
    watch("the filter to be chosen", || choosing.is_finished());
    choosing.join().unwrap();
}

/// Whoever sends an event of this name whose payload is `stopped` stays in
/// the middle of sending it: the first of the two says that someone does, and
/// the second lets them go on (as does dropping it, when the test fails).
/// To be called before anything is sent: a listener that comes while an event
/// is being sent is put aside too.
fn stop_at(app: &App<MockRuntime>, name: &str, stopped: impl Fn(&str) -> bool + Send + 'static) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entering, entered) = mpsc::channel();
    let (let_go, wait) = mpsc::channel();
    app.listen_any(name, move |event| {
        if stopped(event.payload()) {
            let _ = entering.send(());
            let _ = wait.recv();
        }
    });
    (entered, let_go)
}

/// What the page has been told of the filter, in order: each time the names
/// of the tasks it found, or why it found none, or "none yet".
fn filters_told(rig: &Rig) -> Vec<String> {
    let words = |event: &Value| match (event["tasks"].as_array(), event["error"].as_str()) {
        (Some(tasks), _) => tasks.iter().filter_map(|task| task["content"].as_str()).collect::<Vec<_>>().join(", "),
        (None, Some(error)) => error.to_string(),
        (None, None) => "none yet".to_string(),
    };
    rig.events(FILTER_EVENT).iter().map(words).collect()
}

#[test]
fn a_filter_request_answered_after_a_later_one_does_not_replace_its_answer() {
    let rig = connected("filter-overtaken", SourceKind::Todoist, &[("1", "Pay the rent today")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.set_filter_query(app, Some("today".into()));
        rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        // It runs again, and this answer is slow to arrive.
        let go_on = rig.todoist.hold(Op::Filter);
        let earlier = spawn_filter(app);
        until("the answer to be on its way", || rig.todoist.holding() == 1).await;
        // Meanwhile a sync brings a task added on the phone, and the filter
        // runs once more, with an answer at once.
        rig.todoist.put(fake::task("2", "Call mum today"));
        engine.cycle(app).await;
        // The answer from before the task was added comes last: out of date.
        go_on.notify_one();
        earlier.join().unwrap();
        assert_eq!(filters_told(&rig), ["none yet", "Pay the rent today", "Pay the rent today, Call mum today"]);
        assert_eq!(engine.bundle().filter.unwrap().tasks.unwrap().len(), 2);
    });
}

#[test]
fn a_filter_request_that_did_not_get_through_shuts_out_no_answer_and_replaces_no_later_one() {
    let rig = connected("filter-failed", SourceKind::Todoist, &[("1", "Pay the rent today")]);
    let (engine, app) = (rig.engine(), rig.handle());
    let offline = || ApiError::Network("no connection".into());
    run(async {
        // The first answer is slow to arrive, and the connection drops under the next request.
        let go_on = rig.todoist.hold(Op::Filter);
        engine.set_filter_query(app, Some("today".into()));
        until("the answer to be on its way", || rig.todoist.holding() == 1).await;
        rig.todoist.fail(Op::Filter, offline());
        spawn_filter(app).join().unwrap();
        // That was no answer, so the first is taken when it comes.
        go_on.notify_one();
        rig.heard("the filter's answer", FILTER_EVENT, |event| event["tasks"].is_array()).await;
        assert_eq!(filters_told(&rig), ["none yet", "Could not reach Todoist: no connection.", "Pay the rent today"]);

        // The other way round: a request fails once a later one has been told that the filter is wrong.
        rig.todoist.fail(Op::Filter, offline());
        let go_on = rig.todoist.hold(Op::Filter);
        let earlier = spawn_filter(app);
        until("the failure to be on its way", || rig.todoist.holding() == 1).await;
        rig.todoist.fail(Op::Filter, ApiError::Rejected { status: 400, message: "Invalid filter".into() });
        spawn_filter(app).join().unwrap();
        go_on.notify_one();
        earlier.join().unwrap();
        assert_eq!(filters_told(&rig)[3..], ["Invalid filter."]);
        assert_eq!(engine.bundle().filter.unwrap().error.as_deref(), Some("Invalid filter."));
    });
}

#[test]
fn a_filter_answer_asked_for_before_a_ticked_task_was_done_does_not_bring_it_back() {
    let rig = connected("filter-ticked", SourceKind::Todoist, &[("1", "Pay the rent today"), ("2", "Call mum today")]);
    let (engine, app) = (rig.engine(), rig.handle());
    run(async {
        engine.set_filter_query(app, Some("today".into()));
        rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        // The filter runs again (after an earlier tick, say), and its answer, with both tasks, is on its way...
        let go_on = rig.todoist.hold(Op::Filter);
        let earlier = spawn_filter(app);
        until("the answer to be on its way", || rig.todoist.holding() == 1).await;
        // ...as one of them is done: it leaves the answer the page has, and
        // the filter runs once more, which takes its time too.
        let go_on_too = rig.todoist.hold(Op::Filter);
        engine.complete(app, None, "1".into()).unwrap();
        until("the filter to run once more", || rig.todoist.holding() == 2).await;
        // The task does not come back for the moment between the two answers.
        go_on.notify_one();
        earlier.join().unwrap();
        assert_eq!(filters_told(&rig), ["none yet", "Pay the rent today, Call mum today", "Call mum today"]);
        assert_eq!(engine.bundle().filter.unwrap().tasks.unwrap().len(), 1);
        go_on_too.notify_one();
    });
}

#[test]
fn a_change_of_the_filter_that_waits_for_its_turn_is_sent_as_it_is_by_then_and_once() {
    let rig = connected("filter-turn", SourceKind::Todoist, &[("1", "Pay the rent today")]);
    let (engine, app) = (rig.engine(), rig.handle());
    let lane = engine.lane(SourceKind::Todoist);
    // Another thread is telling the pages something of the filter just now.
    let turn = lane.emitting_filter.lock().unwrap();
    choose_filter(app, "today");
    // The answer is there before the page has heard that the last one is gone.
    let running = spawn_filter(app);
    watch("the filter's answer", || lane.lock().filter.is_some());
    assert!(filters_told(&rig).is_empty());

    drop(turn);
    running.join().unwrap();
    // Two changes waited; the page is told what they came to. (The choice's
    // own run of the filter comes after it has had its turn.)
    let runs = || rig.todoist.calls().iter().filter(|call| matches!(call, Call::Filter(_))).count();
    run(until("both to have had their turn", || runs() == 2));
    assert_eq!(filters_told(&rig), ["Pay the rent today"]);
}

#[test]
fn a_filter_chosen_while_an_earlier_answer_is_being_sent_has_the_last_word() {
    let rig = rig("filter-chosen-meanwhile", SourceKind::Todoist, &[SourceKind::Todoist]);
    let (engine, app) = (rig.engine(), rig.handle());
    let (entered, let_go) = stop_at(&rig.app, FILTER_EVENT, |payload| payload.contains("Call mum"));
    rig.todoist.put(fake::task("1", "Pay the rent today"));
    rig.todoist.put(fake::task("2", "Plan the week"));
    run(async {
        engine.cycle(app).await;
        engine.set_filter_query(app, Some("today".into()));
        rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()).await;
        // Nothing else may be on its way to the page any more: `stop_at`
        // listens through Tauri, and would not hear the answer beside it.
        rig.heard("the done list to be read", DONE_EVENT, |done| done["ready"] == true).await;
        // Another answer is half way to the page when another filter is chosen.
        rig.todoist.put(fake::task("3", "Call mum today"));
        let sending = spawn_filter(app);
        entered.recv_timeout(Duration::from_secs(30)).expect("the next answer to be sent");
        choose_filter(app, "week");
        // Nothing of it goes past the answer being sent, given the time to
        // (an event is written down once it has been sent, that answer too).
        thread::sleep(Duration::from_millis(50));
        assert_eq!(filters_told(&rig), ["none yet", "Pay the rent today"]);

        let_go.send(()).unwrap();
        sending.join().unwrap();
        rig.heard("the other filter's answer", FILTER_EVENT, |event| event["query"] == "week").await;
        assert_eq!(filters_told(&rig)[2..], ["Pay the rent today, Call mum today", "none yet", "Plan the week"]);
    });
}

#[test]
fn a_filter_answer_that_waits_for_its_turn_as_its_source_is_hidden_is_not_sent() {
    let rig = both_rig("filter-hidden", &[("t1", "Pay the rent today")], &[("n1", "Notion page")], quick());
    let (engine, app) = (rig.engine(), rig.handle());
    let lane = engine.lane(SourceKind::Todoist);
    engine.set_filter_query(app, Some("today".into()));
    run(rig.heard("the filter's answer", FILTER_EVENT, |event| !event.is_null()));

    let turn = lane.emitting_filter.lock().unwrap();
    rig.todoist.put(fake::task("t2", "Call mum today"));
    let running = spawn_filter(app);
    let answers = || lane.lock().filter.as_ref().and_then(|filter| filter.tasks.as_ref()).map(Vec::len);
    watch("the next answer", || answers() == Some(2));
    assert!(run(engine.set_shown(app, vec![SourceKind::Notion], SourceKind::Notion)).unwrap());
    drop(turn);
    running.join().unwrap();
    assert_eq!(filters_told(&rig), ["none yet", "Pay the rent today"]);
    // Shown again, it says that there is none yet, once.
    assert!(run(engine.set_shown(app, BOTH.to_vec(), SourceKind::Notion)).unwrap());
    assert_eq!(filters_told(&rig)[2..], ["none yet"]);
}

#[test]
fn a_status_that_waits_for_its_turn_says_how_things_are_by_then() {
    let rig = connected("status-turn", SourceKind::Todoist, &[("1", "Call dentist")]);
    let (engine, app) = (rig.engine(), rig.handle());
    let lane = engine.lane(SourceKind::Todoist);
    rig.forget_events();
    let turn = lane.emitting_status.lock().unwrap();
    // A sync begins, and is over before the page could be told.
    let telling = {
        let app = app.clone();
        thread::spawn(move || {
            let engine = app.state::<SyncEngine>();
            engine.lock().phase = Phase::Syncing;
            engine.lane(SourceKind::Todoist).emit_status(&app);
        })
    };
    watch("the sync to begin", || lane.lock().phase == Phase::Syncing);
    lane.lock().phase = Phase::Idle;
    drop(turn);
    telling.join().unwrap();
    let phases: Vec<Value> = rig.events(STATUS_EVENT).iter().map(|status| status["phase"].clone()).collect();
    assert_eq!(phases, ["idle"]);
}

#[test]
fn a_done_list_reaches_the_history_at_once_and_in_order_while_another_thread_is_sending_an_event() {
    let rig = shown_rig("done-listener", &BOTH, SourceKind::Todoist, &BOTH, quick());
    let (engine, app) = (rig.engine(), rig.handle());
    // Another thread is in the middle of sending an event, whichever it is:
    // a listener of Tauri's would hear nothing of what is sent meanwhile.
    let (entered, let_go) = stop_at(&rig.app, "another-event", |_| true);
    let sending = {
        let app = app.clone();
        thread::spawn(move || app.emit("another-event", ()).unwrap())
    };
    entered.recv_timeout(Duration::from_secs(5)).expect("the other event to be sent");

    // The history, as far as the engine sees it (`History::start`).
    let taken: Arc<Mutex<Vec<(SourceKind, Vec<String>)>>> = Arc::default();
    {
        let taken = taken.clone();
        engine.on_done_today(move |list| taken.lock().unwrap().push((list.source_kind, list.items.iter().map(|each| each.id.clone()).collect())));
    }
    let now = now_ms();
    for (kind, id, at) in [(SourceKind::Todoist, "a", now - 3_000), (SourceKind::Notion, "n", now - 2_000), (SourceKind::Todoist, "b", now - 1_000)] {
        let lane = engine.lane(kind);
        lane.lock().snapshot.record_close(fake::task(id, "Done here"), at);
        lane.publish_done(app);
        // Handed over by the time it has been sent, with nothing to wait for.
        assert!(taken.lock().unwrap().last().is_some_and(|(source, ids)| *source == kind && ids[0] == id), "{id}");
    }
    let ids: Vec<String> = taken.lock().unwrap().iter().map(|(_, ids)| ids.join(" ")).collect();
    assert_eq!(ids, ["a", "n", "b a"]);

    let_go.send(()).unwrap();
    sending.join().unwrap();
}
