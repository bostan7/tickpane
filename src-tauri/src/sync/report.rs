//! The engine's part of the diagnostics report: the sources shown, and for
//! each how the last syncs went and what waits in its queue, as numbers and
//! words only. Never a task's name, a project's name, an error's text or a
//! secret: errors are told apart by kind, from the sentence the queue kept.

use serde_json::{json, Value};

use super::queue::{PendingKind, Queued};
use super::{now_ms, Inner, SyncEngine};

impl SyncEngine {
    /// Facts about the engine for `report::diagnostics_report`, as JSON:
    /// `shown` and `default` (source names), and `lanes`, one object per
    /// shown source with what the report said of the one source before.
    pub fn diagnostics(&self) -> Value {
        let infos = self.source_infos();
        let now = now_ms();
        let lanes: Vec<Value> = self
            .shown()
            .into_iter()
            .map(|kind| {
                let (capabilities, setup_info) = infos
                    .iter()
                    .find(|info| info.kind == kind)
                    .map(|info| (serde_json::to_value(&info.capabilities).unwrap_or(Value::Null), info.setup.is_some()))
                    .unwrap_or((Value::Null, false));
                build(&self.lane(kind).lock(), capabilities, setup_info, now)
            })
            .collect();
        let shown: Vec<&str> = self.shown().into_iter().map(|kind| kind.name()).collect();
        json!({ "shown": shown, "default": self.default_kind().name(), "lanes": lanes })
    }
}

fn build(inner: &Inner, capabilities: Value, setup_info: bool, now: u64) -> Value {
    json!({
        "source": inner.source.name(),
        "capabilities": capabilities,
        "sync": {
            "auth": word(&inner.auth),
            "phase": word(&inner.phase),
            "syncedMinutesAgo": inner.snapshot.synced_at.map(|at| now.saturating_sub(at) / 60_000),
            "failures": inner.failures,
            "setupNeeded": inner.setup.is_some() || setup_info,
            "hasSnapshot": inner.snapshot.is_loaded(),
            "tasks": inner.snapshot.tasks.len(),
            "errorKind": inner.error.as_deref().map(error_kind_of),
        },
        "queue": queue_report(&inner.queue, inner.queue_blocked, now),
    })
}

/// Counts by kind, the oldest change's age, the most attempts and which kinds of error.
pub(super) fn queue_report(queue: &[Queued], blocked: bool, now: u64) -> Value {
    let mut by_kind = serde_json::Map::new();
    for kind in [PendingKind::Close, PendingKind::Edit, PendingKind::Move, PendingKind::Add, PendingKind::Restore] {
        let count = queue.iter().filter(|item| item.kind() == kind).count();
        if count > 0 {
            by_kind.insert(kind_word(kind).to_string(), json!(count));
        }
    }
    let mut errors: Vec<&'static str> = queue.iter().filter_map(|item| item.last_error.as_deref()).map(error_kind_of).collect();
    errors.sort_unstable();
    errors.dedup();
    json!({
        "count": queue.len(),
        "byKind": by_kind,
        "oldestMinutes": queue.iter().map(|item| item.made_at).min().map(|at| now.saturating_sub(at) / 60_000),
        "highestAttempts": queue.iter().map(|item| item.attempts).max().unwrap_or(0),
        "uncertain": queue.iter().filter(|item| item.uncertain).count(),
        "errorKinds": errors,
        "waitingForSync": blocked,
    })
}

fn kind_word(kind: PendingKind) -> &'static str {
    match kind {
        PendingKind::Close => "close",
        PendingKind::Edit => "edit",
        PendingKind::Move => "move",
        PendingKind::Add => "add",
        PendingKind::Restore => "restore",
    }
}

/// The kind of an error from the sentence that was kept for it (see
/// `ApiError::describe`); anything not recognised is "other", never its text.
fn error_kind_of(sentence: &str) -> &'static str {
    let text = sentence.to_lowercase();
    if text.contains("could not reach") || text.contains("no connection") {
        "network"
    } else if text.contains("limiting requests") {
        "rate-limited"
    } else if text.contains("did not accept") || text.contains("sign in with google again") || text.contains("signed out") {
        "unauthorized"
    } else if text.contains("refused the request") {
        "rejected"
    } else if text.contains("had a problem") {
        "server"
    } else {
        "other"
    }
}

/// `Auth` and `Phase` as the lower-case word they serialize to.
fn word<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|value| value.as_str().map(str::to_string)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::model::Task;
    use crate::source::SourceKind;
    use crate::store::Snapshot;
    use crate::sync::queue::Queued;
    use crate::source::{Change, ChangeKind, NewTask};

    fn close(id: &str, task: &str, made_at: u64) -> Queued {
        Queued::change(Change { id: id.into(), kind: ChangeKind::Close { task_id: task.into() } }, None, None, made_at)
    }

    #[test]
    fn the_queue_is_counted_by_kind_and_never_named() {
        let mut first = close("c1", "t1", 1_000_000);
        first.failed("Could not reach Todoist: Buy milk at Secret Street failed".into(), 1_000_001);
        first.failed("Could not reach Todoist: x".into(), 1_000_002);
        let mut add = Queued::add("1c2b4a6e-0000-4a5b-9c8d-123456789abc", NewTask { text: "Call Secret Person".into(), due: None, project_id: None, ..NewTask::default() }, 2_000_000);
        add.uncertain = true;
        add.failed("Todoist had a problem: boom".into(), 2_000_001);
        let value = queue_report(&[first, add, close("c2", "t2", 3_000_000)], true, 4_000_000);
        assert_eq!(value["count"], 3);
        assert_eq!(value["byKind"], json!({ "close": 2, "add": 1 }));
        assert_eq!(value["oldestMinutes"], 50);
        assert_eq!(value["highestAttempts"], 2);
        assert_eq!(value["uncertain"], 1);
        assert_eq!(value["errorKinds"], json!(["network", "server"]));
        let text = value.to_string();
        for private in ["Buy milk", "Secret", "Call", "boom"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }

    #[test]
    fn an_empty_queue_has_nothing_to_say() {
        let value = queue_report(&[], false, 10);
        assert_eq!(value["count"], 0);
        assert_eq!(value["oldestMinutes"], Value::Null);
        assert_eq!(value["highestAttempts"], 0);
        assert_eq!(value["errorKinds"], json!([]));
    }

    #[test]
    fn errors_are_told_apart_by_kind() {
        assert_eq!(error_kind_of("Could not reach Notion: timed out"), "network");
        assert_eq!(error_kind_of("Todoist is limiting requests; trying again shortly."), "rate-limited");
        assert_eq!(error_kind_of("Todoist did not accept the API token."), "unauthorized");
        assert_eq!(error_kind_of("Todoist refused the request (400): Buy milk is invalid"), "rejected");
        assert_eq!(error_kind_of("Something with a name in it"), "other");
    }

    #[test]
    fn the_engine_part_holds_no_name_or_secret() {
        let mut snapshot = Snapshot::default();
        let task: Task = serde_json::from_value(json!({ "id": "t1", "content": "Buy milk for Secret Person", "project_id": "p1", "child_order": 1 })).unwrap();
        snapshot.tasks.insert("t1".into(), task);
        // Shaped like a Todoist token (40 hex digits), made here so that no such string is in the source.
        let made_up = "0123456789abcdef".repeat(3);
        let token = &made_up[..40];
        let mut inner = Inner::new(Some(token.into()), snapshot, Some("today & @Secret Label".into()));
        inner.source = SourceKind::Notion;
        inner.error = Some("Could not reach Notion: Buy milk for Secret Person".into());
        inner.queue = vec![close("c1", "t1", 1)];
        let value = build(&inner, json!({ "projects": true }), false, 600_000);
        let text = value.to_string();
        assert_eq!(value["source"], "Notion");
        assert_eq!(value["sync"]["auth"], "ok");
        assert_eq!(value["sync"]["phase"], "idle");
        assert_eq!(value["sync"]["tasks"], 1);
        assert_eq!(value["sync"]["errorKind"], "network");
        for private in ["Secret", "Buy milk", token] {
            assert!(!text.contains(private), "{private} in {text}");
        }
    }
}
