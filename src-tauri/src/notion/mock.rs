//! The Notion source end to end against the mock (`tools/mock-notion.mjs`).
//! Ignored by default, so that `cargo test` stays offline. To run it:
//!
//! ```text
//! node tools/mock-notion.mjs 8788
//! TICKPANE_NOTION_API_BASE=http://127.0.0.1:8788 cargo test --offline -- --ignored notion_mock
//! ```
//!
//! It refuses any address but this PC's own: it never reaches Notion.
//!
//! `notion_mock_lost_add` does the same for an add whose answer is lost and
//! the search for the page it made (`find_added`), and for Notion that cannot
//! be reached at all. Both reset the mock and count its requests, so to run
//! them together add `--test-threads=1`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::client::{Http, Pace};
use super::dates::{self, Wall};
use super::pages::added_since;
use crate::source::model::{civil_from_days, days_from_civil, format_instant, ApiError, DueInput, Task, FULL_SYNC_TOKEN};
use crate::source::notion::{DoneMapping, NotionMapping, NotionSource, ProjectKind};
use crate::source::{Change, NewTask, Source};

const TOKEN: &str = "test-notion-token";

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

/// The mock's address, from TICKPANE_NOTION_API_BASE; only one on this PC.
fn base() -> String {
    let base = std::env::var("TICKPANE_NOTION_API_BASE").expect("set TICKPANE_NOTION_API_BASE to the mock's address, such as http://127.0.0.1:8788");
    let base = base.trim().trim_end_matches('/').to_string();
    assert!(
        base.starts_with("http://127.0.0.1:") || base.starts_with("http://localhost:"),
        "the mock runs on this PC; {base} is somewhere else"
    );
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

    fn log(&self) -> Vec<Value> {
        self.control("log", &[]).as_array().cloned().unwrap_or_default()
    }

    fn source(&self, mapping: Option<NotionMapping>) -> NotionSource {
        NotionSource::with_transport(mapping, Arc::new(Http::new(Ok(self.base.clone())).unwrap()), Pace::NOTION)
    }
}

fn database<'a>(state: &'a Value, name: &str) -> &'a Value {
    state["dbs"].as_array().unwrap().iter().find(|db| db["name"] == name).unwrap_or_else(|| panic!("no database {name}"))
}

/// A page of the mock's state by its title.
fn page<'a>(state: &'a Value, db: &str, title: &str) -> &'a Value {
    database(state, db)["pages"].as_array().unwrap().iter().find(|page| page["title"] == title).unwrap_or_else(|| panic!("no page {title} in {db}"))
}

fn page_by_id<'a>(state: &'a Value, db: &str, id: &str) -> &'a Value {
    database(state, db)["pages"].as_array().unwrap().iter().find(|page| page["id"] == id).unwrap_or_else(|| panic!("no page {id} in {db}"))
}

/// The mock's day `offset` days from its today, as `YYYY-MM-DD`.
fn day(state: &Value, offset: i64) -> String {
    let today = state["today"].as_str().unwrap();
    let (year, month, date) = (today[0..4].parse().unwrap(), today[5..7].parse().unwrap(), today[8..10].parse().unwrap());
    let (year, month, date) = civil_from_days(days_from_civil(year, month, date) + offset);
    format!("{year:04}-{month:02}-{date:02}")
}

fn find<'a>(tasks: &'a [Task], content: &str) -> &'a Task {
    tasks.iter().find(|task| task.content == content).unwrap_or_else(|| panic!("no task {content}"))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn due(date: &str) -> DueInput {
    DueInput { date: date.to_string(), timezone: None, string: None, lang: None, is_recurring: false }
}

fn setup(result: Result<impl std::fmt::Debug, ApiError>) -> String {
    match result {
        Err(ApiError::Setup(message)) => message,
        other => panic!("expected something to change in Settings, got {other:?}"),
    }
}

#[test]
#[ignore = "needs the Notion mock: node tools/mock-notion.mjs 8788, and TICKPANE_NOTION_API_BASE"]
fn notion_mock_end_to_end() {
    let mock = Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() };
    mock.control("reset", &[]);
    let state = mock.state();
    let (tasks_ds, board_ds, notes_ds) = (
        database(&state, "Tasks")["data_source_id"].as_str().unwrap().to_string(),
        database(&state, "Board")["data_source_id"].as_str().unwrap().to_string(),
        database(&state, "Notes")["data_source_id"].as_str().unwrap().to_string(),
    );
    let source = mock.source(None);

    // Connecting: the token is checked with users/me.
    assert!(run(source.check(TOKEN)).unwrap().is_none());
    assert!(matches!(run(source.check("not-the-token")), Err(ApiError::Unauthorized)));

    // The databases, and a suggestion for each.
    let databases = run(source.databases(TOKEN)).unwrap();
    let mut names: Vec<&str> = databases.iter().map(|database| database.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Board", "Notes", "Projects", "Tasks"]);
    let tasks_schema = run(source.schema(TOKEN, &tasks_ds)).unwrap();
    assert!(tasks_schema.problems.is_empty(), "{:?}", tasks_schema.problems);
    let tasks = tasks_schema.suggested.clone();
    assert_eq!((tasks.title.name.as_str(), tasks.date.name.as_str()), ("Name", "Due"));
    assert!(matches!(&tasks.done, DoneMapping::Checkbox { property } if property.name == "Done"));
    let priority = tasks.priority.as_ref().unwrap();
    let levels: Vec<(String, u8)> = priority
        .levels
        .iter()
        .map(|level| (tasks_schema.properties.iter().flat_map(|p| &p.options).find(|o| o.id == level.option_id).unwrap().name.clone(), level.level))
        .collect();
    assert_eq!(levels, [("Urgent".to_string(), 1), ("High".to_string(), 2), ("Medium".to_string(), 3), ("Low".to_string(), 4)]);
    assert_eq!(tasks.project.as_ref().map(|project| (project.kind, project.property.name.as_str())), Some((ProjectKind::Select, "Project")));
    assert_eq!(tasks.tags.as_ref().map(|tags| tags.property.name.as_str()), Some("Tags"));
    let board_schema = run(source.schema(TOKEN, &board_ds)).unwrap();
    assert!(board_schema.problems.is_empty());
    let board = board_schema.suggested.clone();
    match &board.done {
        DoneMapping::Status { property, done_option_ids, set_done_option_id, set_open_option_id } => {
            let name = |id: &str| board_schema.properties.iter().find(|p| p.id == property.id).unwrap().options.iter().find(|o| o.id == id).unwrap().name.clone();
            assert_eq!(done_option_ids.iter().map(|id| name(id)).collect::<Vec<_>>(), ["Done", "Archived"]);
            assert_eq!((name(set_done_option_id), name(set_open_option_id)), ("Done".to_string(), "Not started".to_string()));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(board.project.as_ref().map(|project| project.kind), Some(ProjectKind::Relation));
    assert_eq!((board.date.name.as_str(), board.priority.is_none(), board.tags.is_none()), ("When", true, true));
    let notes = run(source.schema(TOKEN, &notes_ds)).unwrap();
    assert!(notes.problems.iter().any(|problem| problem.contains("no date property")));
    assert_eq!(setup(run(source.check_mapping(TOKEN, &notes.suggested))), "Choose the date property.");
    assert!(run(source.check_mapping(TOKEN, &tasks)).is_ok());

    // A full read: every open page, over two pages of 100.
    source.set_mapping(Some(tasks.clone()));
    let before = mock.log().len();
    let full = run(source.sync(TOKEN, FULL_SYNC_TOKEN)).unwrap();
    assert!(full.full_sync);
    assert_eq!(full.tasks.len(), 140);
    assert!(full.tasks.iter().all(|task| !task.checked && !task.is_deleted));
    let queries: Vec<Value> = mock.log()[before..].iter().filter(|entry| entry["path"].as_str().unwrap().ends_with("/query")).cloned().collect();
    assert_eq!(queries.len(), 2);
    assert!(queries[1]["body"]["start_cursor"].is_string());
    let mut projects: Vec<&str> = full.projects.iter().map(|project| project.name.as_str()).collect();
    projects.sort();
    assert_eq!(projects, ["Errands", "Home", "Work"]);
    assert_eq!(full.labels.len(), 3);
    let project_id = |name: &str| full.projects.iter().find(|project| project.name == name).unwrap().id.clone();
    let renew = find(&full.tasks, "Renew passport");
    assert_eq!((renew.priority, renew.labels.as_slice()), (4, ["quick".to_string()].as_slice()));
    assert_eq!(renew.project_id, Some(project_id("Home")));
    assert_eq!(renew.due.as_ref().unwrap().date, day(&state, -2));
    let madrid = find(&full.tasks, "Meeting in Madrid").due.clone().unwrap();
    assert_eq!((madrid.date, madrid.timezone.as_deref()), (format!("{}T10:00:00.000", day(&state, 1)), Some("Europe/Madrid")));
    let stand_up = find(&full.tasks, "Stand-up call").due.clone().unwrap();
    assert!(stand_up.date.starts_with(&format!("{}T09:30:00.000", day(&state, 0))) && stand_up.timezone.is_none(), "{stand_up:?}");
    assert_eq!(find(&full.tasks, "Conference (three days)").due.as_ref().unwrap().date, day(&state, 1));
    assert_eq!(find(&full.tasks, "Reply to Maria about the contract").priority, 3);
    // The mock's page with an empty title shows as Notion shows it.
    assert!(full.tasks.iter().any(|task| task.content == "Untitled"));
    assert!(find(&full.tasks, "Learn the cello").due.is_none());

    // A change made elsewhere: the next read asks only for what was edited.
    let cello = find(&full.tasks, "Learn the cello").id.clone();
    let plants = find(&full.tasks, "Water the plants").id.clone();
    mock.control("edit", &[("id", &cello), ("title", "Learn the viola")]);
    mock.control("edit", &[("id", &plants), ("done", "1")]);
    let before = mock.log().len();
    let changes = run(source.sync(TOKEN, &full.sync_token)).unwrap();
    assert!(!changes.full_sync);
    assert_eq!(changes.tasks.iter().find(|task| task.id == cello).unwrap().content, "Learn the viola");
    assert!(changes.tasks.iter().find(|task| task.id == plants).unwrap().checked);
    assert!(changes.tasks.len() < 20, "{} pages", changes.tasks.len());
    let asked = &mock.log()[before..];
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["body"]["filter"]["timestamp"], "last_edited_time");

    // Changes from the widget, one request each, as the mock then holds them.
    let present = find(&full.tasks, "Buy a birthday present").id.clone();
    let close = Change::close(&present);
    let (delta, refused) = run(source.apply(TOKEN, &changes.sync_token, std::slice::from_ref(&close))).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert!(delta.tasks[0].checked);
    assert_eq!(delta.sync_token, changes.sync_token);
    assert_eq!(page_by_id(&mock.state(), "Tasks", &present)["props"]["Done"], true);
    let (delta, _) = run(source.apply(TOKEN, &changes.sync_token, &[Change::uncomplete(&present)])).unwrap();
    assert!(!delta.tasks[0].checked);
    assert_eq!(page_by_id(&mock.state(), "Tasks", &present)["props"]["Done"], false);

    let wall = format!("{}T09:00:00", day(&state, 2));
    let rename = Change::update(&present, Some("Buy a present for Ana"), None, Some(3), Some(Some(&due(&wall)))).unwrap();
    let moved = Change::move_to_project(&present, &project_id("Home"));
    let (delta, refused) = run(source.apply(TOKEN, &changes.sync_token, &[rename, moved])).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(delta.tasks.len(), 2);
    let held = page_by_id(&mock.state(), "Tasks", &present).clone();
    assert_eq!(held["title"], "Buy a present for Ana");
    assert_eq!(held["props"]["Priority"], "High");
    assert_eq!(held["props"]["Project"], "Home");
    let (year, month, date) = (wall[0..4].parse().unwrap(), wall[5..7].parse().unwrap(), wall[8..10].parse().unwrap());
    let offset = dates::local_offset_at(&Wall { year, month, day: date, hour: 9, minute: 0, second: 0, millis: 0 }).unwrap();
    let sign = if offset < 0 { '-' } else { '+' };
    let expected = format!("{wall}.000{sign}{:02}:{:02}", offset.unsigned_abs() / 60, offset.unsigned_abs() % 60);
    assert_eq!(held["props"]["Due"]["start"], expected.as_str());

    // A range keeps its end while the new start is before it.
    let conference = find(&full.tasks, "Conference (three days)").id.clone();
    run(source.send(TOKEN, &[Change::update(&conference, None, None, None, Some(Some(&due(&day(&state, 2))))).unwrap()])).unwrap();
    let held = page_by_id(&mock.state(), "Tasks", &conference)["props"]["Due"].clone();
    assert_eq!((held["start"].as_str(), held["end"].as_str()), (Some(day(&state, 2).as_str()), Some(day(&state, 3).as_str())));
    run(source.send(TOKEN, &[Change::update(&conference, None, None, None, Some(Some(&due(&day(&state, 5))))).unwrap()])).unwrap();
    let held = page_by_id(&mock.state(), "Tasks", &conference)["props"]["Due"].clone();
    assert_eq!((held["start"].as_str(), held["end"].is_null()), (Some(day(&state, 5).as_str()), true));
    // A refusal is that change's alone.
    let refused = run(source.send(TOKEN, &[Change::move_to_project(&present, "no-such-option"), Change::close(&conference)])).unwrap();
    assert_eq!(refused.len(), 1);
    assert_eq!(page_by_id(&mock.state(), "Tasks", &conference)["props"]["Done"], true);

    // Adding.
    let added = run(source.add(TOKEN, NewTask { text: "Added from Tickpane".into(), due: Some(due(&day(&state, 3))), project_id: Some(project_id("Work")), ..NewTask::default() }, "key")).unwrap().unwrap();
    assert_eq!((added.content.as_str(), added.checked, added.project_id.clone()), ("Added from Tickpane", false, Some(project_id("Work"))));
    let held = page(&mock.state(), "Tasks", "Added from Tickpane").clone();
    assert_eq!((held["props"]["Done"].as_bool(), held["props"]["Project"].as_str()), (Some(false), Some("Work")));
    assert_eq!(held["props"]["Due"]["start"], day(&state, 3).as_str());

    // Done today: what was completed in the last day and a half, by its last edit.
    let now = now_ms();
    let completed = run(source.completed_between(TOKEN, now - 36 * 60 * 60 * 1000, now + 60 * 60 * 1000)).unwrap();
    let done: Vec<&str> = completed.iter().map(|each| each.task.content.as_str()).collect();
    for title in ["Send the weekly report", "Pay the electricity bill", "Book the dentist", "Reply to the landlord", "Water the plants", "Conference (three days)"] {
        assert!(done.contains(&title), "{title} not in {done:?}");
    }
    for title in ["Book flights", "Fix the bike", "Buy a present for Ana"] {
        assert!(!done.contains(&title), "{title} in {done:?}");
    }
    assert!(completed.iter().all(|each| each.task.checked && each.completed_at.is_some()));

    // A page's content, read when it is opened and kept a while.
    let maria = find(&full.tasks, "Reply to Maria about the contract").id.clone();
    let text = run(source.description(TOKEN, &maria)).unwrap().unwrap();
    for line in [
        "# Before replying",
        "Check the press kit and the [brief](https://example.com/brief) with Maria.",
        "- Photos are in the shared folder",
        "- Slides: [https://example.com/slides](https://example.com/slides)",
        "1. Send the draft",
        "2. Wait for the answer",
        "[ ] Sign the contract",
        "[x] Scan the contract",
        "> Measure twice, cut once.",
    ] {
        assert!(text.lines().any(|each| each == line), "{line:?} not in {text:?}");
    }
    // The picture is not text.
    assert!(text.ends_with("\n\nMore in Notion."), "{text:?}");
    let before = mock.log().len();
    assert_eq!(run(source.description(TOKEN, &maria)).unwrap().unwrap(), text);
    assert_eq!(mock.log().len(), before);
    assert_eq!(run(source.description(TOKEN, &find(&full.tasks, "Learn the cello").id)).unwrap(), None);

    // Limited: Retry-After is waited out, up to three times in one operation.
    mock.control("fail", &[("mode", "ratelimit"), ("times", "2")]);
    assert!(run(source.check(TOKEN)).is_ok());
    mock.control("fail", &[("mode", "ratelimit"), ("times", "4")]);
    assert!(matches!(run(source.check(TOKEN)), Err(ApiError::RateLimited(Some(1)))));
    // A burst from three clients at once runs into the mock's token bucket and still gets through.
    let before = mock.log().len();
    let others = [mock.source(None), mock.source(None), mock.source(None)];
    async fn burst(client: &NotionSource) -> Result<(), ApiError> {
        for _ in 0..4 {
            client.check(TOKEN).await?;
        }
        Ok(())
    }
    let (first, second, third) = run(async { tokio::join!(burst(&others[0]), burst(&others[1]), burst(&others[2])) });
    assert!(first.is_ok() && second.is_ok() && third.is_ok(), "{first:?} {second:?} {third:?}");
    let limited = mock.log()[before..].iter().filter(|entry| entry["status"] == 429).count();
    assert!(limited > 0, "the burst never met the rate limit");

    // The database is no longer shared, a mapped property is deleted, the token is refused.
    mock.control("unshare", &[("db", "Tasks")]);
    assert_eq!(
        setup(run(source.sync(TOKEN, FULL_SYNC_TOKEN))),
        "The Notion database “Tasks” is not shared with the Tickpane integration any more. In Notion, open it, choose ··· → Connections and add the integration, or choose another database in Settings."
    );
    mock.control("share", &[("db", "Tasks")]);
    mock.control("schema", &[("db", "Tasks"), ("op", "delete"), ("prop", "Due")]);
    assert_eq!(
        setup(run(source.sync(TOKEN, FULL_SYNC_TOKEN))),
        "The property “Due” is no longer in the Notion database “Tasks”. Choose the properties again in Settings → Source."
    );
    assert!(run(source.check_mapping(TOKEN, &tasks)).is_err());
    mock.control("reset", &[]);
    mock.control("fail", &[("mode", "unauthorized"), ("times", "1")]);
    assert!(matches!(run(source.sync(TOKEN, FULL_SYNC_TOKEN)), Err(ApiError::Unauthorized)));
    // Renaming a property changes nothing: the mapping holds its id.
    mock.control("schema", &[("db", "Tasks"), ("op", "rename"), ("prop", "Due"), ("to", "Deadline")]);
    assert_eq!(run(source.sync(TOKEN, FULL_SYNC_TOKEN)).unwrap().tasks.len(), 140);

    // A status database whose projects are pages of another one.
    mock.control("reset", &[]);
    let state = mock.state();
    assert!(run(source.check_mapping(TOKEN, &board)).is_ok());
    source.set_mapping(Some(board.clone()));
    let full = run(source.sync(TOKEN, FULL_SYNC_TOKEN)).unwrap();
    let mut open: Vec<&str> = full.tasks.iter().map(|task| task.content.as_str()).collect();
    open.sort();
    assert_eq!(
        open,
        ["Book the venue", "Collect the receipts", "File the return", "Hire a plumber", "Order the paint", "Plan the team lunch", "Write the launch announcement"]
    );
    let mut projects: Vec<&str> = full.projects.iter().map(|project| project.name.as_str()).collect();
    projects.sort();
    assert_eq!(projects, ["Home renovation", "Taxes", "Website launch"]);
    let venue = find(&full.tasks, "Book the venue").clone();
    assert_eq!(venue.project_id.as_deref(), page(&state, "Projects", "Website launch")["id"].as_str());
    let receipts = find(&full.tasks, "Collect the receipts").due.clone().unwrap();
    assert_eq!(receipts.timezone.as_deref(), Some("Europe/Madrid"));
    run(source.send(TOKEN, &[Change::close(&venue.id)])).unwrap();
    assert_eq!(page_by_id(&mock.state(), "Board", &venue.id)["props"]["Status"], "Done");
    let taxes = page(&state, "Projects", "Taxes")["id"].as_str().unwrap().to_string();
    let (delta, refused) = run(source.apply(TOKEN, &full.sync_token, &[Change::uncomplete(&venue.id), Change::move_to_project(&venue.id, &taxes)])).unwrap();
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(delta.tasks.last().unwrap().project_id.as_deref(), Some(taxes.as_str()));
    let held = page_by_id(&mock.state(), "Board", &venue.id).clone();
    assert_eq!(held["props"]["Status"], "Not started");
    assert_eq!(held["props"]["Project"], serde_json::json!([taxes]));
    let now = now_ms();
    let completed = run(source.completed_between(TOKEN, now - 36 * 60 * 60 * 1000, now + 60 * 60 * 1000)).unwrap();
    let done: Vec<&str> = completed.iter().map(|each| each.task.content.as_str()).collect();
    assert!(done.contains(&"Pick a colour scheme") && !done.contains(&"Test the checkout page") && !done.contains(&"Book the venue"), "{done:?}");
    // What it cannot hold is refused before anything is sent.
    let refused = run(source.send(TOKEN, &[Change::update(&venue.id, None, None, Some(4), None).unwrap()])).unwrap();
    assert_eq!(refused.values().next().map(String::as_str), Some("Priorities are not mapped to a property of this Notion database."));
    mock.control("reset", &[]);
}

/// The ids of the pages of `db` named `title`, as the mock holds them.
fn pages_named(state: &Value, db: &str, title: &str) -> Vec<String> {
    database(state, db)["pages"].as_array().unwrap().iter().filter(|page| page["title"] == title).map(|page| page["id"].as_str().unwrap().to_string()).collect()
}

/// The tasks known before an uncertain add is sent again, as the queue gives
/// them: everything read, but nothing with the add's name, since the read may
/// have brought the page the lost attempt made.
fn known_but(tasks: &[Task], text: &str) -> HashSet<String> {
    tasks.iter().filter(|task| task.content != text).map(|task| task.id.clone()).collect()
}

fn network<T: std::fmt::Debug>(what: &str, result: Result<T, ApiError>) {
    assert!(matches!(result, Err(ApiError::Network(_))), "{what}: {result:?}");
}

#[test]
#[ignore = "needs the Notion mock: node tools/mock-notion.mjs 8788, and TICKPANE_NOTION_API_BASE"]
fn notion_mock_lost_add() {
    let mock = Mock { base: base(), http: reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap() };
    mock.control("reset", &[]);
    let state = mock.state();
    let tasks_ds = database(&state, "Tasks")["data_source_id"].as_str().unwrap().to_string();
    let source = mock.source(None);
    let tasks = run(source.schema(TOKEN, &tasks_ds)).unwrap().suggested;
    source.set_mapping(Some(tasks.clone()));
    let full = run(source.sync(TOKEN, FULL_SYNC_TOKEN)).unwrap();
    let home = full.projects.iter().find(|project| project.name == "Home").unwrap().id.clone();
    let text = "Pay the rent";
    let wanted = NewTask { text: format!(" {text} "), due: Some(due(&day(&state, 1))), project_id: Some(home.clone()), ..NewTask::default() };

    // The same task added by this integration ten minutes before the lost attempt, and a minute and a half before.
    mock.control("clock", &[("offset_ms", "-600000")]);
    let long_ago = run(source.add(TOKEN, wanted.clone(), "key-1")).unwrap().unwrap().id;
    mock.control("clock", &[("offset_ms", "-90000")]);
    let just_before = run(source.add(TOKEN, wanted.clone(), "key-2")).unwrap().unwrap().id;
    mock.control("clock", &[("offset_ms", "0")]);

    // The add whose answer is lost: Notion makes the page, and the connection drops.
    let first_try = now_ms();
    mock.control("fail", &[("mode", "lost"), ("times", "1")]);
    network("the lost add", run(source.add(TOKEN, wanted.clone(), "key-3")));
    // Someone makes a page of the same name in Notion just after.
    let by_someone = mock.control("add", &[("title", text)])["id"].as_str().unwrap().to_string();
    let made = pages_named(&mock.state(), "Tasks", text);
    assert_eq!(made.len(), 4, "the lost add was made once: {made:?}");
    let lost = made.iter().find(|id| ![&long_ago, &just_before, &by_someone].contains(id)).unwrap().clone();
    assert!(mock.log().iter().any(|entry| entry["status"] == "lost"));

    // The read before the attempt again brings all four; none of them is known.
    let read = run(source.sync(TOKEN, FULL_SYNC_TOKEN)).unwrap();
    assert_eq!(read.tasks.iter().filter(|task| task.content == text).count(), 4);
    let known = known_but(&read.tasks, text);

    // Found: exactly the lost add's page, not the one made just before it, nor long before, nor someone else's.
    let since = first_try - 120_000;
    let before = mock.log().len();
    let found = run(source.find_added(TOKEN, &wanted, since, &known)).unwrap().expect("the page the lost add made");
    assert_eq!(found.id, lost);
    assert_eq!((found.content.as_str(), found.project_id.as_deref(), found.checked), (text, Some(home.as_str()), false));
    assert_eq!(found.due.as_ref().unwrap().date, day(&state, 1));
    // Who the integration is, once, then one query of the newest pages of that name created from the minute of `since`.
    let asked: Vec<Value> = mock.log()[before..].to_vec();
    let paths: Vec<&str> = asked.iter().map(|entry| entry["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["/v1/users/me".to_string(), format!("/v1/data_sources/{tasks_ds}/query")]);
    let body = &asked[1]["body"];
    assert_eq!(body["filter"]["and"][0]["title"]["equals"], text);
    assert_eq!(body["filter"]["and"][1]["created_time"]["on_or_after"], format_instant(added_since(since)).as_str());
    assert_eq!(body["sorts"][0], serde_json::json!({ "timestamp": "created_time", "direction": "descending" }));
    assert!(asked.iter().all(|entry| entry["status"] == 200));

    // Made before the first attempt and before the window: not taken, even when nothing else is left.
    let mut taken = known.clone();
    taken.extend([lost.clone(), just_before.clone()]);
    let before = mock.log().len();
    assert_eq!(run(source.find_added(TOKEN, &wanted, since, &taken)).unwrap(), None);
    assert!(mock.log()[before..].iter().all(|entry| entry["path"] != "/v1/users/me"), "the integration is asked for once");
    // Done by now: found all the same, since it was made.
    mock.control("edit", &[("id", &lost), ("done", "1")]);
    let done = run(source.find_added(TOKEN, &wanted, since, &known)).unwrap().unwrap();
    assert_eq!((done.id.as_str(), done.checked), (lost.as_str(), true));
    // Nothing of another name was made.
    assert_eq!(run(source.find_added(TOKEN, &NewTask { text: "Pay the gas".into(), due: None, project_id: None, ..NewTask::default() }, since, &known)).unwrap(), None);

    // Notion cannot be reached at all: every request fails as one that did not get through.
    mock.control("offline", &[("on", "1")]);
    network("check", run(source.check(TOKEN)));
    network("sync", run(source.sync(TOKEN, &read.sync_token)));
    network("full sync", run(source.sync(TOKEN, FULL_SYNC_TOKEN)));
    network("apply", run(source.apply(TOKEN, &read.sync_token, &[Change::close(&lost)])));
    network("send", run(source.send(TOKEN, &[Change::close(&lost)])));
    network("add", run(source.add(TOKEN, wanted.clone(), "key-4")));
    network("find_added", run(source.find_added(TOKEN, &wanted, since, &known)));
    network("find_added, asking who the integration is", run(mock.source(Some(tasks.clone())).find_added(TOKEN, &wanted, since, &known)));
    let now = now_ms();
    network("completed_between", run(source.completed_between(TOKEN, now - 60_000, now)));
    network("description", run(source.description(TOKEN, &lost)));
    network("databases", run(source.databases(TOKEN)));
    network("schema", run(source.schema(TOKEN, &tasks_ds)));
    assert_eq!(mock.state()["offline"], true);
    assert!(mock.log().iter().rev().take(5).all(|entry| entry["status"] == "offline"));
    mock.control("offline", &[("on", "0")]);
    assert!(run(source.check(TOKEN)).is_ok());
    // Nothing was made while it could not be reached.
    assert_eq!(pages_named(&mock.state(), "Tasks", text).len(), 4);
    mock.control("reset", &[]);
}
