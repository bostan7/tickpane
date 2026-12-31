//! The Markdown source on vaults made in the checkout's `.tickpane-test\unit`
//! (never anywhere else), byte for byte.

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, SystemTime};

use super::*;
use crate::markdown::testdir::TestDir;
use crate::source::model::DueInput;

fn fixed_today() -> Date {
    Date::new(2026, 11, 13).unwrap()
}

fn run<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

struct Rig {
    dir: TestDir,
    source: MarkdownSource,
}

impl Rig {
    fn new(name: &str) -> Rig {
        Rig::with_options(name, MarkdownOptions::default())
    }

    fn with_options(name: &str, options: MarkdownOptions) -> Rig {
        let dir = TestDir::new(name);
        fs::create_dir_all(dir.path().join("vault")).unwrap();
        let source = MarkdownSource::with_today(dir.path().join("cache"), options, Folders::open(), fixed_today);
        Rig { dir, source }
    }

    /// On the PC's own date, for what is listed by the day it was done.
    fn of_today(name: &str, options: MarkdownOptions) -> Rig {
        let Rig { dir, .. } = Rig::new(name);
        let source = MarkdownSource::new(dir.path().join("cache"), options, Folders::open());
        Rig { dir, source }
    }

    /// Another start of the app: a new source on the same cache folder.
    fn restart(&self, options: MarkdownOptions) -> MarkdownSource {
        MarkdownSource::with_today(self.dir.path().join("cache"), options, Folders::open(), fixed_today)
    }

    fn vault(&self) -> PathBuf {
        self.dir.path().join("vault")
    }

    fn secret(&self) -> String {
        self.vault().display().to_string()
    }

    fn note(&self, relative: &str, text: &str) -> PathBuf {
        self.dir.write(&format!("vault/{relative}"), text)
    }

    /// A note last written an hour ago, which a read does not look at twice.
    fn old_note(&self, relative: &str, text: &str) -> PathBuf {
        let path = self.note(relative, text);
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
        path
    }

    fn bytes(&self, relative: &str) -> Vec<u8> {
        fs::read(self.vault().join(relative.replace('/', "\\"))).unwrap()
    }

    fn text(&self, relative: &str) -> String {
        String::from_utf8(self.bytes(relative)).unwrap()
    }

    fn full(&self) -> SyncDelta {
        run(self.source.sync(&self.secret(), "*")).unwrap()
    }

    fn next(&self, cursor: &str) -> SyncDelta {
        run(self.source.sync(&self.secret(), cursor)).unwrap()
    }

    fn apply(&self, changes: &[Change]) -> Result<(SyncDelta, Refusals), ApiError> {
        run(self.source.apply(&self.secret(), "md1|cursor", changes))
    }

    fn add(&self, task: NewTask) -> Result<Option<Task>, ApiError> {
        run(self.source.add(&self.secret(), task, "key"))
    }

    fn done(&self) -> Vec<CompletedTask> {
        done_lately(&self.source, &self.secret())
    }
}

/// What was done lately, as the engine asks for it.
fn done_lately(source: &MarkdownSource, secret: &str) -> Vec<CompletedTask> {
    let now = clock::now_ms();
    run(source.completed_between(secret, now - 36 * 3_600_000, now + 3_600_000)).unwrap()
}

/// Each completion's task id and name.
fn listed(done: &[CompletedTask]) -> Vec<(&str, &str)> {
    done.iter().map(|each| (each.task.id.as_str(), each.task.content.as_str())).collect()
}

/// The open line of a task that repeats every day, with its line ending.
fn every_day(name: &str, due: Date) -> String {
    format!("- [ ] {name} 🔁 every day 📅 {due}\n")
}

/// The line of one of its days, done.
fn day_done(name: &str, due: Date, on: Date) -> String {
    format!("- [x] {name} 🔁 every day 📅 {due} ✅ {on}\n")
}

/// Changes a note's permissions; whether that worked.
fn icacls(note: &Path, args: [&str; 2]) -> bool {
    std::process::Command::new("icacls").arg(note).args(args).output().is_ok_and(|output| output.status.success())
}

fn by_name<'a>(delta: &'a SyncDelta, content: &str) -> &'a Task {
    delta.tasks.iter().find(|task| task.content == content).unwrap_or_else(|| panic!("no task {content:?} in {:?}", names(delta)))
}

fn id_of(delta: &SyncDelta, content: &str) -> String {
    by_name(delta, content).id.clone()
}

fn names(delta: &SyncDelta) -> Vec<String> {
    let mut names: Vec<String> = delta.tasks.iter().map(|task| task.content.clone()).collect();
    names.sort();
    names
}

fn due(date: &str) -> DueInput {
    DueInput { date: date.to_string(), timezone: None, string: None, lang: None, is_recurring: false }
}

fn refusal(refused: &Refusals, change: &Change) -> String {
    refused.get(change.id()).cloned().unwrap_or_else(|| panic!("not refused: {change:?}"))
}

// ---------------------------------------------------------------------------
// Reading

#[test]
fn a_full_read_lists_the_open_tasks_with_their_notes_sections_and_parents() {
    let rig = Rig::new("full-read");
    rig.note(
        "Projects/Home.md",
        "---\ntags: [house]\n# not a heading\n- [ ] not a task either\n---\n# Home\nIntro text\n- [ ] Paint the fence 🔼 📅 2026-11-20 #outside\n    - [ ] Buy paint ⏫\n    - [x] Find brush ✅ 2026-11-10\n        - [ ] Clean brush\n- Groceries\n  - [ ] Milk\n## Later\n- [-] Cancelled thing\n- [ ] Fix roof 🔁 every month ⏳ 2026-12-01\n\n```\n- [ ] in a fence\n```\n  ~~~md\n  - [ ] in an indented fence\n  ~~~\n- [ ] After the fences\n",
    );
    rig.note("Empty.md", "Nothing to do here.\n");
    let delta = rig.full();
    assert!(delta.full_sync);
    assert_eq!(names(&delta), ["After the fences", "Buy paint", "Clean brush", "Fix roof", "Milk", "Paint the fence"]);
    assert!(delta.sync_token.starts_with("md1|"), "{}", delta.sync_token);

    let home = project_id("projects/home.md");
    let paint = by_name(&delta, "Paint the fence");
    assert_eq!(paint.project_id.as_deref(), Some(home.as_str()));
    assert_eq!((paint.priority, paint.labels.clone(), paint.parent_id.clone(), paint.child_order), (2, vec!["outside".to_string()], None, 7));
    assert_eq!(paint.due.as_ref().map(|due| (due.date.as_str(), due.string.as_str(), due.is_recurring)), Some(("2026-11-20", "2026-11-20", false)));
    assert!(paint.id.starts_with("md-") && paint.id.len() == 19 && crate::source::model::is_id(&paint.id), "{}", paint.id);
    assert_eq!(by_name(&delta, "Buy paint").parent_id.as_deref(), Some(paint.id.as_str()));
    assert_eq!(by_name(&delta, "Buy paint").priority, 3);
    // Its done parent is not shown: the nearest open task above it is.
    assert_eq!(by_name(&delta, "Clean brush").parent_id.as_deref(), Some(paint.id.as_str()));
    // A plain list item is no parent.
    assert_eq!(by_name(&delta, "Milk").parent_id, None);
    let roof = by_name(&delta, "Fix roof");
    assert_eq!(roof.due.as_ref().map(|due| (due.date.as_str(), due.string.as_str(), due.is_recurring)), Some(("2026-12-01", "every month", true)));

    // Sections: the headings with open tasks under them.
    let mut sections: Vec<(&str, i64)> = delta.sections.iter().map(|section| (section.name.as_str(), section.section_order)).collect();
    sections.sort();
    assert_eq!(sections, [("Home", 5), ("Later", 13)]);
    assert_eq!(paint.section_id.as_deref(), delta.sections.iter().find(|section| section.name == "Home").map(|section| section.id.as_str()));
    assert!(delta.sections.iter().all(|section| section.project_id.as_deref() == Some(home.as_str()) && section.id.starts_with("mds-")));

    // Projects: the inbox first (not made yet), then the notes with open tasks.
    let projects: Vec<(&str, bool, i64)> = delta.projects.iter().map(|project| (project.name.as_str(), project.inbox_project, project.child_order)).collect();
    assert_eq!(projects, [("Tickpane", true, 0), ("Home", false, 1)]);
    assert!(delta.projects.iter().all(|project| project.id.starts_with("mdp-")));
}

#[test]
fn ids_stay_the_same_across_reads_edits_and_a_restart_with_the_index() {
    let rig = Rig::new("ids");
    rig.note("Daily/2026-11-13.md", "# Tasks\n- [ ] Call the bank\n- [ ] Water the plants\n- [ ] Pay rent 🆔 rent\n");
    let first = rig.full();
    let (bank, water, rent) = (id_of(&first, "Call the bank"), id_of(&first, "Water the plants"), id_of(&first, "Pay rent"));
    assert_eq!(rig.full().tasks.iter().map(|task| task.id.clone()).collect::<HashSet<_>>(), [bank.clone(), water.clone(), rent.clone()].into());

    // A line above them, and a task renamed in place: the same ids.
    rig.note("Daily/2026-11-13.md", "# Tasks\n- [ ] New first\n- [ ] Call the bank\n- [ ] Water the plants\n- [ ] Pay the rent 🆔 rent\n");
    let again = rig.full();
    assert_eq!(id_of(&again, "Call the bank"), bank);
    assert_eq!(id_of(&again, "Water the plants"), water);
    assert_eq!(id_of(&again, "Pay the rent"), rent, "the 🆔 holds it");
    // Renamed where it stands, without an id: the one task that went from that line.
    rig.old_note("Daily/2026-11-13.md", "# Tasks\n- [ ] New first\n- [ ] Phone the bank\n- [ ] Water the plants\n- [ ] Pay the rent 🆔 rent\n");
    let renamed = rig.full();
    assert_eq!(id_of(&renamed, "Phone the bank"), bank);
    let new_first = id_of(&renamed, "New first");

    // The next start reads the index and only looks at the notes.
    drop(rig.source.shared.lock().vault.take());
    let restarted = rig.restart(MarkdownOptions::default());
    let delta = run(restarted.sync(&rig.secret(), &renamed.sync_token)).unwrap();
    assert!(delta.full_sync, "another run's cursor makes a full read");
    assert_eq!(id_of(&delta, "Phone the bank"), bank);
    assert_eq!(id_of(&delta, "New first"), new_first);
    assert_eq!(restarted.report()["lastReadNotes"], 0, "nothing had to be read again");
    assert!(rig.dir.path().join("cache").join(INDEX_FILE).exists());
}

#[test]
fn a_note_moved_or_renamed_keeps_its_tasks_ids() {
    let rig = Rig::new("moved");
    rig.note("Inbox/Ideas.md", "- [ ] Write a poem\n- [ ] Learn the guitar\n");
    let first = rig.full();
    let (poem, guitar) = (id_of(&first, "Write a poem"), id_of(&first, "Learn the guitar"));
    let old_project = project_id("inbox/ideas.md");
    fs::create_dir_all(rig.vault().join("Someday")).unwrap();
    fs::rename(rig.vault().join("Inbox\\Ideas.md"), rig.vault().join("Someday\\Maybe.md")).unwrap();
    let delta = rig.next(&first.sync_token);
    assert!(!delta.full_sync);
    assert_eq!(id_of(&delta, "Write a poem"), poem);
    assert_eq!(id_of(&delta, "Learn the guitar"), guitar);
    assert!(delta.tasks.iter().all(|task| task.project_id.as_deref() == Some(project_id("someday/maybe.md").as_str()) && !task.is_deleted));
    assert!(delta.projects.iter().any(|project| project.id == old_project && project.is_deleted));
    assert!(delta.projects.iter().any(|project| project.name == "Maybe" && !project.is_deleted));
}

#[test]
fn an_incremental_read_tells_what_was_done_deleted_or_added_and_keeps_emptied_notes_listed() {
    let rig = Rig::new("incremental");
    rig.note("Work.md", "- [ ] Report\n- [ ] Slides\n- [ ] Budget\n");
    rig.note("Home.md", "- [ ] Dishes\n");
    let first = rig.full();
    let (report, slides, dishes) = (id_of(&first, "Report"), id_of(&first, "Slides"), id_of(&first, "Dishes"));
    // Nothing changed: nothing to tell.
    let quiet = rig.next(&first.sync_token);
    assert!(quiet.tasks.is_empty() && quiet.projects.is_empty() && quiet.sections.is_empty(), "{:?}", names(&quiet));

    // Done in Obsidian, one line deleted, one added; Home's only task done.
    // (Budget stays on its line: a task whose line moved is told again, with
    // its new place. A new line where Slides was would count as Slides renamed.)
    rig.note("Work.md", "- [x] Report ✅ 2026-11-13\n\n- [ ] Budget\n- [ ] Invoice\n");
    rig.note("Home.md", "- [x] Dishes ✅ 2026-11-13\n");
    let delta = rig.next(&quiet.sync_token);
    let by_id = |id: &str| delta.tasks.iter().find(|task| task.id == id).unwrap_or_else(|| panic!("{id} not told"));
    assert!(by_id(&report).checked && !by_id(&report).is_deleted);
    assert!(by_id(&slides).is_deleted);
    assert!(by_id(&dishes).checked);
    assert!(delta.tasks.iter().any(|task| task.content == "Invoice" && !task.checked));
    assert!(!delta.tasks.iter().any(|task| task.content == "Budget"), "an unchanged task is not told again");
    // A task renamed where it stands keeps its id.
    rig.note("Work.md", "- [x] Report ✅ 2026-11-13\n\n- [ ] Budget for 2027\n- [ ] Invoice\n");
    let renamed = rig.next(&delta.sync_token);
    assert_eq!(names(&renamed), ["Budget for 2027"]);
    let delta = renamed;
    // Home has no open task now, but stays listed in this run.
    assert!(!delta.projects.iter().any(|project| project.name == "Home" && project.is_deleted));
    let later = rig.next(&delta.sync_token);
    assert!(later.tasks.is_empty() && later.projects.is_empty());
    // A note that is gone is listed no more.
    fs::remove_file(rig.vault().join("Home.md")).unwrap();
    let gone = rig.next(&later.sync_token);
    assert!(gone.projects.iter().any(|project| project.name == "Home" && project.is_deleted));
    // And another full read lists what there is.
    let full = rig.full();
    assert_eq!(names(&full), ["Budget for 2027", "Invoice"]);
    assert!(full.tasks.iter().all(|task| task.project_id.as_deref() == Some(project_id("work.md").as_str())));
    assert_eq!(full.projects.iter().map(|project| project.name.as_str()).collect::<Vec<_>>(), ["Tickpane", "Work"]);
}

#[test]
fn ignored_notes_dot_folders_and_the_tag_filter_leave_lines_out() {
    let options = MarkdownOptions { ignore: vec!["Archive/".into(), "Templates/**".into(), "# a comment".into()], ..MarkdownOptions::default() };
    let rig = Rig::with_options("ignore", options);
    rig.note("Tasks.md", "- [ ] Kept #task\n- [ ] Not tagged\n- [ ] Under a nested tag #task/home\n");
    rig.note("Archive/Old.md", "- [ ] Archived #task\n");
    rig.note("Templates/Day.md", "- [ ] Template #task\n");
    rig.note(".obsidian/plugins.md", "- [ ] Settings #task\n");
    rig.note(".private/Secret.md", "- [ ] Hidden #task\n");
    rig.note("Notes/.draft.md", "- [ ] Draft #task\n");
    assert_eq!(names(&rig.full()), ["Kept", "Not tagged", "Under a nested tag"]);

    // A tag filter: only lines with it; the next read is a full one, which reads every note again.
    let first = rig.full();
    let mut options = rig.source.options();
    options.tag_filter = "task".into();
    assert_eq!(rig.source.set_options(options).unwrap().tag_filter, "#task");
    let filtered = rig.next(&first.sync_token);
    assert!(filtered.full_sync);
    assert_eq!(names(&filtered), ["Kept", "Under a nested tag"]);
    // The filter tag is a label like any other.
    assert_eq!(by_name(&filtered, "Kept").labels, ["task"]);
}

// ---------------------------------------------------------------------------
// Writing

#[test]
fn every_write_changes_only_its_line_byte_for_byte() {
    let rig = Rig::new("bytes");
    let long = format!("- [ ] {} end", "x".repeat(200_000));
    let original = format!("\u{feff}# List\r\n- [ ] Buy milk   \r\n\t- [ ] Tabbed child\n{long}\r\nplain text\t \r\n- [ ] Last one");
    rig.note("Mixed.md", &original);
    let first = rig.full();
    let (milk, child, last) = (id_of(&first, "Buy milk"), id_of(&first, "Tabbed child"), id_of(&first, "Last one"));
    let long_id = first.tasks.iter().find(|task| task.content.ends_with(" end")).unwrap().id.clone();

    let close = Change::close(&milk);
    let (answer, refused) = rig.apply(std::slice::from_ref(&close)).unwrap();
    assert!(refused.is_empty());
    assert!(answer.writes_only && !answer.full_sync);
    assert_eq!(answer.sync_token, "md1|cursor");
    assert!(answer.tasks.iter().any(|task| task.id == milk && task.checked));
    let step1 = original.replacen("- [ ] Buy milk   \r\n", "- [x] Buy milk ✅ 2026-11-13   \r\n", 1);
    assert_eq!(rig.text("Mixed.md"), step1);

    // The last line, without a line ending: none is added.
    rig.apply(&[Change::close(&last)]).unwrap();
    let step2 = step1.replacen("- [ ] Last one", "- [x] Last one ✅ 2026-11-13", 1);
    assert_eq!(rig.text("Mixed.md"), step2);
    assert!(!rig.text("Mixed.md").ends_with('\n'));

    // A priority on the very long line, a date on the tab-indented one (its LF stays).
    rig.apply(&[Change::update(&long_id, None, None, Some(4), None).unwrap(), Change::update(&child, None, None, None, Some(Some(&due("2026-11-20")))).unwrap()]).unwrap();
    let step3 = step2.replacen(&format!("{long}\r\n"), &format!("{long} 🔺\r\n"), 1).replacen("\t- [ ] Tabbed child\n", "\t- [ ] Tabbed child 📅 2026-11-20\n", 1);
    assert_eq!(rig.text("Mixed.md"), step3);

    // Taking it all back gives the note it was, to the byte.
    rig.apply(&[
        Change::uncomplete(&milk),
        Change::uncomplete(&last),
        Change::update(&long_id, None, None, Some(1), None).unwrap(),
        Change::update(&child, None, None, None, Some(None)).unwrap(),
    ])
    .unwrap();
    assert_eq!(rig.bytes("Mixed.md"), original.as_bytes());
    assert!(rig.bytes("Mixed.md").starts_with(b"\xEF\xBB\xBF"));
    // The ids did not change on the way.
    let after = rig.full();
    assert_eq!((id_of(&after, "Buy milk"), id_of(&after, "Tabbed child"), id_of(&after, "Last one")), (milk, child, last));
}

#[test]
fn a_rename_keeps_the_fields_and_a_priority_or_date_is_written_where_the_plugin_has_it() {
    let rig = Rig::new("rename");
    rig.note("A.md", "- [ ] Call mum #family ⏫ ⏳ 2026-11-14\n- [ ] Low one 🔽\n");
    let first = rig.full();
    let (mum, low) = (id_of(&first, "Call mum"), id_of(&first, "Low one"));
    rig.apply(&[Change::update(&mum, Some("Call mum and dad"), None, None, None).unwrap()]).unwrap();
    assert_eq!(rig.text("A.md"), "- [ ] Call mum and dad #family ⏫ ⏳ 2026-11-14\n- [ ] Low one 🔽\n");
    // The date shown is the scheduled one, so that one moves; P4 keeps a low priority.
    rig.apply(&[Change::update(&mum, None, None, Some(1), Some(Some(&due("2026-11-15")))).unwrap(), Change::update(&low, None, None, Some(1), None).unwrap()]).unwrap();
    assert_eq!(rig.text("A.md"), "- [ ] Call mum and dad #family ⏳ 2026-11-15\n- [ ] Low one 🔽\n");
    let (answer, _) = rig.apply(&[Change::update(&low, None, None, Some(3), None).unwrap()]).unwrap();
    assert_eq!(rig.text("A.md"), "- [ ] Call mum and dad #family ⏳ 2026-11-15\n- [ ] Low one ⏫\n");
    assert_eq!(answer.tasks.iter().find(|task| task.id == low).map(|task| task.priority), Some(3));
}

#[test]
fn a_note_changed_since_the_read_is_written_where_the_line_is_now_or_not_at_all() {
    let rig = Rig::new("changed");
    rig.note("N.md", "- [ ] A\n- [ ] B\n- [ ] C\n- [ ] D\n");
    let first = rig.full();
    let (b, c, d) = (id_of(&first, "B"), id_of(&first, "C"), id_of(&first, "D"));
    // Lines added above since the read: B is found again by its text.
    rig.note("N.md", "# New heading\nSome words\n- [ ] A\n- [ ] B\n- [ ] C\n- [ ] D\n");
    let (_, refused) = rig.apply(&[Change::close(&b)]).unwrap();
    assert!(refused.is_empty());
    assert_eq!(rig.text("N.md"), "# New heading\nSome words\n- [ ] A\n- [x] B ✅ 2026-11-13\n- [ ] C\n- [ ] D\n");

    // C changed by hand meanwhile: refused, nothing written.
    rig.note("N.md", "# New heading\nSome words\n- [ ] A\n- [x] B ✅ 2026-11-13\n- [ ] C changed\n- [ ] D\n");
    let before = rig.bytes("N.md");
    let close = Change::close(&c);
    let (_, refused) = rig.apply(std::slice::from_ref(&close)).unwrap();
    assert!(refusal(&refused, &close).contains("was changed or removed"), "{}", refusal(&refused, &close));
    assert!(refused.made_here(close.id()));
    assert_eq!(rig.bytes("N.md"), before);

    // D twice now, and neither where it was: which one is meant cannot be told.
    rig.note("N.md", "# New heading\nSome words\nx\nx\nx\nx\n- [ ] D\n- [ ] D\n");
    let before = rig.bytes("N.md");
    let close = Change::close(&d);
    let (_, refused) = rig.apply(std::slice::from_ref(&close)).unwrap();
    assert!(refusal(&refused, &close).contains("more than once"), "{}", refusal(&refused, &close));
    assert_eq!(rig.bytes("N.md"), before);
}

#[test]
fn a_note_in_use_or_read_only_is_not_written_and_the_change_goes_through_once_it_is_free() {
    let rig = Rig::new("locked");
    let path = rig.note("Daily.md", "- [ ] Take out the bins\n");
    let first = rig.full();
    let bins = id_of(&first, "Take out the bins");
    let close = Change::close(&bins);

    // Held without sharing (as a sync client may): it cannot even be read.
    let held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    match rig.apply(std::slice::from_ref(&close)) {
        Err(ApiError::Server(message)) => assert_eq!(message, "“Daily.md” is in use by another program (Obsidian or OneDrive may be saving it). Tickpane tries again shortly."),
        other => panic!("{other:?}"),
    }
    drop(held);
    assert_eq!(rig.text("Daily.md"), "- [ ] Take out the bins\n");
    // Held for reading only: read, but it cannot be replaced.
    let held = OpenOptions::new().read(true).share_mode(1).open(&path).unwrap();
    assert!(matches!(rig.apply(std::slice::from_ref(&close)), Err(ApiError::Server(_))));
    drop(held);
    assert_eq!(rig.text("Daily.md"), "- [ ] Take out the bins\n");
    let left: Vec<String> = fs::read_dir(rig.vault()).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left, ["Daily.md"], "no temporary file is left");
    // Free again: the same change goes through, once.
    rig.apply(std::slice::from_ref(&close)).unwrap();
    rig.apply(std::slice::from_ref(&close)).unwrap();
    assert_eq!(rig.text("Daily.md"), "- [x] Take out the bins ✅ 2026-11-13\n");

    // Read-only: refused, not waited for.
    let other = rig.note("Other.md", "- [ ] Read-only task\n");
    let mut permissions = fs::metadata(&other).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&other, permissions).unwrap();
    let id = id_of(&rig.full(), "Read-only task");
    let close = Change::close(&id);
    let (_, refused) = rig.apply(std::slice::from_ref(&close)).unwrap();
    assert_eq!(refusal(&refused, &close), "“Other.md” is read-only, so Tickpane does not change it.");
    assert_eq!(rig.text("Other.md"), "- [ ] Read-only task\n");
}

#[test]
fn a_batch_stops_at_a_note_in_use_and_what_went_before_is_done_once() {
    let rig = Rig::new("batch");
    rig.note("A.md", "- [ ] In A\n");
    let path_b = rig.note("B.md", "- [ ] In B\n");
    let first = rig.full();
    let batch = [Change::close(&id_of(&first, "In A")), Change::close(&id_of(&first, "In B"))];
    let held = OpenOptions::new().read(true).share_mode(0).open(&path_b).unwrap();
    assert!(matches!(rig.apply(&batch), Err(ApiError::Server(_))));
    drop(held);
    assert_eq!(rig.text("A.md"), "- [x] In A ✅ 2026-11-13\n");
    assert_eq!(rig.text("B.md"), "- [ ] In B\n");
    // The queue sends the batch again: A is not completed twice.
    let (answer, refused) = rig.apply(&batch).unwrap();
    assert!(refused.is_empty());
    assert_eq!(rig.text("A.md"), "- [x] In A ✅ 2026-11-13\n");
    assert_eq!(rig.text("B.md"), "- [x] In B ✅ 2026-11-13\n");
    // The answer tells A's completion too, which the failed batch could not.
    assert!(answer.tasks.iter().any(|task| task.content == "In A" && task.checked));
    // A restart remembers what was carried out.
    let restarted = rig.restart(MarkdownOptions::default());
    run(restarted.apply(&rig.secret(), "md1|x", &batch)).unwrap();
    assert_eq!(rig.text("B.md"), "- [x] In B ✅ 2026-11-13\n");
}

#[test]
fn a_note_that_cannot_be_read_for_good_refuses_its_own_change_and_the_batch_goes_on() {
    let rig = Rig::new("batch-denied");
    let path_a = rig.note("A.md", "- [ ] In A\n");
    rig.note("B.md", "- [ ] In B\n");
    let first = rig.full();
    let batch = [Change::close(&id_of(&first, "In A")), Change::close(&id_of(&first, "In B"))];
    // Nobody may read A's data (as a lasting refusal by its permissions would).
    if !icacls(&path_a, ["/deny", "*S-1-1-0:(RD)"]) {
        eprintln!("NOTE: icacls could not deny reading here, so this test checked nothing");
        return;
    }
    let outcome = rig.apply(&batch);
    assert!(icacls(&path_a, ["/remove:d", "*S-1-1-0"]), "the test note's permissions were not put back");
    let (_, refused) = outcome.unwrap();
    assert_eq!(refusal(&refused, &batch[0]), "Tickpane is not allowed to open “A.md”, so it was not changed.");
    assert!(!refused.contains_key(batch[1].id()));
    assert_eq!(rig.text("A.md"), "- [ ] In A\n");
    assert_eq!(rig.text("B.md"), "- [x] In B ✅ 2026-11-13\n");
}

#[test]
fn a_note_whose_permissions_deny_writing_cannot_be_opened_and_a_change_and_an_add_say_so() {
    let rig = Rig::new("write-denied");
    let inbox = rig.note("Tickpane.md", "- [ ] In the inbox\n");
    rig.note("B.md", "- [ ] In B\n");
    let first = rig.full();
    let batch = [Change::close(&id_of(&first, "In the inbox")), Change::close(&id_of(&first, "In B"))];
    // Reading is not denied, but the note cannot even be opened for it: (W) takes in SYNCHRONIZE,
    // which every open asks for.
    if !icacls(&inbox, ["/deny", "*S-1-1-0:(W)"]) {
        eprintln!("NOTE: icacls could not deny writing here, so this test checked nothing");
        return;
    }
    let outcome = rig.apply(&batch);
    let added = rig.add(NewTask { text: "New".into(), ..NewTask::default() });
    assert!(icacls(&inbox, ["/remove:d", "*S-1-1-0"]), "the test note's permissions were not put back");
    let (_, refused) = outcome.unwrap();
    assert_eq!(refusal(&refused, &batch[0]), "Tickpane is not allowed to open “Tickpane.md”, so it was not changed.");
    assert!(!refused.contains_key(batch[1].id()));
    match added {
        Err(ApiError::Rejected { status: 400, message }) => assert_eq!(message, "Tickpane is not allowed to open “Tickpane.md”, so nothing was added"),
        other => panic!("{other:?}"),
    }
    assert_eq!(rig.bytes("Tickpane.md"), b"- [ ] In the inbox\n");
    assert_eq!(rig.text("B.md"), "- [x] In B ✅ 2026-11-13\n");
}

#[test]
fn options_given_during_a_long_read_never_wait_for_it_and_the_next_read_puts_them_in_use() {
    let rig = Rig::new("options-during-read");
    rig.note("Tasks.md", "- [ ] With the tag #task\n- [ ] Without\n");
    assert_eq!(names(&rig.full()), ["With the tag", "Without"]);
    // A read holds the state for a long time.
    let busy = rig.source.shared.state.lock().unwrap();
    let other = MarkdownSource { shared: rig.source.shared.clone() };
    let (sent, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(other.set_options(MarkdownOptions { tag_filter: "task".into(), ..MarkdownOptions::default() }));
    });
    // It would wait for good, since the read ends only below: the time is for a busy PC.
    let given = answer.recv_timeout(Duration::from_secs(30)).expect("set_options waited for the read");
    assert_eq!(given.unwrap().tag_filter, "#task");
    // Settings shows them at once.
    assert_eq!(rig.source.ui(None).options.tag_filter, "#task");
    // The read ends: what it publishes keeps them on show.
    drop(Held { guard: busy, public: &rig.source.shared.public, pending: &rig.source.shared.pending });
    assert_eq!(rig.source.ui(None).options.tag_filter, "#task");
    // The next read puts them in use: every note is read again with the filter.
    assert_eq!(names(&rig.full()), ["With the tag"]);
    assert_eq!(rig.source.shared.state.lock().unwrap().options.tag_filter, "#task");
    assert!(rig.source.shared.pending.lock().unwrap().is_none());
}

#[test]
fn a_folder_left_before_new_options_were_put_in_use_is_read_again_with_them_when_it_comes_back() {
    let rig = Rig::with_options("options-switch", MarkdownOptions { tag_filter: "#work".into(), ..MarkdownOptions::default() });
    rig.note("Tasks.md", "- [ ] Report #work\n- [ ] Groceries\n");
    assert_eq!(names(&rig.full()), ["Report"]);
    let other = rig.dir.path().join("vault2");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("Other.md"), "- [ ] Elsewhere\n").unwrap();
    // The filter goes, and the other folder is read before this one is read again.
    rig.source.set_options(MarkdownOptions::default()).unwrap();
    assert_eq!(names(&run(rig.source.sync(&other.display().to_string(), "*")).unwrap()), ["Elsewhere"]);
    // Back: its notes were read under the old filter, so they are read again, and every line counts.
    assert_eq!(names(&rig.full()), ["Groceries", "Report"]);
    // And after a restart from the index file too.
    let restarted = rig.restart(MarkdownOptions { tag_filter: "#work".into(), ..MarkdownOptions::default() });
    assert_eq!(names(&run(restarted.sync(&rig.secret(), "*")).unwrap()), ["Report"]);
}

#[test]
fn a_repeating_task_moves_on_with_its_next_occurrence_above_and_the_completion_can_be_taken_back() {
    let rig = Rig::new("repeating");
    let original = "# Chores\r\n- [ ] Water the plants 🔁 every week 📅 2026-11-13\r\n- [ ] Other\r\n";
    rig.note("Chores.md", original);
    let first = rig.full();
    let water = id_of(&first, "Water the plants");
    let (answer, refused) = rig.apply(&[Change::close(&water)]).unwrap();
    assert!(refused.is_empty());
    assert_eq!(
        rig.text("Chores.md"),
        "# Chores\r\n- [ ] Water the plants 🔁 every week 📅 2026-11-20\r\n- [x] Water the plants 🔁 every week 📅 2026-11-13 ✅ 2026-11-13\r\n- [ ] Other\r\n"
    );
    // The open task keeps its id and has moved on.
    let moved = answer.tasks.iter().find(|task| task.id == water).unwrap();
    assert!(!moved.checked);
    assert_eq!(moved.due.as_ref().map(|due| (due.date.as_str(), due.is_recurring)), Some(("2026-11-20", true)));
    let again = rig.full();
    assert_eq!(id_of(&again, "Water the plants"), water);
    assert_eq!(again.tasks.iter().filter(|task| task.content == "Water the plants").count(), 1);

    // Taken back: the next occurrence goes and the completed line is open again, in one write.
    let wrong = Change::uncomplete_occurrence(&water, &due("2026-11-06"));
    let (_, refused) = rig.apply(std::slice::from_ref(&wrong)).unwrap();
    assert!(refusal(&refused, &wrong).contains("cannot be taken back"));
    let back = Change::uncomplete_occurrence(&water, &due("2026-11-13"));
    let (answer, refused) = rig.apply(&[back]).unwrap();
    assert!(refused.is_empty());
    assert_eq!(rig.text("Chores.md"), original);
    assert_eq!(answer.tasks.iter().find(|task| task.id == water).and_then(|task| task.due.as_ref()).map(|due| due.date.as_str()), Some("2026-11-13"));
    assert_eq!(id_of(&rig.full(), "Water the plants"), water);
}

#[test]
fn a_repeating_task_tickpane_cannot_work_out_is_refused_and_left_alone() {
    let rig = Rig::new("repeating-refused");
    let original = "- [ ] Moon walk 🔁 every full moon 📅 2026-11-13\n- [ ] No date 🔁 every day\n";
    rig.note("R.md", original);
    let first = rig.full();
    let (moon, undated) = (Change::close(&id_of(&first, "Moon walk")), Change::close(&id_of(&first, "No date")));
    let (_, refused) = rig.apply(&[moon.clone(), undated.clone()]).unwrap();
    assert_eq!(refusal(&refused, &moon), "Tickpane cannot work out when “every full moon” comes next.");
    assert!(refusal(&refused, &undated).contains("has no due, scheduled or start date"));
    assert_eq!(rig.text("R.md"), original);
}

#[test]
fn a_move_and_a_description_are_refused_before_anything_is_written() {
    let rig = Rig::new("refused");
    rig.note("A.md", "- [ ] Task\n");
    rig.note("B.md", "- [ ] Other\n");
    let first = rig.full();
    let task = id_of(&first, "Task");
    let to_b = project_id("b.md");
    let moving = Change::move_to_project(&task, &to_b);
    let describing = Change::update(&task, None, Some("notes"), None, None).unwrap();
    let gone = Change::close("md-0000000000000000");
    let (_, refused) = rig.apply(&[moving.clone(), describing.clone(), gone.clone()]).unwrap();
    assert_eq!(refusal(&refused, &moving), "Move the line to another note in Obsidian.");
    assert!(refusal(&refused, &describing).contains("no description"));
    assert_eq!(refusal(&refused, &gone), "That task is no longer in your notes.");
    assert!(refused.made_here(moving.id()) && refused.made_here(describing.id()));
    assert_eq!((rig.text("A.md"), rig.text("B.md")), ("- [ ] Task\n".to_string(), "- [ ] Other\n".to_string()));
    assert!(!capabilities().move_tasks && capabilities().descriptions == Descriptions::Absent && !capabilities().times_of_day);
}

#[test]
fn with_a_tag_filter_a_rename_must_keep_the_tag_and_adds_get_it() {
    let options = MarkdownOptions { tag_filter: "#task".into(), ..MarkdownOptions::default() };
    let rig = Rig::with_options("filter-writes", options);
    rig.note("T.md", "- [ ] #task Plan the trip\n");
    let id = id_of(&rig.full(), "#task Plan the trip");
    let rename = Change::update(&id, Some("Plan the trip"), None, None, None).unwrap();
    let (_, refused) = rig.apply(std::slice::from_ref(&rename)).unwrap();
    assert!(refusal(&refused, &rename).contains("#task"));
    assert_eq!(rig.text("T.md"), "- [ ] #task Plan the trip\n");
    let added = rig.add(NewTask { text: "Book flights".into(), ..NewTask::default() }).unwrap().unwrap();
    assert_eq!(rig.text("Tickpane.md"), "- [ ] Book flights #task\n");
    assert_eq!(added.labels, ["task"]);
}

// ---------------------------------------------------------------------------
// Adding

#[test]
fn an_add_makes_the_inbox_or_goes_to_the_end_of_a_note_in_its_style() {
    let rig = Rig::new("adds");
    rig.full();
    // No inbox yet: made, LF, no byte-order mark.
    let added = rig.add(NewTask { text: "Buy milk".into(), ..NewTask::default() }).unwrap().unwrap();
    assert_eq!(rig.bytes("Tickpane.md"), b"- [ ] Buy milk\n");
    assert_eq!(added.content, "Buy milk");
    assert_eq!(added.project_id.as_deref(), Some(project_id("tickpane.md").as_str()));
    let rich = NewTask { text: "Call mum".into(), due: Some(due("2026-11-20")), priority: Some(4), labels: vec!["family".into()], ..NewTask::default() };
    let added = rig.add(rich.clone()).unwrap().unwrap();
    assert_eq!(rig.text("Tickpane.md"), "- [ ] Buy milk\n- [ ] Call mum #family 🔺 📅 2026-11-20\n");
    assert_eq!((added.priority, added.labels.clone(), added.due.as_ref().map(|due| due.date.clone())), (4, vec!["family".to_string()], Some("2026-11-20".to_string())));
    // A later read knows it by the same id.
    assert_eq!(id_of(&rig.full(), "Call mum"), added.id);
    // An add whose answer was lost is found, unless it is known already.
    let found = run(rig.source.find_added(&rig.secret(), &rich, 0, &HashSet::new())).unwrap();
    assert_eq!(found.map(|task| task.id), Some(added.id.clone()));
    let known: HashSet<String> = [added.id.clone()].into();
    assert_eq!(run(rig.source.find_added(&rig.secret(), &rich, 0, &known)).unwrap(), None);

    // A project's note, with CRLF: at its end, with CRLF.
    rig.note("Work.md", "# Work\r\n- [ ] Report\r\n");
    rig.note("Plain.md", "- [ ] No final newline");
    let first = rig.full();
    let work = by_name(&first, "Report").project_id.clone();
    rig.add(NewTask { text: "Slides".into(), project_id: work, ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Work.md"), "# Work\r\n- [ ] Report\r\n- [ ] Slides\r\n");
    // Without a final newline: one ending before the new line, none after.
    let plain = by_name(&first, "No final newline").project_id.clone();
    rig.add(NewTask { text: "Second".into(), project_id: plain, ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Plain.md"), "- [ ] No final newline\n- [ ] Second");
    // A project that is no note any more.
    match rig.add(NewTask { text: "x".into(), project_id: Some("mdp-0000000000000000".into()), ..NewTask::default() }) {
        Err(ApiError::Rejected { status: 400, message }) => assert_eq!(message, "that note is not in the notes folder any more"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_add_to_the_inbox_goes_under_its_heading_which_is_added_when_missing() {
    let options = MarkdownOptions { inbox: "Inbox/Inbox.md".into(), heading: "Tasks".into(), ..MarkdownOptions::default() };
    let rig = Rig::with_options("adds-heading", options);
    rig.note("Inbox/Inbox.md", "# Notes\r\nSome text\r\n");
    rig.full();
    rig.add(NewTask { text: "First".into(), ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Inbox/Inbox.md"), "# Notes\r\nSome text\r\n\r\n## Tasks\r\n- [ ] First\r\n");
    rig.note("Inbox/Inbox.md", "# Notes\r\nSome text\r\n\r\n## Tasks\r\n- [ ] First\r\n  - [ ] Nested\r\n\r\n## Other\r\n- [ ] Elsewhere\r\n");
    rig.add(NewTask { text: "Second".into(), ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Inbox/Inbox.md"), "# Notes\r\nSome text\r\n\r\n## Tasks\r\n- [ ] First\r\n  - [ ] Nested\r\n- [ ] Second\r\n\r\n## Other\r\n- [ ] Elsewhere\r\n");
    // A heading with nothing under it yet: right after it.
    rig.note("Inbox/Inbox.md", "## Tasks\n## Other\n- [ ] Elsewhere");
    rig.add(NewTask { text: "Third".into(), ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Inbox/Inbox.md"), "## Tasks\n- [ ] Third\n## Other\n- [ ] Elsewhere");
    // Missing in a note without a final newline.
    rig.note("Inbox/Inbox.md", "Just text");
    rig.add(NewTask { text: "Fourth".into(), ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Inbox/Inbox.md"), "Just text\n\n## Tasks\n- [ ] Fourth");
    // A new inbox with a heading.
    fs::remove_file(rig.vault().join("Inbox\\Inbox.md")).unwrap();
    rig.add(NewTask { text: "Fifth".into(), ..NewTask::default() }).unwrap();
    assert_eq!(rig.text("Inbox/Inbox.md"), "## Tasks\n- [ ] Fifth\n");
}

#[test]
fn an_add_to_a_note_in_use_waits_and_a_read_only_one_is_refused() {
    let rig = Rig::new("adds-locked");
    let path = rig.note("Tickpane.md", "- [ ] a\n");
    rig.full();
    let held = OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    assert!(matches!(rig.add(NewTask { text: "b".into(), ..NewTask::default() }), Err(ApiError::Server(_))));
    drop(held);
    assert_eq!(rig.text("Tickpane.md"), "- [ ] a\n");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    assert!(matches!(rig.add(NewTask { text: "b".into(), ..NewTask::default() }), Err(ApiError::Rejected { status: 400, .. })));
    assert_eq!(rig.text("Tickpane.md"), "- [ ] a\n");
}

#[test]
fn an_add_to_a_note_that_ends_inside_a_code_block_is_refused_and_writes_nothing() {
    // Refused, not an error that passes: the queue would write the line again and again.
    let rig = Rig::new("adds-fence");
    rig.note("Tickpane.md", "- [ ] a\n```\ncode\n");
    rig.full();
    match rig.add(NewTask { text: "b".into(), ..NewTask::default() }) {
        Err(ApiError::Rejected { status: 400, message }) => assert!(message.contains("ends inside a code block"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(rig.text("Tickpane.md"), "- [ ] a\n```\ncode\n");
}

// ---------------------------------------------------------------------------
// Done today, links, folders, options

#[test]
fn done_today_lists_the_done_lines_of_the_day_and_a_repeating_one_under_its_open_task() {
    let dir = TestDir::new("done-today");
    let today = clock::today();
    let note = dir.write(
        "vault/Log.md",
        &format!(
            "- [x] Done long ago ✅ {}\n- [x] Done today by hand ✅ {}\n- [-] Cancelled today ❌ {}\n- [ ] Stretch 🔁 every day 📅 {}\n",
            today.add_days(-5),
            today,
            today,
            today
        ),
    );
    let source = MarkdownSource::new(dir.path().join("cache"), MarkdownOptions::default(), Folders::open());
    let secret = dir.path().join("vault").display().to_string();
    let first = run(source.sync(&secret, "*")).unwrap();
    let stretch = id_of(&first, "Stretch");
    run(source.apply(&secret, &first.sync_token, &[Change::close(&stretch)])).unwrap();
    let now = clock::now_ms();
    let list = run(source.completed_between(&secret, now - 36 * 3_600_000, now + 3_600_000)).unwrap();
    let mut shown: Vec<(&str, bool)> = list.iter().map(|each| (each.task.content.as_str(), each.task.id == stretch)).collect();
    shown.sort();
    assert_eq!(shown, [("Done today by hand", false), ("Stretch", true)]);
    let written = clock::filetime_to_ms(files::stat_note(&note).unwrap().1);
    let by_hand = list.iter().find(|each| each.task.content == "Done today by hand").unwrap();
    assert!(by_hand.completed_at.is_some_and(|at| at.abs_diff(written) < 2000));
    let repeating = list.iter().find(|each| each.task.content == "Stretch").unwrap();
    assert!(repeating.completed_at.is_some_and(|at| at.abs_diff(now) < 60_000));
    assert!(list.iter().all(|each| each.task.checked));
}

#[test]
fn a_repeating_task_done_here_is_listed_once_under_its_task_whatever_becomes_of_its_open_line() {
    let rig = Rig::of_today("done-open-line", MarkdownOptions::default());
    let today = clock::today();
    let next = today.add_days(1);
    rig.note("Log.md", &format!("# Log\n{}- [ ] Read\n", every_day("Stretch", today)));
    let stretch = id_of(&rig.full(), "Stretch");
    let before = clock::now_ms();
    rig.apply(&[Change::close(&stretch)]).unwrap();
    let after = clock::now_ms();
    let (open, done) = (every_day("Stretch", next), day_done("Stretch", today, today));
    assert_eq!(rig.text("Log.md"), format!("# Log\n{open}{done}- [ ] Read\n"));

    // What the user makes of the note in Obsidian after that, one edit after another, and why
    // the completion cannot be taken back from the widget then.
    let back = Change::uncomplete_occurrence(&stretch, &due(&today.to_string()));
    let not_as_left = "This completion cannot be taken back from here: the lines in “Log.md” are not as Tickpane left them. Take it back in Obsidian.";
    let edits = [
        ("renamed", format!("# Log\n{}{done}- [ ] Read\n", every_day("Stretch and breathe", next)), not_as_left),
        ("another rule", format!("# Log\n- [ ] Stretch 🔁 every week 📅 {next}\n{done}- [ ] Read\n"), not_as_left),
        ("a subtask between", format!("# Log\n{open}    - [ ] Warm up\n{done}- [ ] Read\n"), not_as_left),
        ("the done line put away", format!("# Log\n{open}- [ ] Read\n\n## Done\n{done}"), not_as_left),
        ("the open line deleted", format!("# Log\n- [ ] Read\n\n## Done\n{done}"), GONE),
    ];
    for (what, text, reason) in &edits {
        rig.note("Log.md", text);
        rig.full();
        let done = rig.done();
        assert_eq!(listed(&done), [(stretch.as_str(), "Stretch")], "{what}");
        // By the id and the time together the engine finds the completion made here.
        assert!(done[0].completed_at.is_some_and(|at| (before..=after).contains(&at)), "{what}");
        let (_, refused) = rig.apply(std::slice::from_ref(&back)).unwrap();
        assert_eq!(refusal(&refused, &back), *reason, "{what}");
        assert_eq!(rig.text("Log.md"), *text, "{what}");
    }
}

#[test]
fn which_task_a_line_was_done_for_outlasts_a_restart_a_moved_note_and_another_folder() {
    let rig = Rig::of_today("done-for-kept", MarkdownOptions::default());
    rig.note("Log.md", &every_day("Stretch", clock::today()));
    let stretch = id_of(&rig.full(), "Stretch");
    rig.apply(&[Change::close(&stretch)]).unwrap();
    // Renamed while Tickpane is not running.
    rig.note("Log.md", &rig.text("Log.md").replacen("Stretch", "Stretch and breathe", 1));
    let restarted = rig.restart(MarkdownOptions::default());
    let read = |folder: &str| run(restarted.sync(folder, "*")).unwrap();
    let still = |what: &str| {
        assert_eq!(id_of(&read(&rig.secret()), "Stretch and breathe"), stretch, "{what}");
        assert_eq!(listed(&done_lately(&restarted, &rig.secret())), [(stretch.as_str(), "Stretch")], "{what}");
    };
    still("after a restart");
    fs::rename(rig.vault().join("Log.md"), rig.vault().join("Diary.md")).unwrap();
    still("the note renamed");
    let other = rig.dir.path().join("vault2");
    fs::create_dir_all(&other).unwrap();
    let other = other.display().to_string();
    assert!(names(&read(&other)).is_empty() && done_lately(&restarted, &other).is_empty());
    still("back from another folder");
}

#[test]
fn an_index_file_without_the_tasks_lines_were_done_for_reads_as_it_did_in_1_0_0() {
    let rig = Rig::of_today("index-of-1-0-0", MarkdownOptions::default());
    rig.note("Log.md", &every_day("Stretch", clock::today()));
    let stretch = id_of(&rig.full(), "Stretch");
    rig.apply(&[Change::close(&stretch)]).unwrap();
    rig.note("Log.md", &rig.text("Log.md").replacen("Stretch", "Stretch and breathe", 1));
    rig.full();
    let index = rig.dir.path().join("cache").join(INDEX_FILE);
    let mut file: Value = serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
    assert!(file["folders"][0]["vault"].as_object_mut().unwrap().remove("completedFor").is_some());
    fs::write(&index, file.to_string()).unwrap();

    let restarted = rig.restart(MarkdownOptions::default());
    let first = run(restarted.sync(&rig.secret(), "*")).unwrap();
    assert_eq!(id_of(&first, "Stretch and breathe"), stretch, "without the index the new name would have made a new id");
    // Only the lines around it can say whose the done line is: not while the open one has another name.
    let done = done_lately(&restarted, &rig.secret());
    assert_eq!(done.len(), 1);
    assert_ne!(done[0].task.id, stretch);
    rig.note("Log.md", &rig.text("Log.md").replacen("Stretch and breathe", "Stretch", 1));
    run(restarted.sync(&rig.secret(), "*")).unwrap();
    assert_eq!(listed(&done_lately(&restarted, &rig.secret())), [(stretch.as_str(), "Stretch")]);
}

#[test]
fn a_repeating_task_ticked_in_obsidian_is_listed_under_the_open_line_right_above_it() {
    let rig = Rig::of_today("done-in-obsidian", MarkdownOptions::default());
    let today = clock::today();
    rig.note("Log.md", &(every_day("Stretch", today) + &every_day("Read", today)));
    let first = rig.full();
    let (stretch, read) = (id_of(&first, "Stretch"), id_of(&first, "Read"));
    rig.apply(&[Change::close(&read)]).unwrap();
    // The Tasks plugin writes the same two lines, but Tickpane has nothing to remember of them.
    let ticked = every_day("Stretch", today.add_days(1)) + &day_done("Stretch", today, today);
    rig.note("Log.md", &rig.text("Log.md").replacen(&every_day("Stretch", today), &ticked, 1));
    rig.full();
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch"), (read.as_str(), "Read")]);
    // Both open lines renamed: each done line is still known to be its task's.
    rig.note("Log.md", &rig.text("Log.md").replacen("- [ ] Stretch", "- [ ] Stretch and breathe", 1).replacen("- [ ] Read", "- [ ] Read a book", 1));
    rig.full();
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch"), (read.as_str(), "Read")]);
}

#[test]
fn a_repeating_task_done_here_twice_in_a_day_is_listed_twice_under_its_task() {
    let rig = Rig::of_today("done-twice", MarkdownOptions::default());
    let today = clock::today();
    let yesterday = today.add_days(-1);
    rig.note("Log.md", &every_day("Stretch", yesterday));
    let stretch = id_of(&rig.full(), "Stretch");
    // Yesterday's, then today's under another name, given to it here.
    let rename = Change::update(&stretch, Some("Stretch and breathe"), None, None, None).unwrap();
    let (_, refused) = rig.apply(&[Change::close(&stretch), rename, Change::close(&stretch)]).unwrap();
    assert!(refused.is_empty());
    let earlier = day_done("Stretch", yesterday, today);
    assert_eq!(rig.text("Log.md"), every_day("Stretch and breathe", today.add_days(1)) + &day_done("Stretch and breathe", today, today) + &earlier);
    let done = rig.done();
    assert_eq!(listed(&done), [(stretch.as_str(), "Stretch and breathe"), (stretch.as_str(), "Stretch")]);
    assert!(done[0].completed_at > done[1].completed_at, "each at its own time: {done:?}");
    // The later one is taken back, and the earlier one stays as it is.
    let (_, refused) = rig.apply(&[Change::uncomplete_occurrence(&stretch, &due(&today.to_string()))]).unwrap();
    assert!(refused.is_empty());
    assert_eq!(rig.text("Log.md"), every_day("Stretch and breathe", today) + &earlier);
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch")]);
}

#[test]
fn a_repeating_task_ticked_in_obsidian_twice_in_a_day_is_listed_twice_each_at_a_time_of_its_own() {
    let (rig, another) = (Rig::of_today("ticked-twice", MarkdownOptions::default()), Rig::of_today("ticked-twice-old", MarkdownOptions::default()));
    let today = clock::today();
    let (yesterday, tomorrow) = (today.add_days(-1), today.add_days(1));
    // As the Tasks plugin leaves it, each next occurrence above the one it followed.
    let text = every_day("Stretch", tomorrow) + &day_done("Stretch", today, today) + &day_done("Stretch", yesterday, today);
    let times = |what: &str, rig: &Rig| -> [u64; 2] {
        let stretch = id_of(&rig.full(), "Stretch");
        let done = rig.done();
        assert_eq!(listed(&done), [(stretch.as_str(), "Stretch"), (stretch.as_str(), "Stretch")], "{what}");
        assert_eq!(listed(&done), listed(&rig.done()), "{what}: read again");
        let times = [done[0].completed_at.unwrap(), done[1].completed_at.unwrap()];
        // The upper line, done last, is the later one, and both are on the day they were done.
        assert_eq!(times[0], times[1] + 1, "{what}");
        assert!(times.iter().all(|at| clock::local_date(*at) == today), "{what}: {times:?}");
        times
    };
    let old = clock::now_ms() - 3 * 24 * 3_600_000;
    let path = rig.note("Log.md", &text);
    let first = times("at the time the note was written", &rig);
    // They stay at that time, whatever the note's is later.
    written_at(&path, old);
    assert_eq!(times("with the note's time changed", &rig), first);
    // A note last written on another day (a sync client can keep an old time) says nothing of
    // when: the start of the day it is.
    written_at(&another.note("Log.md", &text), old);
    assert_eq!(times("from the start of the day", &another)[1], clock::local_midnight(today));
}

/// Sets when a note was last written (Unix ms), as an edit at that moment would.
fn written_at(path: &Path, ms: u64) {
    OpenOptions::new().write(true).open(path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_millis(ms)).unwrap();
}

/// What was done yesterday and today, each with its time, whatever the time of day is now.
fn since_yesterday(source: &MarkdownSource, secret: &str) -> Vec<(String, u64)> {
    let midnight = |days| clock::local_midnight(clock::today().add_days(days));
    let done = run(source.completed_between(secret, midnight(-1), midnight(1))).unwrap();
    done.into_iter().map(|each| (each.task.id, each.completed_at.unwrap())).collect()
}

#[test]
fn a_line_ticked_in_obsidian_keeps_the_time_it_was_first_given_when_the_note_is_written_again() {
    let rig = Rig::of_today("ticked-kept", MarkdownOptions::default());
    let today = clock::today();
    let (yesterday, tomorrow) = (today.add_days(-1), today.add_days(1));
    // Ticked in Obsidian yesterday at three.
    let three = clock::local_midnight(yesterday) + 15 * 3_600_000;
    let ticked = day_done("Stretch", yesterday, yesterday);
    written_at(&rig.note("Log.md", &(every_day("Stretch", today) + &ticked)), three);
    let stretch = id_of(&rig.full(), "Stretch");
    assert_eq!(since_yesterday(&rig.source, &rig.secret()), [(stretch.clone(), three)]);

    // The PC is restarted, and today's is ticked there too: the note is written again.
    let restarted = rig.restart(MarkdownOptions::default());
    let ticked = day_done("Stretch", today, today) + &ticked;
    let one = clock::local_midnight(today) + 60_000;
    written_at(&rig.note("Log.md", &(every_day("Stretch", tomorrow) + &ticked)), one);
    run(restarted.sync(&rig.secret(), "*")).unwrap();
    let both = [(stretch.clone(), one), (stretch.clone(), three)];
    assert_eq!(since_yesterday(&restarted, &rig.secret()), both);

    // Something else written in the note since: today's keeps its time as well.
    written_at(&rig.note("Log.md", &(every_day("Stretch", tomorrow) + &ticked + "\nSlept well.\n")), one + 60_000);
    run(restarted.sync(&rig.secret(), "*")).unwrap();
    assert_eq!(since_yesterday(&restarted, &rig.secret()), both);
}

#[test]
fn lines_ticked_on_one_day_keep_the_moments_that_tell_them_apart() {
    let rig = Rig::of_today("ticked-apart", MarkdownOptions::default());
    let today = clock::today();
    let yesterday = today.add_days(-1);
    let start = clock::local_midnight(yesterday);
    // Three days' of one task, all ticked yesterday, in a note that does not say when.
    let line = |days: i64| day_done("Stretch", yesterday.add_days(-days), yesterday);
    let note = |lines: &str| written_at(&rig.note("Log.md", &(every_day("Stretch", today) + lines)), start - 3 * 24 * 3_600_000);
    let times = || -> Vec<u64> {
        rig.full();
        since_yesterday(&rig.source, &rig.secret()).into_iter().map(|(_, at)| at - start).collect()
    };
    note(&(line(1) + &line(2)));
    assert_eq!(times(), [1, 0]);
    // One more on top of them: a moment of its own, and the others stay.
    note(&(line(0) + &line(1) + &line(2)));
    assert_eq!(times(), [2, 1, 0]);
    // The lowest one taken out of the note: the others do not move up.
    note(&(line(0) + &line(1)));
    assert_eq!(times(), [2, 1]);
}

#[test]
fn a_line_opened_again_and_ticked_later_is_given_the_later_time() {
    let rig = Rig::of_today("ticked-again", MarkdownOptions::default());
    let today = clock::today();
    let (open, done) = ("- [ ] Read\n".to_string(), format!("- [x] Read ✅ {today}\n"));
    let minute = |n: u64| clock::local_midnight(today) + n * 60_000;
    rig.note("Log.md", &open);
    let read = id_of(&rig.full(), "Read");
    let ticked_at = |ms: u64| {
        written_at(&rig.note("Log.md", &done), ms);
        rig.full();
        since_yesterday(&rig.source, &rig.secret())
    };
    assert_eq!(ticked_at(minute(1)), [(read.clone(), minute(1))]);
    // Opened again in Obsidian, and ticked there once more.
    rig.note("Log.md", &open);
    rig.full();
    assert_eq!(ticked_at(minute(2)), [(read.clone(), minute(2))]);
    // Opened again and done in Tickpane, taken back there, and then ticked in Obsidian.
    rig.note("Log.md", &open);
    rig.full();
    rig.apply(&[Change::close(&read)]).unwrap();
    assert!(since_yesterday(&rig.source, &rig.secret())[0].1.abs_diff(clock::now_ms()) < 60_000, "done just now");
    rig.apply(&[Change::uncomplete(&read)]).unwrap();
    assert_eq!(ticked_at(minute(3)), [(read, minute(3))]);
}

#[test]
fn a_repeating_task_undone_in_obsidian_and_ticked_again_is_given_the_later_time() {
    let today = clock::today();
    let open = every_day("Stretch", today);
    let (next, done) = (every_day("Stretch", today.add_days(1)), day_done("Stretch", today, today));
    let ticked = format!("{next}{done}");
    let minute = |n: u64| clock::local_midnight(today) + n * 60_000;
    // Alone in its note, and below the same task for the morning, which stays open.
    for above in [String::new(), format!("{open}\n## Evening\n")] {
        let rig = Rig::of_today("ticked-undone", MarkdownOptions::default());
        let save = |text: &str, at: u64| {
            written_at(&rig.note("Log.md", &format!("{above}{text}")), at);
            rig.full()
        };
        let saved = |text: &str, at: u64| {
            save(text, at);
            since_yesterday(&rig.source, &rig.secret())
        };
        let stretch = save(&open, minute(0)).tasks.last().unwrap().id.clone();
        assert_eq!(saved(&ticked, minute(1)), [(stretch.clone(), minute(1))]);
        // Undoing the tick takes the done line out of the note, and the next one writes the same line again.
        assert_eq!(saved(&open, minute(2)), []);
        assert_eq!(saved(&ticked, minute(3)), [(stretch.clone(), minute(3))]);
        // Cut out, and pasted under a heading after the note was saved without it, it is not ticked again.
        assert_eq!(saved(&next, minute(4)), []);
        assert_eq!(saved(&format!("{next}\n## Done\n{done}"), minute(5)), [(stretch, minute(3))]);
    }
}

#[test]
fn a_task_taken_back_here_and_then_ticked_in_obsidian_is_given_the_later_time() {
    let today = clock::today();
    let tomorrow = today.add_days(1);
    let three = clock::local_midnight(today) + 3 * 60_000;
    // Done a day early, one that counts from the day it is done is due on the same day again.
    for rule in ["every day", "every day when done"] {
        let rig = Rig::of_today("taken-back-ticked", MarkdownOptions::default());
        let open = format!("- [ ] Water 🔁 {rule} 📅 {tomorrow}\n");
        rig.note("Log.md", &open);
        let water = id_of(&rig.full(), "Water");
        rig.apply(&[Change::close(&water)]).unwrap();
        let ticked = rig.text("Log.md");
        assert_eq!(since_yesterday(&rig.source, &rig.secret()).len(), 1);
        let (_, refused) = rig.apply(&[Change::uncomplete_occurrence(&water, &due(&tomorrow.to_string()))]).unwrap();
        assert!(refused.is_empty() && rig.text("Log.md") == open, "{rule}");
        // The engine hides the completion taken back by its time, so this one must have its own.
        written_at(&rig.note("Log.md", &ticked), three);
        rig.full();
        assert_eq!(since_yesterday(&rig.source, &rig.secret()), [(water, three)], "{rule}");
    }
}

#[test]
fn after_a_restart_a_new_tick_does_not_take_the_time_of_a_line_that_is_gone() {
    let today = clock::today();
    let yesterday = today.add_days(-1);
    let minute = |day: Date, n: u64| clock::local_midnight(day) + n * 60_000;
    let next = every_day("Stretch", today.add_days(1));
    let again = every_day("Stretch", today.add_days(2)) + &day_done("Stretch", today.add_days(1), today);
    let first = day_done("Stretch", today, today);
    let old = day_done("Stretch", yesterday, yesterday);
    // The line that is listed, then gone before the restart; the note after it, and the time that is right.
    for (line, on, after, at) in [
        // Another tick of the same day.
        (&first, minute(today, 1), again.clone(), minute(today, 2)),
        // Yesterday's line itself, back in its place: still the same completion.
        (&old, minute(yesterday, 900), format!("{next}{old}"), minute(yesterday, 900)),
    ] {
        let rig = Rig::of_today("gone-and-restarted", MarkdownOptions::default());
        written_at(&rig.note("Log.md", &format!("{next}{line}")), on);
        let stretch = id_of(&rig.full(), "Stretch");
        assert_eq!(since_yesterday(&rig.source, &rig.secret()), [(stretch.clone(), on)]);
        rig.note("Log.md", &next);
        rig.full();
        assert_eq!(since_yesterday(&rig.source, &rig.secret()), []);
        let restarted = rig.restart(MarkdownOptions::default());
        written_at(&rig.note("Log.md", &after), minute(today, 2));
        run(restarted.sync(&rig.secret(), "*")).unwrap();
        assert_eq!(since_yesterday(&restarted, &rig.secret()), [(stretch, at)]);
    }
}

#[test]
fn what_was_done_here_stays_the_same_completion_wherever_its_line_is_put() {
    let today = clock::today();
    let tomorrow = today.add_days(1);
    // Done a day early, the second one is due on the same day again.
    let water = format!("- [ ] Water 🔁 every day when done 📅 {tomorrow}\n");
    let next = every_day("Stretch", tomorrow) + &water;
    let called = format!("- [x] Call ✅ {today}\n");
    let done = day_done("Stretch", today, today) + &format!("- [x] Water 🔁 every day when done 📅 {tomorrow} ✅ {today}\n{called}");
    let under_a_bullet = format!("- Done\n\t{}", done.trim_end().replace('\n', "\n\t"));
    let log = |text: String| vec![("Log.md", text)];
    let edits = [
        ("under a heading", vec![log(format!("{next}\n## Done\n{done}"))]),
        ("there, after a save without them", vec![log(format!("{next}\n## Done\n")), log(format!("{next}\n## Done\n{done}"))]),
        ("in another note", vec![vec![("Log.md", next.clone()), ("Archive.md", done.clone())]]),
        ("there, after a save without them", vec![log(next.clone()), vec![("Archive.md", done.clone())]]),
        ("under a bullet there, after a save without them", vec![log(next.clone()), vec![("Archive.md", under_a_bullet)]]),
    ];
    for (what, saves) in &edits {
        let rig = Rig::of_today("done-here-moved", MarkdownOptions::default());
        rig.note("Log.md", &(every_day("Stretch", today) + &water + "- [ ] Call\n"));
        let first = rig.full();
        let call = id_of(&first, "Call");
        rig.apply(&[Change::close(&id_of(&first, "Stretch")), Change::close(&id_of(&first, "Water")), Change::close(&call)]).unwrap();
        let sorted = || {
            let mut done: Vec<(String, u64)> = rig.done().into_iter().map(|each| (each.task.id, each.completed_at.unwrap())).collect();
            done.sort();
            done
        };
        let before = sorted();
        assert_eq!(before.len(), 3);
        for save in saves {
            for (note, text) in save {
                rig.note(note, text);
            }
            rig.full();
            rig.done();
        }
        assert_eq!(sorted(), before, "{what}");
        // The one that does not repeat is still taken back from here, where it is now.
        rig.apply(&[Change::uncomplete(&call)]).unwrap();
        let (note, _) = saves.last().unwrap().last().unwrap();
        assert!(rig.text(note).contains("- [ ] Call"), "{what}: {}", rig.text(note));
    }
}

#[test]
fn lines_done_in_the_same_words_keep_their_ids_in_a_renamed_note() {
    let rig = Rig::of_today("renamed-twins", MarkdownOptions::default());
    let today = clock::today();
    let names = ["A", "B", "C"];
    for (at, name) in (1..).zip(names) {
        written_at(&rig.note(&format!("{name}.md"), &format!("- [x] Call ✅ {today}\n").repeat(2)), clock::local_midnight(today) + at * 60_000);
    }
    let ids = |folder: &str| {
        rig.full();
        assert_eq!(rig.done().len(), 6);
        let state = rig.source.shared.lock();
        let notes = &state.vault.as_ref().unwrap().notes;
        names.map(|name| notes[&format!("{folder}{}.md", name.to_lowercase())].note.tasks.iter().map(|task| task.id.clone()).collect::<Vec<_>>())
    };
    let before = ids("");
    fs::create_dir(rig.vault().join("Old")).unwrap();
    for name in names {
        fs::rename(rig.vault().join(format!("{name}.md")), rig.vault().join("Old").join(format!("{name}.md"))).unwrap();
    }
    assert_eq!(ids("old/"), before);
}

/// A repeating task's notes, changed step by step as they would be in Obsidian.
#[derive(Clone)]
struct Played {
    /// "Log.md": the open line and what is under it, then a heading "Done".
    log: Vec<String>,
    archive: Vec<String>,
    cut: Option<String>,
    /// Each tick not undone: its done line, and when it was made.
    ticks: Vec<(String, u64)>,
    name: String,
    due: Date,
    now: u64,
}

impl Played {
    fn new() -> Played {
        let yesterday = clock::today().add_days(-1);
        let name = "Stretch".to_string();
        let log = vec![every_day(&name, yesterday), "- [ ] Read\n".into(), "\n## Done\n".into()];
        let now = clock::local_midnight(yesterday) + 9 * 3_600_000;
        Played { log, archive: Vec::new(), cut: None, ticks: Vec::new(), name, due: yesterday, now }
    }

    fn open_line(&mut self, days: i64) -> String {
        self.due = self.due.add_days(days);
        every_day(&self.name, self.due)
    }

    /// Makes one step; which notes are saved for it, or None when it cannot be made now.
    fn step(&mut self, step: char, last: Option<char>) -> Option<&'static [&'static str]> {
        self.now += 600_000;
        let open = self.log.iter().position(|line| line.starts_with("- [ ] Stretch")).unwrap();
        let newest = self.ticks.last().map(|(line, _)| line.clone());
        let take = |lines: &mut Vec<String>| {
            let at = lines.iter().position(|line| Some(line) == newest.as_ref())?;
            Some(lines.remove(at))
        };
        match step {
            // Ticked: the next one goes above the done line.
            't' => {
                let done = day_done(&self.name, self.due, clock::local_date(self.now));
                self.log[open] = done.clone();
                self.ticks.push((done, self.now));
                let next = self.open_line(1);
                self.log.insert(open, next);
                Some(&["Log.md"])
            }
            // The tick just made is undone.
            'u' => {
                self.ticks.pop().filter(|_| last == Some('t'))?;
                self.log.remove(open + 1);
                self.log[open] = self.open_line(-1);
                Some(&["Log.md"])
            }
            'r' => {
                self.name.push_str(" more");
                self.log[open] = self.open_line(0);
                Some(&["Log.md"])
            }
            's' => {
                self.log.insert(open + 1, "    - [ ] Warm up\n".into());
                Some(&["Log.md"])
            }
            // The newest done line put under the heading, or into another note.
            'h' => {
                let line = take(&mut self.log)?;
                self.log.push(line);
                Some(&["Log.md"])
            }
            'a' => {
                let line = take(&mut self.log)?;
                self.archive.push(line);
                Some(&["Log.md", "Archive.md"])
            }
            // The same with a save in between: cut, and pasted there.
            'x' if self.cut.is_some() => None,
            'x' => {
                self.cut = Some(take(&mut self.log)?);
                Some(&["Log.md"])
            }
            'p' => {
                self.log.push(self.cut.take()?);
                Some(&["Log.md"])
            }
            // Under a bullet there.
            'q' => {
                self.archive.push(format!("- Stretching\n\t{}", self.cut.take()?));
                Some(&["Archive.md"])
            }
            // Tickpane is started again; a line that is cut then is not known any more.
            'z' => self.cut.is_none().then_some(&[]),
            // The next morning.
            'd' => {
                let tomorrow = clock::local_date(self.now).add_days(1);
                self.now = clock::local_midnight(tomorrow) + 8 * 3_600_000;
                Some(&[])
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn whatever_is_made_of_a_note_in_obsidian_each_tick_is_listed_once_when_it_was_made() {
    const STEPS: usize = 4;
    const HOUR: u64 = 3_600_000;
    let rig = Rig::new("ticked-model");
    let rules = rig.source.shared.lock().rules.clone();
    // The notes that were saved are read, and what is done is asked for, as after each save.
    let read = |notes: &Played, saved: &[&str], mut vault: Vault| {
        let now = clock::ms_to_filetime(notes.now);
        for note in saved {
            let text = if *note == "Log.md" { notes.log.concat() } else { notes.archive.concat() };
            vault.index_text(note, &text, text.len() as u64, now, now, &rules, &HashMap::new(), None);
        }
        rig.source.shared.lock().vault = Some(vault);
        let done = run(rig.source.completed_between(&rig.secret(), notes.now - 36 * HOUR, notes.now + HOUR)).unwrap();
        let mut listed: Vec<(String, u64)> = done.into_iter().map(|each| (each.task.id, each.completed_at.unwrap())).collect();
        listed.sort();
        (listed, rig.source.shared.lock().vault.clone().unwrap())
    };
    let notes = Played::new();
    let (_, vault) = read(&notes, &["Log.md"], Vault::new(rig.vault()));
    let stretch = vault.notes["log.md"].note.tasks[0].id.clone();
    let (mut runs, mut played, mut wrong) = (vec![(String::new(), notes, vault)], 0, Vec::new());
    while let Some((before, notes, vault)) = runs.pop() {
        for step in "turshaxpqdz".chars() {
            let mut notes = notes.clone();
            let Some(saved) = notes.step(step, before.chars().last()) else { continue };
            // Tickpane started again: what the index file keeps.
            let vault = if step == 'z' { Vault::from_saved(rig.vault(), vault.saved()) } else { vault.clone() };
            let (listed, vault) = read(&notes, saved, vault);
            let there = |line: &String, at: u64| notes.cut.as_ref() != Some(line) && at >= notes.now - 36 * HOUR;
            let expected: Vec<(String, u64)> = notes.ticks.iter().filter(|(line, at)| there(line, *at)).map(|(_, at)| (stretch.clone(), *at)).collect();
            let steps = format!("{before}{step}");
            played += 1;
            if listed != expected {
                wrong.push(format!("{steps}: {listed:?}, not {expected:?}"));
            } else if steps.len() < STEPS {
                runs.push((steps, notes, vault));
            }
        }
    }
    assert!(wrong.is_empty() && played > 1_000, "{} of {played}: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
}

#[test]
fn a_done_line_edited_since_stays_its_task_s_as_long_as_it_repeats() {
    let rig = Rig::of_today("done-line-edited", MarkdownOptions::default());
    let today = clock::today();
    let next = today.add_days(1);
    rig.note("Log.md", &every_day("Stretch", today));
    let stretch = id_of(&rig.full(), "Stretch");
    rig.apply(&[Change::close(&stretch)]).unwrap();
    rig.note("Log.md", &(every_day("Stretch", next) + &day_done("Stretch for an hour", today, today)));
    rig.full();
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch for an hour")]);

    // The rule taken out of both lines, and the open one done here: two tasks done for good. The
    // engine reopens such a one by the id it is listed under, so they must not share one.
    rig.note("Log.md", &format!("- [ ] Stretch 📅 {next}\n- [x] Stretch 📅 {today} ✅ {today}\n"));
    rig.full();
    rig.apply(&[Change::close(&stretch)]).unwrap();
    let done = rig.done();
    let own = done[1].task.id.clone();
    assert_eq!(listed(&done), [(stretch.as_str(), "Stretch"), (own.as_str(), "Stretch")]);
    assert_ne!(own, stretch);
    rig.apply(&[Change::uncomplete(&own)]).unwrap();
    assert_eq!(rig.text("Log.md"), format!("- [x] Stretch 📅 {next} ✅ {today}\n- [ ] Stretch 📅 {today}\n"));
    // Done again, now for itself: no other task is remembered with it.
    rig.apply(&[Change::close(&own)]).unwrap();
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch"), (own.as_str(), "Stretch")]);
    assert!(rig.source.shared.lock().vault.as_ref().unwrap().completed_for.is_empty());
}

#[test]
fn a_completion_stays_its_task_s_when_the_open_line_loses_the_tag_of_the_filter() {
    let rig = Rig::of_today("done-tag-filter", MarkdownOptions { tag_filter: "#task".into(), ..MarkdownOptions::default() });
    let today = clock::today();
    rig.note("Log.md", &every_day("Stretch #task", today));
    let stretch = id_of(&rig.full(), "Stretch");
    rig.apply(&[Change::close(&stretch)]).unwrap();
    // The open line, the first, is no task for Tickpane any more; the done one still is.
    rig.note("Log.md", &rig.text("Log.md").replacen(" #task", "", 1));
    assert!(names(&rig.full()).is_empty());
    assert_eq!(listed(&rig.done()), [(stretch.as_str(), "Stretch")]);
    let written = rig.bytes("Log.md");
    let back = Change::uncomplete_occurrence(&stretch, &due(&today.to_string()));
    let (_, refused) = rig.apply(std::slice::from_ref(&back)).unwrap();
    assert_eq!(refusal(&refused, &back), GONE);
    assert_eq!(rig.bytes("Log.md"), written);
}

#[test]
fn which_task_a_line_was_done_for_is_forgotten_together_with_when() {
    let rig = Rig::of_today("done-for-forgotten", MarkdownOptions::default());
    rig.note("Log.md", &(every_day("Stretch", clock::today()) + "- [ ] Read\n"));
    let first = rig.full();
    let index = rig.dir.path().join("cache").join(INDEX_FILE);
    // How many of each the index file has; None when the field is not there.
    let kept = || {
        let file: Value = serde_json::from_str(&fs::read_to_string(&index).unwrap()).unwrap();
        ["completedAt", "completedFor"].map(|field| file["folders"][0]["vault"][field].as_object().map(|all| all.len()))
    };
    // A task done for good is its own done line.
    rig.apply(&[Change::close(&id_of(&first, "Read"))]).unwrap();
    assert_eq!(kept(), [Some(1), None]);
    rig.apply(&[Change::close(&id_of(&first, "Stretch"))]).unwrap();
    assert_eq!(kept(), [Some(2), Some(1)]);
    let save_after = |ms: u64| {
        let mut state = rig.source.shared.lock();
        state.vault.as_mut().unwrap().unsaved = true;
        state.save(&index, clock::now_ms() + ms);
    };
    // Both lines are out of the note, and still known should they turn up again.
    rig.note("Log.md", &every_day("Stretch", clock::today().add_days(1)));
    rig.full();
    let lost = || rig.source.shared.lock().vault.as_ref().unwrap().lost.len();
    save_after(COMPLETED_KEPT_MS - 60_000);
    assert_eq!((kept(), lost()), ([Some(2), Some(1)], 2));
    save_after(COMPLETED_KEPT_MS);
    assert_eq!((kept(), lost()), ([Some(0), None], 0));
}

#[test]
fn a_task_opens_its_note_in_obsidian() {
    let rig = Rig::new("links");
    rig.note("Daily notes/Plătește & #1.md", "- [ ] Pay\n");
    let id = id_of(&rig.full(), "Pay");
    let link = rig.source.task_link(&id, true).unwrap();
    let path = rig.vault().join("Daily notes").join("Plătește & #1.md").display().to_string();
    let expected: String = path.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect();
    assert_eq!(link, format!("obsidian://open?path={expected}"));
    assert!(!link.contains(' ') && !link.contains('&') && !link.contains('#'));
    // The link checker lets it through as it is.
    assert_eq!(crate::links::checked(&link, Some("obsidian")).unwrap().as_str(), link);
    assert_eq!(rig.source.task_link(&id, false).unwrap_err(), "Obsidian is not installed. Open “Plătește & #1.md” in your notes app.");
    assert_eq!(rig.source.task_link("md-0000000000000000", true).unwrap_err(), "That task is no longer in your notes.");
    assert_eq!(rig.source.app_scheme(), Some("obsidian"));
}

#[test]
fn only_a_readable_folder_is_connected_and_a_test_run_opens_only_its_test_folder() {
    let dir = TestDir::new("folders");
    let inside = dir.path().join("vaults").join("basic");
    let outside = dir.path().join("elsewhere");
    fs::create_dir_all(&inside).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let cache = dir.path().join("cache");
    let limited = MarkdownSource::new(cache.clone(), MarkdownOptions::default(), Folders::inside(Some(dir.path().join("vaults"))));
    assert!(run(limited.check(&inside.display().to_string())).unwrap().is_some());
    assert_eq!(limited.test_root(), Some(dir.path().join("vaults").display().to_string()));
    match run(limited.check(&outside.display().to_string())) {
        Err(ApiError::Setup(message)) => assert_eq!(message, OUTSIDE_TEST_FOLDER),
        other => panic!("{other:?}"),
    }
    // A way out of the test folder by `..` is outside too.
    let sneaky = dir.path().join("vaults").join("..").join("elsewhere");
    assert!(matches!(run(limited.check(&sneaky.display().to_string())), Err(ApiError::Setup(_))));
    // A test run without a test folder opens none.
    let none = MarkdownSource::new(cache.clone(), MarkdownOptions::default(), Folders::inside(None));
    match run(none.check(&inside.display().to_string())) {
        Err(ApiError::Setup(message)) => assert_eq!(message, NO_FOLDER_FOR_TESTS),
        other => panic!("{other:?}"),
    }
    // Any run: not a drive, not a relative path, not a folder that is not there.
    let open = MarkdownSource::new(cache, MarkdownOptions::default(), Folders::open());
    assert!(open.test_root().is_none());
    assert!(matches!(run(open.check(r"C:\")), Err(ApiError::Setup(message)) if message == DRIVE));
    assert!(matches!(run(open.check("vaults/basic")), Err(ApiError::Unauthorized)));
    let missing = dir.path().join("missing").display().to_string();
    assert!(matches!(run(open.check(&missing)), Err(ApiError::Unauthorized)));
    // Once connected, a folder that went (a drive unplugged) is out of reach for now.
    assert!(matches!(run(open.sync(&missing, "*")), Err(ApiError::Network(_))));
    let file = dir.write("a-file.md", "x").display().to_string();
    assert!(matches!(run(open.check(&file)), Err(ApiError::Unauthorized)));
}

#[test]
fn options_are_checked_and_what_cannot_be_used_is_said() {
    let fine = checked_options(MarkdownOptions {
        inbox: r" .\Inbox\Tasks.md ".into(),
        heading: "## Inbox ".into(),
        ignore: vec!["Archive/\nTemplates/".into(), "  ".into()],
        tag_filter: "task".into(),
    })
    .unwrap();
    assert_eq!(fine, MarkdownOptions { inbox: "Inbox/Tasks.md".into(), heading: "Inbox".into(), ignore: vec!["Archive/".into(), "Templates/".into()], tag_filter: "#task".into() });
    for inbox in ["", "Tasks.txt", "../Tasks.md", "C:/Tasks.md", r"\Tasks.md", ".hidden/Tasks.md", "a//b.md", "what?.md", ".md"] {
        assert_eq!(checked_options(MarkdownOptions { inbox: inbox.into(), ..MarkdownOptions::default() }).unwrap_err(), BAD_INBOX, "{inbox:?}");
    }
    for tag in ["two words", "#", "123", "a,b"] {
        assert_eq!(checked_options(MarkdownOptions { tag_filter: tag.into(), ..MarkdownOptions::default() }).unwrap_err(), BAD_TAG, "{tag:?}");
    }
    assert!(checked_options(MarkdownOptions { heading: "one\ntwo".into(), ..MarkdownOptions::default() }).is_err());
    // An unreadable pattern is said, and the rest work.
    let source = MarkdownSource::new(PathBuf::from("unused"), MarkdownOptions::default(), Folders::open());
    source.set_options(MarkdownOptions { ignore: vec!["!keep.md".into(), "Archive/".into()], ..MarkdownOptions::default() }).unwrap();
    assert_eq!(source.problems(), ["The ignore pattern “!keep.md” cannot be read, so it ignores nothing."]);
    assert!(source.set_options(MarkdownOptions { inbox: "../x.md".into(), ..MarkdownOptions::default() }).is_err());
    assert_eq!(source.options().ignore, ["!keep.md", "Archive/"], "a refused change leaves the options as they were");
    // A settings file edited by hand to an inbox that cannot be used: the default one, and a word.
    let odd = MarkdownSource::new(PathBuf::from("unused"), MarkdownOptions { inbox: "../x.md".into(), ..MarkdownOptions::default() }, Folders::open());
    assert_eq!(odd.problems(), ["The inbox note in the settings cannot be used, so new tasks go to Tickpane.md."]);
    let ui = odd.ui(Some(r"D:\Notes".into()));
    assert_eq!(serde_json::to_value(&ui).unwrap()["options"]["tagFilter"], "");
    assert_eq!(serde_json::to_value(&ui).unwrap()["folder"], r"D:\Notes");
    assert!(serde_json::to_value(&ui).unwrap().get("testRoot").is_some());
}

#[test]
fn notes_that_cannot_be_read_are_counted_and_the_report_names_nothing() {
    let rig = Rig::new("problems");
    rig.note("Secret project/Plans for Ana.md", "- [ ] Buy a present for Ana\n");
    rig.dir.write_bytes("vault/Latin.md", b"- [ ] caf\xe9\n");
    rig.dir.write_bytes("vault/Big.md", &vec![b'x'; (files::MAX_NOTE_BYTES + 1) as usize]);
    rig.full();
    let problems = rig.source.problems();
    assert!(problems.contains(&"1 note is larger than 8 MB and is not read.".to_string()), "{problems:?}");
    assert!(problems.contains(&"1 note is not UTF-8 text and is not read.".to_string()), "{problems:?}");
    let report = rig.source.report().to_string();
    for private in ["Ana", "Secret", "Plans", "present", "vault", "unit", "Latin"] {
        assert!(!report.contains(private), "{private} in {report}");
    }
    assert_eq!(rig.source.report()["notes"], 1);
    assert_eq!(rig.source.report()["tooBig"], 1);
    // The index file holds the tasks (as the cache does), in the cache folder only.
    assert!(rig.dir.path().join("cache").join(INDEX_FILE).exists());
}

#[test]
fn forgetting_the_folder_removes_what_the_index_kept_of_it() {
    let rig = Rig::new("forget");
    rig.note("A.md", "- [ ] a\n");
    rig.full();
    let index = rig.dir.path().join("cache").join(INDEX_FILE);
    assert!(index.exists());
    assert_eq!(run(rig.source.forget_account(Some(&rig.secret()))), Ok(None));
    assert!(!index.exists());
    assert!(rig.source.shared.lock().vault.is_none());
    // The notes themselves are untouched.
    assert_eq!(rig.text("A.md"), "- [ ] a\n");
}

#[test]
fn an_edit_in_the_folder_wakes_the_engine_after_a_read() {
    let rig = Rig::new("waker");
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    rig.source.set_waker(Arc::new(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    }));
    let note = rig.note("A.md", "- [ ] a\n");
    rig.full();
    fs::write(&note, "- [ ] a changed\n").unwrap();
    let began = Instant::now();
    while count.load(Ordering::SeqCst) == 0 {
        assert!(began.elapsed() < Duration::from_secs(10), "the edit woke nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(rig.source.report()["watching"].as_bool().unwrap());
}

// ---------------------------------------------------------------------------
// Speed

/// 5,000 notes with 25,000 tasks: the first read, a restart with the index,
/// and a read with nothing changed. `cargo test --offline -- --ignored --nocapture speed`
#[test]
#[ignore]
fn speed_of_a_vault_of_five_thousand_notes() {
    let rig = Rig::new("speed");
    for folder in 0..50 {
        for note in 0..100 {
            let mut text = format!("# Note {folder}-{note}\n\nSome words about the day.\n\n## Tasks\n");
            for task in 0..5 {
                let due = Date::new(2026, 11, 1 + ((folder + note + task) % 28) as u8).unwrap();
                text.push_str(&format!("- [ ] Task {task} of note {note} #tag{} 📅 {due}\n", task % 3));
            }
            text.push_str("\nMore text after the tasks.\n");
            rig.old_note(&format!("Folder {folder}/Note {note}.md"), &text);
        }
    }
    let began = Instant::now();
    let first = rig.full();
    let first_ms = began.elapsed().as_millis();
    assert_eq!(first.tasks.len(), 25_000);

    drop(rig.source.shared.lock().vault.take());
    let restarted = rig.restart(MarkdownOptions::default());
    let began = Instant::now();
    let after_restart = run(restarted.sync(&rig.secret(), "*")).unwrap();
    let restart_ms = began.elapsed().as_millis();
    assert_eq!(after_restart.tasks.len(), 25_000);
    assert_eq!(restarted.report()["lastReadNotes"], 0);

    let began = Instant::now();
    let quiet = run(restarted.sync(&rig.secret(), &after_restart.sync_token)).unwrap();
    let quiet_ms = began.elapsed().as_millis();
    assert!(quiet.tasks.is_empty());

    // One note edited.
    rig.note("Folder 7/Note 7.md", "- [ ] Only this one now\n");
    let began = Instant::now();
    let edited = run(restarted.sync(&rig.secret(), &quiet.sync_token)).unwrap();
    let edit_ms = began.elapsed().as_millis();
    assert_eq!(edited.tasks.len(), 6);
    println!("SPEED 5000 notes / 25000 tasks: first read {first_ms} ms, restart with the index {restart_ms} ms, nothing changed {quiet_ms} ms, one note edited {edit_ms} ms");
}
