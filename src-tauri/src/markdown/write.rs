//! Changes to a note, worked out on its text: find the task's line again,
//! change only that line (or, for a repeating task, add the one line of its
//! next occurrence above it), and check that the note reads as before but for
//! that. Every other byte stays: the byte-order mark, each line's own ending,
//! trailing spaces, tabs, lines that are not tasks.
//!
//! The text is the note as it is on disk now. When it changed since the
//! index read it, the task's line is found again by its exact text; when it
//! is gone, or there are several such lines, nothing is changed and the user
//! is told.

use std::collections::HashMap;

use super::date::Date;
use super::index::{self, has_tag, line_spans, series_key, LineSpan};
use super::line::{self, DateField, LineEdit, Priority, Status};
use super::recur;
use crate::source::ChangeKind;

/// Where the index last saw the task.
pub struct Target<'a> {
    /// Its note, inside the notes folder, for the words of a refusal.
    pub relative: &'a str,
    pub line: usize,
    pub text: &'a str,
    pub id: &'a str,
}

/// A change worked out.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The note's new text, and the ids of the lines written.
    Written(Edited),
    /// The note is as asked already (a task done there already).
    Nothing,
    /// Not made, for this reason: a sentence for the user.
    Refused(String),
}

#[derive(Debug, PartialEq)]
pub struct Edited {
    pub text: String,
    /// The ids the written lines have, by line number in the new text.
    pub pinned: HashMap<usize, String>,
    /// The lines completed, by line number in the new text.
    pub completed: Vec<usize>,
}

/// What became of the lines: `Replace` one, `Insert` one above another, or
/// `Remove` one (and replace the one after it).
enum Splice {
    Replace { line: usize, with: String },
    InsertAbove { line: usize, new: String, replace_with: String },
    RemoveAndReplaceNext { line: usize, next_with: String },
}

fn name_of(relative: &str) -> &str {
    relative.rsplit('/').next().unwrap_or(relative)
}

/// The line, found where the index saw it or, when the note changed since,
/// by its text alone: once, or not at all.
pub fn locate(text: &str, target: &Target, tag_filter: Option<&str>) -> Result<usize, String> {
    let scan = index::scan(text, tag_filter);
    if scan.tasks.iter().any(|task| task.line == target.line && task.text == target.text) {
        return Ok(target.line);
    }
    let same: Vec<usize> = scan.tasks.iter().filter(|task| task.text == target.text).map(|task| task.line).collect();
    let name = name_of(target.relative);
    match same.as_slice() {
        [line] => Ok(*line),
        [] => Err(format!("The task's line in “{name}” was changed or removed since Tickpane read it, so nothing was written. It shows as it is now after the next read.")),
        _ => Err(format!("The task's line is in “{name}” more than once now, so Tickpane cannot tell which to change, and nothing was written.")),
    }
}

/// Works out one change of the engine on a note's text.
pub fn change(text: &str, target: &Target, kind: &ChangeKind, today: Date, tag_filter: Option<&str>, fresh_id: &dyn Fn() -> String) -> Outcome {
    let line_number = match locate(text, target, tag_filter) {
        Ok(line) => line,
        Err(reason) => return Outcome::Refused(reason),
    };
    let spans = line_spans(text);
    let span = spans[line_number];
    let current = &text[span.start..span.end];
    let Some(task) = line::parse_task_line(current) else {
        return Outcome::Refused(line::EditError::NotATask.message());
    };
    let open = task.status == Status::Open;
    let mut pinned = HashMap::new();
    let mut completed = Vec::new();
    let splice = match kind {
        ChangeKind::Close { .. } => {
            if !open {
                return Outcome::Nothing;
            }
            if task.recurrence.is_none() && dangling_repeat(&task.content) {
                return Outcome::Refused(EMPTY_RULE.to_string());
            }
            if task.recurrence.is_some() {
                match recur::complete_repeating(current, today) {
                    Ok((next, done)) => {
                        pinned.insert(line_number, target.id.to_string());
                        pinned.insert(line_number + 1, fresh_id());
                        completed.push(line_number + 1);
                        Splice::InsertAbove { line: line_number, new: next, replace_with: done }
                    }
                    Err(reason) => return Outcome::Refused(reason),
                }
            } else {
                match line::edit_line(current, &[LineEdit::Complete { on: today }]) {
                    Ok(done) => {
                        pinned.insert(line_number, target.id.to_string());
                        completed.push(line_number);
                        Splice::Replace { line: line_number, with: done }
                    }
                    Err(error) => return Outcome::Refused(error.message()),
                }
            }
        }
        ChangeKind::Update { content, description, priority, due, .. } => {
            if description.is_some() {
                return Outcome::Refused("Notes keep no description for a task, so it was not changed.".to_string());
            }
            let mut edits = Vec::new();
            if let Some(content) = content {
                edits.push(LineEdit::SetContent(content.clone()));
            }
            if let Some(level) = priority {
                edits.push(LineEdit::SetPriority(Priority::for_level(*level, task.priority)));
            }
            if let Some(due) = due {
                // The date the widget shows is the due date, else the scheduled
                // one, else a repeating task's start date (`index::due_of`): that one changes.
                let repeats = task.recurrence.as_deref().is_some_and(|rule| !rule.is_empty());
                let field = match (task.due, task.scheduled, task.start) {
                    (None, Some(_), _) => DateField::Scheduled,
                    (None, None, Some(_)) if repeats => DateField::Start,
                    _ => DateField::Due,
                };
                match due {
                    None if task.date(field).is_none() => {}
                    None => edits.push(LineEdit::SetDate { field, date: None }),
                    Some(due) => match due.date.get(..10).and_then(Date::parse) {
                        Some(date) => edits.push(LineEdit::SetDate { field, date: Some(date) }),
                        None => return Outcome::Refused("That date could not be read.".to_string()),
                    },
                }
            }
            if edits.is_empty() {
                return Outcome::Nothing;
            }
            match line::edit_line(current, &edits) {
                Ok(edited) if edited == current => return Outcome::Nothing,
                Ok(edited) => {
                    let keeps_filter = line::parse_task_line(&edited).is_some_and(|task| has_tag(&task, tag_filter));
                    if !keeps_filter {
                        let tag = tag_filter.unwrap_or_default();
                        return Outcome::Refused(format!("The name must keep the tag #{tag}, or the line would stop being a task for Tickpane."));
                    }
                    pinned.insert(line_number, target.id.to_string());
                    Splice::Replace { line: line_number, with: edited }
                }
                Err(error) => return Outcome::Refused(error.message()),
            }
        }
        ChangeKind::Move { .. } => return Outcome::Refused("Move the line to another note in Obsidian.".to_string()),
        ChangeKind::Uncomplete { .. } => {
            if open {
                return Outcome::Nothing;
            }
            match line::edit_line(current, &[LineEdit::Reopen]) {
                Ok(reopened) => {
                    pinned.insert(line_number, target.id.to_string());
                    Splice::Replace { line: line_number, with: reopened }
                }
                Err(error) => return Outcome::Refused(error.message()),
            }
        }
        ChangeKind::UncompleteOccurrence { due, .. } => {
            let cannot = || {
                Outcome::Refused(format!(
                    "This completion cannot be taken back from here: the lines in “{}” are not as Tickpane left them. Take it back in Obsidian.",
                    name_of(target.relative)
                ))
            };
            let Some(date) = due.date.get(..10).and_then(Date::parse) else {
                return Outcome::Refused("That date could not be read.".to_string());
            };
            let scan = index::scan(text, tag_filter);
            let Some(next) = scan.tasks.iter().find(|each| each.line == line_number + 1) else {
                return cannot();
            };
            let below = &next.task;
            // The date the engine knew the done occurrence by (`index::due_of`).
            let reference = below.due.or(below.scheduled).or(below.start).map(|field| field.date);
            let fits = open
                && task.recurrence.is_some()
                && below.status == Status::Done
                && below.done.is_some()
                && series_key(below) == series_key(&task)
                && reference == Some(date);
            if !fits {
                return cannot();
            }
            match line::edit_line(&next.text, &[LineEdit::Reopen]) {
                Ok(reopened) => {
                    // The open line must be the very one completing the reopened line inserted
                    // that day: one changed since (in Obsidian, say) is the user's, and stays.
                    let Some(done_on) = below.done.map(|field| field.date) else {
                        return cannot();
                    };
                    let inserted = recur::complete_repeating(&reopened, done_on).ok().map(|(next, _)| next);
                    if inserted.as_deref() != Some(current) {
                        return cannot();
                    }
                    pinned.insert(line_number, target.id.to_string());
                    Splice::RemoveAndReplaceNext { line: line_number, next_with: reopened }
                }
                Err(error) => return Outcome::Refused(error.message()),
            }
        }
    };
    match apply(text, &spans, &splice) {
        Some(new_text) => Outcome::Written(Edited { text: new_text, pinned, completed }),
        None => Outcome::Refused(unsafe_write()),
    }
}

/// A 🔁 with no rule after it.
const EMPTY_RULE: &str = "The 🔁 on this line has no rule after it, so Tickpane cannot work out when the task comes next. Tick it in Obsidian.";

/// Whether the name ends in a 🔁 that is not read as a repeat (one with no
/// rule after it): the line means to repeat, so it is not ticked as a plain task.
fn dangling_repeat(content: &str) -> bool {
    content.trim_end().trim_end_matches('\u{FE0F}').ends_with('\u{1F501}')
}

fn unsafe_write() -> String {
    "Tickpane could not change the line without changing more of the note, so nothing was written.".to_string()
}

/// The line ending a new line takes: that of the note's last line, else its
/// first CRLF, else LF.
pub fn ending_style(text: &str, spans: &[LineSpan]) -> &'static str {
    let last = spans.last().map(|span| span.ending(text)).unwrap_or_default();
    match last {
        "\r\n" => "\r\n",
        "\n" => "\n",
        _ if text.contains("\r\n") => "\r\n",
        _ => "\n",
    }
}

/// The new text, checked line by line against the old one: every line but
/// those spliced is the same, with the same ending.
fn apply(text: &str, spans: &[LineSpan], splice: &Splice) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 256);
    let mut expected: Vec<(String, String)> = spans.iter().map(|span| (text[span.start..span.end].to_string(), span.ending(text).to_string())).collect();
    match splice {
        Splice::Replace { line, with } => {
            let span = spans[*line];
            out.push_str(&text[..span.start]);
            out.push_str(with);
            out.push_str(&text[span.end..]);
            expected[*line].0 = with.clone();
        }
        Splice::InsertAbove { line, new, replace_with } => {
            let span = spans[*line];
            // A last line without an ending gets one between the two lines.
            let ending = match span.ending(text) {
                "" => ending_style(text, spans),
                own => own,
            };
            out.push_str(&text[..span.start]);
            out.push_str(new);
            out.push_str(ending);
            out.push_str(replace_with);
            out.push_str(&text[span.end..]);
            expected[*line].0 = replace_with.clone();
            expected.insert(*line, (new.clone(), ending.to_string()));
        }
        Splice::RemoveAndReplaceNext { line, next_with } => {
            let (span, next) = (spans[*line], *spans.get(*line + 1)?);
            out.push_str(&text[..span.start]);
            out.push_str(next_with);
            out.push_str(&text[next.end..]);
            expected.remove(*line);
            expected[*line].0 = next_with.clone();
        }
    }
    let new_spans = line_spans(&out);
    let got: Vec<(&str, &str)> = new_spans.iter().map(|span| (&out[span.start..span.end], span.ending(&out))).collect();
    let same = got.len() == expected.len() && got.iter().zip(&expected).all(|((text, ending), (want, want_ending))| text == want && ending == want_ending);
    (same && out.starts_with('\u{feff}') == text.starts_with('\u{feff}')).then_some(out)
}

/// Where a new task goes in a note and the note's new text: under `heading`
/// (after the last list item of its section, else right after it; the
/// heading is added at the end when the note has none such), else at the
/// end. `text` is `None` for a note not made yet. Returns the new text and
/// the new line's number.
pub fn add_line(text: Option<&str>, new_line: &str, heading: Option<&str>) -> (String, usize) {
    let heading = heading.map(str::trim).filter(|heading| !heading.is_empty());
    let Some(text) = text else {
        // A new note: no byte-order mark, LF.
        return match heading {
            Some(heading) => (format!("## {heading}\n{new_line}\n"), 1),
            None => (format!("{new_line}\n"), 0),
        };
    };
    let spans = line_spans(text);
    let bom = if text.starts_with('\u{feff}') { "\u{feff}" } else { "" };
    if spans.is_empty() {
        return match heading {
            Some(heading) => (format!("{bom}## {heading}\n{new_line}\n"), 1),
            None => (format!("{bom}{new_line}\n"), 0),
        };
    }
    let style = ending_style(text, &spans);
    if let Some(heading) = heading {
        if let Some(after) = place_under(text, &spans, heading) {
            let span = spans[after];
            let mut out = String::with_capacity(text.len() + new_line.len() + 2);
            if span.ending(text).is_empty() {
                // The last line, without an ending: one goes before the new line, none after.
                out.push_str(text);
                out.push_str(style);
                out.push_str(new_line);
            } else {
                out.push_str(&text[..span.next]);
                out.push_str(new_line);
                out.push_str(span.ending(text));
                out.push_str(&text[span.next..]);
            }
            return (out, after + 1);
        }
        // No such heading: it is added at the end, after a blank line.
        let last = spans[spans.len() - 1];
        let ends = !last.ending(text).is_empty();
        let mut out = text.to_string();
        let mut line = spans.len();
        if !ends {
            out.push_str(style);
        }
        if !text[last.start..last.end].trim().is_empty() {
            out.push_str(style);
            line += 1;
        }
        out.push_str(&format!("## {heading}{style}{new_line}"));
        if ends {
            out.push_str(style);
        }
        return (out, line + 1);
    }
    let last = spans[spans.len() - 1];
    if last.ending(text).is_empty() {
        (format!("{text}{style}{new_line}"), spans.len())
    } else {
        (format!("{text}{new_line}{style}"), spans.len())
    }
}

/// The line after which a task goes under `heading`: the section's last list
/// item, else the heading itself. None when the note has no such heading.
fn place_under(text: &str, spans: &[LineSpan], heading: &str) -> Option<usize> {
    let scan = index::scan(text, None);
    let found = scan.headings.iter().position(|each| each.text.trim().eq_ignore_ascii_case(heading))?;
    let start = scan.headings[found].line;
    let level = scan.headings[found].level;
    let end = scan.headings[found + 1..].iter().find(|each| each.level <= level).map_or(spans.len(), |each| each.line);
    let mut last = start;
    // Code blocks and comments as the reader sees them (`index::Blocks`), from the top of the note.
    let mut blocks = index::Blocks::new();
    for (number, span) in spans.iter().enumerate().take(end).skip(index::front_matter_lines(text, spans)) {
        let line = &text[span.start..span.end];
        if blocks.content(line) && number > start && line::list_indent(line).is_some() {
            last = number;
        }
    }
    Some(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_line_takes_the_note_s_ending() {
        let style = |text: &str| ending_style(text, &line_spans(text));
        assert_eq!(style("a\r\nb\r\n"), "\r\n");
        assert_eq!(style("a\nb\n"), "\n");
        assert_eq!(style("a\r\nb"), "\r\n", "no ending on the last line: its first CRLF");
        assert_eq!(style("a\nb"), "\n");
        assert_eq!(style("a\nb\r\nc\n"), "\n", "the last line's own");
    }

    #[test]
    fn an_add_to_an_empty_note_or_one_with_only_a_byte_order_mark() {
        assert_eq!(add_line(Some(""), "- [ ] a", None), ("- [ ] a\n".to_string(), 0));
        assert_eq!(add_line(Some("\u{feff}"), "- [ ] a", None), ("\u{feff}- [ ] a\n".to_string(), 0));
        assert_eq!(add_line(Some(""), "- [ ] a", Some("Tasks")), ("## Tasks\n- [ ] a\n".to_string(), 1));
        assert_eq!(add_line(None, "- [ ] a", Some("  ")), ("- [ ] a\n".to_string(), 0));
        // A heading inside a code block is no heading.
        let (text, line) = add_line(Some("```\n## Tasks\n```\n"), "- [ ] a", Some("Tasks"));
        assert_eq!((text.as_str(), line), ("```\n## Tasks\n```\n\n## Tasks\n- [ ] a\n", 5));
        // The heading is found case-blind; a deeper heading is part of its section.
        let (text, line) = add_line(Some("## tasks\n- [ ] x\n### Sub\n- [ ] y\n## Next\n"), "- [ ] a", Some("Tasks"));
        assert_eq!((text.as_str(), line), ("## tasks\n- [ ] x\n### Sub\n- [ ] y\n- [ ] a\n## Next\n", 4));
    }

    #[test]
    fn a_line_that_is_not_where_it_was_is_found_by_its_text_once_and_only_once() {
        let target = Target { relative: "Daily/N.md", line: 0, text: "- [ ] B", id: "md-1" };
        assert_eq!(locate("- [ ] A\n- [ ] B\n", &target, None), Ok(1));
        assert!(locate("- [ ] A\n- [ ] B\n- [ ] B\n", &target, None).unwrap_err().contains("“N.md” more than once"));
        assert!(locate("- [ ] A\n", &target, None).unwrap_err().contains("“N.md” was changed or removed"));
        // Not in a code block.
        assert!(locate("```\n- [ ] B\n```\n", &target, None).is_err());
        // Nor in a comment or an indented code block.
        assert!(locate("%%\n- [ ] B\n%%\n", &target, None).is_err());
        assert!(locate("<!--\n- [ ] B\n-->\n", &target, None).is_err());
        assert!(locate("Text\n\n    - [ ] B\n", &target, None).is_err());
        // The same lines as content.
        assert_eq!(locate("%% a note %%\n- [ ] B\n", &target, None), Ok(1));
        let child = Target { relative: "Daily/N.md", line: 0, text: "    - [ ] B", id: "md-1" };
        assert_eq!(locate("- [ ] A\n\n    - [ ] B\n", &child, None), Ok(2));
        assert!(locate("Text\n\n    - [ ] B\n", &child, None).is_err());
    }

    #[test]
    fn an_add_under_a_heading_goes_after_the_last_list_item_outside_comments_and_code() {
        let (text, line) = add_line(Some("## Tasks\n- [ ] a\n%%\n- [ ] hidden\n%%\n## Next\n"), "- [ ] b", Some("Tasks"));
        assert_eq!((text.as_str(), line), ("## Tasks\n- [ ] a\n- [ ] b\n%%\n- [ ] hidden\n%%\n## Next\n", 2));
    }

    fn day(date: &str) -> crate::source::model::DueInput {
        crate::source::model::DueInput { date: date.into(), timezone: None, string: None, lang: None, is_recurring: false }
    }

    #[test]
    fn a_repeating_task_with_only_a_start_date_is_rescheduled_and_taken_back_by_that_date() {
        let today = Date::parse("2026-11-14").unwrap();
        let fresh = || "md-0000000000000002".to_string();
        let original = "- [ ] Water the plants 🔁 every week 🛫 2026-11-14\n";
        let target = Target { relative: "Home.md", line: 0, text: original.trim_end(), id: "md-0000000000000001" };
        // Its date is the start date, so a new date is written there.
        let update = ChangeKind::Update { task_id: "md-1".into(), content: None, description: None, priority: None, due: Some(Some(day("2026-11-20"))) };
        let moved = change(original, &target, &update, today, None, &fresh);
        assert!(matches!(&moved, Outcome::Written(edited) if edited.text == "- [ ] Water the plants 🔁 every week 🛫 2026-11-20\n"), "{moved:?}");
        // Ticked: the next one above; taken back by the start date that was done.
        let Outcome::Written(done) = change(original, &target, &ChangeKind::Close { task_id: "md-1".into() }, today, None, &fresh) else {
            panic!("not written");
        };
        assert_eq!(done.text, "- [ ] Water the plants 🔁 every week 🛫 2026-11-21\n- [x] Water the plants 🔁 every week 🛫 2026-11-14 ✅ 2026-11-14\n");
        let open = Target { relative: "Home.md", line: 0, text: "- [ ] Water the plants 🔁 every week 🛫 2026-11-21", id: "md-0000000000000001" };
        let back = change(&done.text, &open, &ChangeKind::UncompleteOccurrence { task_id: "md-1".into(), due: day("2026-11-14") }, today, None, &fresh);
        assert!(matches!(&back, Outcome::Written(edited) if edited.text == original), "{back:?}");
        // The open line was changed since (its date moved in Obsidian): it is the user's, and nothing is taken back.
        let edited = done.text.replace("🛫 2026-11-21", "🛫 2026-11-25");
        let moved_on = Target { relative: "Home.md", line: 0, text: "- [ ] Water the plants 🔁 every week 🛫 2026-11-25", id: "md-0000000000000001" };
        let kept = change(&edited, &moved_on, &ChangeKind::UncompleteOccurrence { task_id: "md-1".into(), due: day("2026-11-14") }, today, None, &fresh);
        assert!(matches!(&kept, Outcome::Refused(reason) if reason.contains("Take it back in Obsidian")), "{kept:?}");
        // So is one renamed there.
        let renamed = done.text.replace("- [ ] Water the plants", "- [ ] Water the plants and the herbs");
        let renamed_target = Target { relative: "Home.md", line: 0, text: "- [ ] Water the plants and the herbs 🔁 every week 🛫 2026-11-21", id: "md-0000000000000001" };
        let kept = change(&renamed, &renamed_target, &ChangeKind::UncompleteOccurrence { task_id: "md-1".into(), due: day("2026-11-14") }, today, None, &fresh);
        assert!(matches!(&kept, Outcome::Refused(_)), "{kept:?}");
        // The engine knows it by that date, as a repeating task; a start date alone is still no date.
        let due = index::due_of(&line::parse_task_line(original.trim_end()).unwrap()).unwrap();
        assert_eq!((due.date.as_str(), due.is_recurring), ("2026-11-14", true));
        assert!(index::due_of(&line::parse_task_line("- [ ] Plan the trip 🛫 2026-11-14").unwrap()).is_none());
    }

    #[test]
    fn a_repeat_sign_with_no_rule_after_it_is_not_ticked_as_a_plain_task() {
        let today = Date::parse("2026-11-14").unwrap();
        let fresh = || "md-0000000000000002".to_string();
        let close = ChangeKind::Close { task_id: "md-1".into() };
        let text = "- [ ] empty rule 🔁 📅 2026-11-14\n";
        let target = Target { relative: "R.md", line: 0, text: text.trim_end(), id: "md-1" };
        assert_eq!(change(text, &target, &close, today, None, &fresh), Outcome::Refused(EMPTY_RULE.to_string()));
        // A 🔁 inside the name is only text.
        let text = "- [ ] Fix the 🔁-icon 📅 2026-11-14\n";
        let target = Target { relative: "R.md", line: 0, text: text.trim_end(), id: "md-1" };
        let ticked = change(text, &target, &close, today, None, &fresh);
        assert!(matches!(&ticked, Outcome::Written(edited) if edited.text == "- [x] Fix the 🔁-icon 📅 2026-11-14 ✅ 2026-11-14\n"), "{ticked:?}");
    }
}
