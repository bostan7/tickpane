//! The last known state of the account: the open tasks and what is needed to
//! show them. The source stays the source of truth; this is only a copy, held
//! in memory and mirrored to a cache file (one per source) so the widget has
//! something to show while offline and right after it starts.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::source::model::{Label, Project, SavedFilter, Section, SyncDelta, Task, FULL_SYNC_TOKEN};

/// 2: due dates carry their language. Later fields are optional, so a cache
/// from before them reads as it is, and an older version reads a newer one.
const CACHE_VERSION: u32 = 2;
/// How long the tasks completed from this widget are remembered: long enough
/// for "done today" in any time zone, and for taking one back.
const CLOSED_HERE_KEPT_MS: u64 = 48 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    /// Token for the next incremental sync; empty before the first sync.
    pub sync_token: String,
    pub tasks: HashMap<String, Task>,
    pub projects: HashMap<String, Project>,
    pub sections: HashMap<String, Section>,
    pub labels: HashMap<String, Label>,
    pub filters: HashMap<String, SavedFilter>,
    /// When the last successful sync finished, in Unix milliseconds.
    pub synced_at: Option<u64>,
    /// Tasks completed from this widget in the last two days, oldest first.
    pub closed_here: Vec<ClosedHere>,
}

/// A task completed from this widget, as it was just before. For the list of
/// what was done today when Todoist's own list cannot be read, and to take a
/// repeating task back to the date that was done, which only this knows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClosedHere {
    pub task: Task,
    /// When Todoist confirmed it, in Unix milliseconds by this PC's clock.
    pub at: u64,
}

/// The snapshot as plain lists, for the page.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DataView {
    pub tasks: Vec<Task>,
    pub projects: Vec<Project>,
    pub sections: Vec<Section>,
    pub labels: Vec<Label>,
    pub filters: Vec<SavedFilter>,
}

impl Snapshot {
    pub fn next_sync_token(&self) -> &str {
        if self.sync_token.is_empty() {
            FULL_SYNC_TOKEN
        } else {
            &self.sync_token
        }
    }

    /// True once at least one sync has succeeded, so there is something real to show.
    pub fn is_loaded(&self) -> bool {
        self.synced_at.is_some()
    }

    /// Folds a sync response in. Returns whether anything the page shows
    /// changed. The time of the last sync moves only for a response that read
    /// from the source, not for one that only answers changes.
    pub fn apply(&mut self, delta: SyncDelta, now_ms: u64) -> bool {
        let read = !delta.writes_only;
        let mut changed = false;
        if delta.full_sync {
            changed = self.is_loaded() || !delta.tasks.is_empty();
            self.tasks.clear();
            self.projects.clear();
            self.sections.clear();
            self.labels.clear();
            self.filters.clear();
        }

        // Only open tasks are kept: a completed or deleted one simply leaves.
        for task in delta.tasks {
            let gone = task.checked || task.is_deleted;
            changed |= merge(&mut self.tasks, task.id.clone(), task, gone);
        }
        for project in delta.projects {
            let gone = project.is_deleted || project.is_archived;
            changed |= merge(&mut self.projects, project.id.clone(), project, gone);
        }
        for section in delta.sections {
            let gone = section.is_deleted || section.is_archived;
            changed |= merge(&mut self.sections, section.id.clone(), section, gone);
        }
        for label in delta.labels {
            let gone = label.is_deleted;
            changed |= merge(&mut self.labels, label.id.clone(), label, gone);
        }
        for filter in delta.filters {
            let gone = filter.is_deleted;
            changed |= merge(&mut self.filters, filter.id.clone(), filter, gone);
        }

        self.sync_token = delta.sync_token;
        if read {
            self.synced_at = Some(now_ms);
        }
        changed
    }

    /// Ids of the subtasks under a task, at any depth.
    pub fn descendants(&self, id: &str) -> Vec<String> {
        descendants_in(&self.tasks, id)
    }

    /// Remembers a task completed from this widget, as it was before, and
    /// forgets those completed more than two days ago.
    pub fn record_close(&mut self, task: Task, at: u64) {
        self.closed_here.retain(|each| at.saturating_sub(each.at) < CLOSED_HERE_KEPT_MS);
        self.closed_here.push(ClosedHere { task, at });
    }

    /// Takes out a task and its subtasks, which is what completing a task does
    /// in Todoist. Returns whether anything was removed.
    pub fn remove_tree(&mut self, id: &str) -> bool {
        let mut removed = false;
        for subtask in self.descendants(id) {
            removed |= self.tasks.remove(&subtask).is_some();
        }
        removed | self.tasks.remove(id).is_some()
    }

    /// The projects alone, in their order, as `view` lists them.
    pub fn projects_in_order(&self) -> Vec<Project> {
        let mut projects: Vec<Project> = self.projects.values().cloned().collect();
        projects.sort_by(|a, b| (a.child_order, &a.id).cmp(&(b.child_order, &b.id)));
        projects
    }

    pub fn view(&self) -> DataView {
        self.view_over(&self.tasks)
    }

    /// The same, with `tasks` in place of the snapshot's own: the snapshot
    /// with the changes still waiting to be sent laid over it (`sync::queue`).
    pub fn view_over(&self, tasks: &HashMap<String, Task>) -> DataView {
        let mut view = DataView {
            tasks: tasks.values().cloned().collect(),
            projects: self.projects_in_order(),
            sections: self.sections.values().cloned().collect(),
            labels: self.labels.values().cloned().collect(),
            filters: self.filters.values().cloned().collect(),
        };
        // The page does its own sorting; a stable order here just keeps payloads comparable.
        view.tasks.sort_by(|a, b| (a.child_order, &a.id).cmp(&(b.child_order, &b.id)));
        view.sections.sort_by(|a, b| (a.section_order, &a.id).cmp(&(b.section_order, &b.id)));
        view.labels.sort_by(|a, b| a.name.cmp(&b.name));
        view.filters.sort_by(|a, b| (a.item_order, &a.id).cmp(&(b.item_order, &b.id)));
        view
    }
}

/// Ids of the subtasks under a task among `tasks`, at any depth.
pub fn descendants_in(tasks: &HashMap<String, Task>, id: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut parents = vec![id.to_string()];
    while let Some(parent) = parents.pop() {
        for task in tasks.values() {
            if task.parent_id.as_deref() == Some(parent.as_str()) && !found.contains(&task.id) {
                found.push(task.id.clone());
                parents.push(task.id.clone());
            }
        }
    }
    found
}

/// Inserts, replaces or removes one object. Returns whether the map changed.
fn merge<T: PartialEq>(map: &mut HashMap<String, T>, id: String, value: T, gone: bool) -> bool {
    if gone {
        return map.remove(&id).is_some();
    }
    match map.get(&id) {
        Some(existing) if *existing == value => false,
        _ => {
            map.insert(id, value);
            true
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    snapshot: Snapshot,
}

/// Reads the cache; anything missing, unreadable or from another version gives an empty snapshot.
pub fn load(path: &Path) -> Snapshot {
    let Ok(text) = fs::read_to_string(path) else {
        return Snapshot::default();
    };
    match serde_json::from_str::<CacheFile>(&text) {
        Ok(cache) if cache.version == CACHE_VERSION => cache.snapshot,
        Ok(_) => Snapshot::default(),
        Err(error) => {
            eprintln!("cache: ignoring unreadable {}: {error}", path.display());
            Snapshot::default()
        }
    }
}

pub fn save(path: &Path, snapshot: &Snapshot) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let cache = CacheFile { version: CACHE_VERSION, snapshot: snapshot.clone() };
    let text = serde_json::to_string(&cache).map_err(io::Error::other)?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// Deletes the cache, for when the account is disconnected. A cache that is
/// not there counts as deleted.
pub fn forget(path: &Path) -> io::Result<()> {
    // A half-written copy would hold the same tasks.
    let _ = fs::remove_file(path.with_extension("json.tmp"));
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_cache_is_gone_and_forgetting_twice_is_fine() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(SyncDelta { sync_token: "t1".into(), full_sync: true, ..SyncDelta::default() }, 100);
        let path = std::env::temp_dir().join(format!("tickpane-forget-test-{}.json", std::process::id()));
        save(&path, &snapshot).unwrap();
        fs::write(path.with_extension("json.tmp"), "half a file").unwrap();

        forget(&path).unwrap();
        assert!(!path.exists());
        assert!(!path.with_extension("json.tmp").exists());
        assert!(!load(&path).is_loaded());
        forget(&path).unwrap();
    }

    fn task(id: &str, content: &str) -> Task {
        serde_json::from_value(serde_json::json!({ "id": id, "content": content, "project_id": "p1" })).unwrap()
    }

    fn project(id: &str, archived: bool) -> Project {
        serde_json::from_value(serde_json::json!({ "id": id, "name": "Home", "is_archived": archived })).unwrap()
    }

    fn full(tasks: Vec<Task>) -> SyncDelta {
        SyncDelta { sync_token: "t1".into(), full_sync: true, tasks, ..SyncDelta::default() }
    }

    fn incremental(tasks: Vec<Task>) -> SyncDelta {
        SyncDelta { sync_token: "t2".into(), full_sync: false, tasks, ..SyncDelta::default() }
    }

    #[test]
    fn a_full_sync_replaces_everything() {
        let mut snapshot = Snapshot::default();
        assert_eq!(snapshot.next_sync_token(), FULL_SYNC_TOKEN);
        assert!(snapshot.apply(full(vec![task("1", "a"), task("2", "b")]), 100));
        assert!(snapshot.apply(full(vec![task("3", "c")]), 200));
        assert_eq!(snapshot.tasks.keys().collect::<Vec<_>>(), ["3"]);
        assert_eq!(snapshot.next_sync_token(), "t1");
        assert_eq!(snapshot.synced_at, Some(200));
    }

    #[test]
    fn an_incremental_sync_adds_and_updates() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a")]), 100);
        assert!(snapshot.apply(incremental(vec![task("1", "renamed"), task("2", "new")]), 200));
        assert_eq!(snapshot.tasks["1"].content, "renamed");
        assert_eq!(snapshot.tasks.len(), 2);
        assert_eq!(snapshot.next_sync_token(), "t2");
    }

    #[test]
    fn completed_and_deleted_tasks_leave() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a"), task("2", "b")]), 100);
        let mut done = task("1", "a");
        done.checked = true;
        let mut deleted = task("2", "b");
        deleted.is_deleted = true;
        assert!(snapshot.apply(incremental(vec![done, deleted]), 200));
        assert!(snapshot.tasks.is_empty());
    }

    #[test]
    fn removing_a_task_takes_its_subtasks_along() {
        let child = |id: &str, parent: &str| -> Task {
            serde_json::from_value(serde_json::json!({ "id": id, "content": id, "project_id": "p1", "parent_id": parent })).unwrap()
        };
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "parent"), child("2", "1"), child("3", "2"), task("4", "other")]), 100);
        let mut below = snapshot.descendants("1");
        below.sort();
        assert_eq!(below, ["2", "3"]);
        assert!(snapshot.remove_tree("1"));
        assert_eq!(snapshot.tasks.keys().collect::<Vec<_>>(), ["4"]);
        assert!(!snapshot.remove_tree("1"));
    }

    #[test]
    fn archived_projects_leave() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(SyncDelta { sync_token: "t1".into(), full_sync: true, projects: vec![project("p1", false)], ..SyncDelta::default() }, 100);
        assert_eq!(snapshot.projects.len(), 1);
        snapshot.apply(SyncDelta { sync_token: "t2".into(), projects: vec![project("p1", true)], ..SyncDelta::default() }, 200);
        assert!(snapshot.projects.is_empty());
    }

    #[test]
    fn an_empty_or_identical_sync_reports_no_change_but_still_counts_as_synced() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a")]), 100);
        assert!(!snapshot.apply(incremental(vec![]), 200));
        assert!(!snapshot.apply(incremental(vec![task("1", "a")]), 300));
        assert_eq!(snapshot.synced_at, Some(300));
    }

    #[test]
    fn the_answers_to_changes_alone_do_not_count_as_a_sync() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a")]), 100);
        let answers = SyncDelta { sync_token: "t1".into(), tasks: vec![task("1", "renamed")], writes_only: true, ..SyncDelta::default() };
        assert!(snapshot.apply(answers, 200));
        assert_eq!(snapshot.tasks["1"].content, "renamed");
        // Still the time of the last read.
        assert_eq!(snapshot.synced_at, Some(100));
        assert_eq!(snapshot.next_sync_token(), "t1");
        // A read moves it on.
        snapshot.apply(incremental(vec![]), 300);
        assert_eq!(snapshot.synced_at, Some(300));
    }

    #[test]
    fn completions_from_the_widget_are_kept_for_two_days_and_survive_a_full_sync() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a")]), 100);
        let day = 24 * 60 * 60 * 1000;
        snapshot.record_close(task("1", "old"), 1_000);
        snapshot.record_close(task("2", "yesterday"), 1_000 + day);
        snapshot.record_close(task("3", "now"), 1_000 + 2 * day);
        let kept: Vec<&str> = snapshot.closed_here.iter().map(|each| each.task.id.as_str()).collect();
        assert_eq!(kept, ["2", "3"]);
        // A full sync replaces what Todoist holds; what was done here is this widget's own.
        snapshot.apply(full(vec![]), 200);
        assert_eq!(snapshot.closed_here.len(), 2);
    }

    #[test]
    fn a_cache_from_before_done_today_still_loads() {
        // What milestone 7 wrote: no `closed_here`.
        let path = std::env::temp_dir().join(format!("tickpane-cache-m7-{}.json", std::process::id()));
        fs::write(&path, r#"{"version":2,"snapshot":{"sync_token":"t1","tasks":{},"synced_at":100}}"#).unwrap();
        let loaded = load(&path);
        let _ = fs::remove_file(&path);
        assert!(loaded.is_loaded());
        assert!(loaded.closed_here.is_empty());
    }

    #[test]
    fn the_cache_file_round_trips() {
        let mut snapshot = Snapshot::default();
        snapshot.apply(full(vec![task("1", "a")]), 100);
        let path = std::env::temp_dir().join(format!("tickpane-cache-test-{}.json", std::process::id()));
        save(&path, &snapshot).unwrap();
        let loaded = load(&path);
        let _ = fs::remove_file(&path);
        assert_eq!(loaded.tasks, snapshot.tasks);
        assert_eq!(loaded.sync_token, "t1");
        assert_eq!(loaded.synced_at, Some(100));
    }
}
