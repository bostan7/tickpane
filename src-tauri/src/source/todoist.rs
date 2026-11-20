//! Todoist as a source: the trait over `todoist::Client`, sending exactly the
//! requests the widget has always sent. A change goes out as the Sync command
//! it always was, with the change's id as the command's `uuid`.
//!
//! No change is made twice, however often the queue of changes waiting to be
//! sent (`sync::queue`) tries one again: Todoist does not carry out a command
//! whose `uuid` it has already seen, and a quick add carries its key as the
//! `X-Request-Id` header, which Todoist applies only once. So nothing needs to
//! be looked for after an add whose answer was lost: `find_added` keeps the
//! trait's answer, none, and the add is simply sent again with the same key.

use super::model::{ApiError, CompletedTask, Refusals, SyncDelta, Task, FULL_SYNC_TOKEN};
use super::{Capabilities, Change, Descriptions, Fut, NewTask, Source, SourceKind};
use crate::todoist::{self, Client, Command};

pub struct TodoistSource {
    client: Client,
}

impl TodoistSource {
    pub fn new() -> Result<TodoistSource, String> {
        Ok(TodoistSource { client: Client::new()? })
    }
}

/// Todoist does everything the widget knows how to show.
pub fn capabilities() -> Capabilities {
    Capabilities {
        projects: true,
        labels: true,
        priorities: true,
        times_of_day: true,
        repeating: true,
        subtasks: true,
        descriptions: Descriptions::Inline,
        natural_language_add: true,
        completed_today: true,
        filters: true,
        // The pages edit no description for Todoist, so nothing it is sent changes.
        edit_descriptions: false,
        choose_project_on_add: false,
        move_tasks: true,
    }
}

fn commands(changes: &[Change]) -> Vec<Command> {
    changes.iter().map(Command::from).collect()
}

impl Source for TodoistSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Todoist
    }

    fn capabilities(&self) -> Capabilities {
        capabilities()
    }

    /// A full sync: accepted means the token works, and the answer is everything.
    fn check<'a>(&'a self, secret: &'a str) -> Fut<'a, Result<Option<SyncDelta>, ApiError>> {
        Box::pin(async move { self.client.sync(secret, FULL_SYNC_TOKEN).await.map(Some) })
    }

    fn sync<'a>(&'a self, secret: &'a str, cursor: &'a str) -> Fut<'a, Result<SyncDelta, ApiError>> {
        Box::pin(self.client.sync(secret, cursor))
    }

    fn apply<'a>(&'a self, secret: &'a str, cursor: &'a str, changes: &'a [Change]) -> Fut<'a, Result<(SyncDelta, Refusals), ApiError>> {
        Box::pin(async move { self.client.sync_with(secret, cursor, &commands(changes)).await })
    }

    fn send<'a>(&'a self, secret: &'a str, changes: &'a [Change]) -> Fut<'a, Result<Refusals, ApiError>> {
        Box::pin(async move { self.client.send(secret, &commands(changes)).await })
    }

    /// Todoist's Quick Add reads the date, project, priority and labels out of
    /// the text, so a date or project given apart is left aside.
    fn add<'a>(&'a self, secret: &'a str, task: NewTask, key: &'a str) -> Fut<'a, Result<Option<Task>, ApiError>> {
        Box::pin(async move { self.client.quick_add(secret, &task.text, key).await })
    }

    fn filter<'a>(&'a self, secret: &'a str, query: &'a str) -> Fut<'a, Result<Vec<Task>, ApiError>> {
        Box::pin(self.client.tasks_by_filter(secret, query))
    }

    fn completed_between<'a>(&'a self, secret: &'a str, since_ms: u64, until_ms: u64) -> Fut<'a, Result<Vec<CompletedTask>, ApiError>> {
        Box::pin(self.client.completed_between(secret, since_ms, until_ms))
    }

    /// Descriptions come with the tasks; there is nothing to ask for.
    fn description<'a>(&'a self, _secret: &'a str, _task_id: &'a str) -> Fut<'a, Result<Option<String>, ApiError>> {
        Box::pin(async { Ok(None) })
    }

    fn app_scheme(&self) -> Option<&'static str> {
        Some(todoist::APP_SCHEME)
    }

    fn task_link(&self, task_id: &str, app_installed: bool) -> Result<String, String> {
        todoist::task_link(task_id, app_installed)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::source::model::DueInput;
    use crate::source::{MockAddresses, SourceKind};

    fn sent(change: &Change) -> Value {
        serde_json::to_value(Command::from(change)).unwrap()
    }

    #[test]
    fn each_change_becomes_the_command_todoist_has_always_been_sent() {
        let close = Change::close("t1");
        assert_eq!(sent(&close), json!({ "type": "item_close", "uuid": close.id(), "args": { "id": "t1" } }));

        let rename = Change::update("t1", Some("New name"), None, None, None).unwrap();
        assert_eq!(sent(&rename), json!({ "type": "item_update", "uuid": rename.id(), "args": { "id": "t1", "content": "New name" } }));
        // Todoist stores 4 for what the apps call P1, and takes nothing above it.
        let urgent = Change::update("t1", None, None, Some(9), None).unwrap();
        assert_eq!(sent(&urgent)["args"], json!({ "id": "t1", "priority": 4 }));
        let day: DueInput = serde_json::from_value(json!({ "date": "2026-11-12" })).unwrap();
        let all = Change::update("t1", Some("Call"), None, Some(2), Some(Some(&day))).unwrap();
        assert_eq!(sent(&all)["args"], json!({ "id": "t1", "content": "Call", "priority": 2, "due": { "date": "2026-11-12" } }));
        let cleared = Change::update("t1", None, None, None, Some(None)).unwrap();
        assert_eq!(sent(&cleared)["args"], json!({ "id": "t1", "due": null }));

        let moved = Change::move_to_project("t1", "p2");
        assert_eq!(sent(&moved), json!({ "type": "item_move", "uuid": moved.id(), "args": { "id": "t1", "project_id": "p2" } }));

        let back = Change::uncomplete("t1");
        assert_eq!(sent(&back), json!({ "type": "item_uncomplete", "uuid": back.id(), "args": { "id": "t1" } }));

        let repeating: DueInput = serde_json::from_value(json!({
            "date": "2026-11-11T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true
        }))
        .unwrap();
        let undo = Change::uncomplete_occurrence("t3", &repeating);
        assert_eq!(
            sent(&undo),
            json!({
                "type": "item_update_date_complete", "uuid": undo.id(),
                "args": {
                    "id": "t3", "is_forward": false,
                    "due": { "date": "2026-11-11T08:00:00Z", "timezone": "Europe/Madrid", "string": "every day at 9", "lang": "en", "is_recurring": true }
                }
            })
        );
    }

    #[test]
    fn an_item_update_names_the_description_only_when_one_is_given() {
        // Without one, the very bytes every earlier version sent.
        let rename = Change::update("t1", Some("Call"), None, Some(2), None).unwrap();
        assert_eq!(
            serde_json::to_string(&Command::from(&rename)).unwrap(),
            format!(r#"{{"type":"item_update","uuid":"{}","args":{{"content":"Call","id":"t1","priority":2}}}}"#, rename.id())
        );
        // With one, which no page sends for Todoist today, beside the rest.
        let described = Change::update("t1", None, Some("Ask about the bill"), None, None).unwrap();
        assert_eq!(
            serde_json::to_string(&Command::from(&described)).unwrap(),
            format!(r#"{{"type":"item_update","uuid":"{}","args":{{"description":"Ask about the bill","id":"t1"}}}}"#, described.id())
        );
        let emptied = Change::update("t1", None, Some(""), None, None).unwrap();
        assert_eq!(sent(&emptied)["args"], json!({ "id": "t1", "description": "" }));
    }

    #[test]
    fn a_retried_change_goes_out_under_the_same_uuid() {
        let close = Change::close("t1");
        let first = commands(std::slice::from_ref(&close));
        let again = commands(std::slice::from_ref(&close));
        assert_eq!(first, again);
        assert_eq!(first[0].id(), close.id());
    }

    #[test]
    fn todoist_can_do_everything_and_opens_in_its_own_app() {
        let all = capabilities();
        assert!(all.projects && all.labels && all.priorities && all.times_of_day && all.repeating && all.subtasks);
        assert!(all.natural_language_add && all.completed_today && all.filters);
        assert_eq!(all.descriptions, Descriptions::Inline);
        let source = TodoistSource { client: Client::with_base(Err("no requests in this test".into())).unwrap() };
        assert_eq!(source.kind(), SourceKind::Todoist);
        assert_eq!(source.app_scheme(), Some("todoist"));
        assert_eq!(source.task_link("6X7rM8997g3RQmvh", true).unwrap(), "todoist://task?id=6X7rM8997g3RQmvh");
    }

    /// Adds `task` against a one-shot local server and returns what it received: request line and body.
    fn quick_add_as_sent(task: NewTask) -> (String, String) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut received = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let read = stream.read(&mut chunk).unwrap();
                received.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&received).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text[..split].lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if received.len() >= split + 4 + length || read == 0 {
                        break;
                    }
                } else if read == 0 {
                    break;
                }
            }
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}").unwrap();
            let text = String::from_utf8_lossy(&received).to_string();
            let (head, body) = text.split_once("\r\n\r\n").unwrap();
            (head.lines().next().unwrap().to_string(), body.to_string())
        });
        let source = TodoistSource { client: Client::with_base(Ok(base)).unwrap() };
        let _ = tauri::async_runtime::block_on(source.add("a-token", task, "key-1"));
        server.join().unwrap()
    }

    #[test]
    fn a_priority_and_labels_do_not_change_what_todoist_quick_add_is_sent() {
        let plain = quick_add_as_sent(NewTask { text: "Buy milk tomorrow p1 @home".into(), ..NewTask::default() });
        assert_eq!(plain.0, "POST /api/v1/tasks/quick HTTP/1.1");
        assert_eq!(plain.1, r#"{"text":"Buy milk tomorrow p1 @home"}"#);
        let rich = quick_add_as_sent(NewTask { text: "Buy milk tomorrow p1 @home".into(), priority: Some(4), labels: vec!["home".into(), "errand".into()], ..NewTask::default() });
        assert_eq!(rich, plain);
    }

    #[test]
    fn with_only_a_notion_stand_in_todoist_is_never_asked() {
        // A test run that set only TICKPANE_NOTION_API_BASE.
        let addresses = MockAddresses { todoist: None, notion: Some("http://127.0.0.1:8788".into()), google: None, microsoft: None };
        let source = TodoistSource { client: Client::with_base(addresses.base(SourceKind::Todoist, "https://api.todoist.com")).unwrap() };
        let answer = tauri::async_runtime::block_on(source.sync("a-token", FULL_SYNC_TOKEN));
        match answer {
            Err(ApiError::Network(reason)) => assert_eq!(reason, "this test run has no mock address for Todoist"),
            other => panic!("expected no request at all, got {other:?}"),
        }
        let added = tauri::async_runtime::block_on(source.add("a-token", NewTask { text: "x".into(), due: None, project_id: None, ..NewTask::default() }, "key-1"));
        assert!(matches!(added, Err(ApiError::Network(_))));
        // Nothing to look for after a lost answer: the key keeps the add from being made twice.
        let task = NewTask { text: "x".into(), due: None, project_id: None, ..NewTask::default() };
        let found = tauri::async_runtime::block_on(source.find_added("a-token", &task, 0, &std::collections::HashSet::new()));
        assert!(matches!(found, Ok(None)));
        let completed = tauri::async_runtime::block_on(source.completed_between("a-token", 0, 1));
        assert!(matches!(completed, Err(ApiError::Network(_))));
    }
}
