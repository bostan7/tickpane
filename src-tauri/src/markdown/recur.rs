//! Repeating tasks: the rules of the Tasks plugin that Tickpane can work
//! out, and the plugin's way of completing a repeating task.
//!
//! The plugin turns a rule such as "every 2 weeks on Monday" into a
//! recurrence (an rrule) that starts on the task's reference date, and the
//! next occurrence is the first one strictly after that day; with "when done"
//! the recurrence starts today instead, and the next one is the first
//! strictly after today. This module does the same from the plugin's
//! documented behaviour, for the rules `parse_rule` lists. Any other rule is
//! refused with a sentence rather than guessed, because a wrong guess would
//! write a wrong date into the user's note.

use super::date::Date;
use super::line::{self, EditError, LineEdit, Status};

/// A larger interval than this is not a rule anyone means; refusing it keeps
/// every date within what the form can write.
const MAX_INTERVAL: u32 = 100_000;

/// How many periods "every N months on the 31st" looks ahead for a month
/// that has that day. Some never do ("every 12 months on the 31st" from
/// April), and the search must end.
const MAX_STEPS: i64 = 400;

/// A repeating rule Tickpane can work out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    text: String,
    interval: u32,
    unit: Unit,
    when_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Unit {
    Days,
    /// Monday to Friday.
    Weekdays,
    /// On these weekdays (0 Sunday … 6 Saturday); none listed means the
    /// weekday the recurrence starts on.
    Weeks(Vec<u8>),
    Months(MonthDay),
    Years,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MonthDay {
    /// The day the recurrence starts on, or the month's last day when the
    /// month is shorter (the plugin's rule for "every month" without "on").
    Same,
    /// That day of the month; months without it are skipped.
    Nth(u8),
    Last,
}

impl Rule {
    /// The rule as the user wrote it, trimmed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// "when done": the next date counts from the day the task is done.
    pub fn when_done(&self) -> bool {
        self.when_done
    }

    pub fn interval(&self) -> u32 {
        self.interval
    }
}

/// Reads a rule, case-blind, singular or plural:
///
/// - `every [N] day(s)`, `every other day`
/// - `every weekday` (Monday to Friday)
/// - `every [N] week(s) [on <weekday>[, <weekday>…]]`, `every <weekday>[, <weekday>…]`
/// - `every [N] month(s) [on the <Nth>|last]`
/// - `every [N] year(s)`
///
/// each optionally ending `when done`. N is digits or a number word up to
/// twelve, "other" is 2, weekdays are full names or three letters (also
/// "tues", "thur", "thurs"), separated by commas or "and". The error is a
/// sentence naming the rule as it was written.
pub fn parse_rule(text: &str) -> Result<Rule, String> {
    let written = text.trim();
    let refuse = || cannot(written);
    let lowered = written.to_lowercase().replace(',', " , ");
    let mut words: Vec<&str> = lowered.split_whitespace().collect();
    let when_done = words.len() >= 2 && words[words.len() - 2..] == ["when", "done"];
    if when_done {
        words.truncate(words.len() - 2);
    }
    let ["every", rest @ ..] = words.as_slice() else {
        return Err(refuse());
    };
    let (interval, rest) = match rest {
        ["other", tail @ ..] => (Some(2), tail),
        [word, tail @ ..] if number(word).is_some() => (number(word), tail),
        _ => (None, rest),
    };
    let [unit, tail @ ..] = rest else {
        return Err(refuse());
    };
    let unit = match *unit {
        "day" | "days" if tail.is_empty() => Unit::Days,
        "weekday" | "weekdays" if tail.is_empty() && interval.is_none() => Unit::Weekdays,
        "week" | "weeks" => Unit::Weeks(on_weekdays(tail).ok_or_else(refuse)?),
        "month" | "months" => Unit::Months(on_month_day(tail).ok_or_else(refuse)?),
        "year" | "years" if tail.is_empty() => Unit::Years,
        word if interval.is_none() && weekday(word).is_some() => Unit::Weeks(weekday_list(rest).ok_or_else(refuse)?),
        _ => return Err(refuse()),
    };
    let interval = interval.unwrap_or(1);
    if interval == 0 || interval > MAX_INTERVAL {
        return Err(refuse());
    }
    Ok(Rule { text: written.to_string(), interval, unit, when_done })
}

/// The next reference date: the first occurrence strictly after the day the
/// recurrence starts on, which is `reference` (the task's due, else
/// scheduled, else start date) or, for "when done", `today`. None when there
/// is no reference date to start from, or no such date before the year 10000.
pub fn next_reference(rule: &Rule, reference: Option<Date>, today: Date) -> Option<Date> {
    let base = if rule.when_done { today } else { reference? };
    let n = i64::from(rule.interval);
    match &rule.unit {
        Unit::Days => Date::from_days_checked(base.to_days() + n),
        Unit::Weekdays => (1..=3)
            .filter_map(|k| Date::from_days_checked(base.to_days() + k))
            .find(|date| (1..=5).contains(&date.weekday())),
        Unit::Weeks(days) => next_in_weeks(base, n, days),
        Unit::Months(MonthDay::Same) => base.add_months(n),
        Unit::Months(MonthDay::Nth(day)) => first_month_after(base, n, |month| Date::new(month.year, month.month, *day)),
        Unit::Months(MonthDay::Last) => first_month_after(base, n, |month| Some(month.end_of_month())),
        Unit::Years => base.add_years(n),
    }
}

/// The plugin's completion of a repeating task: the next occurrence as a new
/// open line, and the line itself completed. The caller puts the new line
/// above the completed one, where the plugin puts it by default.
///
/// The new line moves due, scheduled and start by as many days as the
/// reference date moves on, so that each keeps its distance from it; it has
/// a clear box, a created date of today if the task had one, and no done or
/// cancelled date, 🆔 or block id, which stay with the completed line.
/// Everything else (indentation, marker, text, tags, priority, the rule,
/// spacing) is as it was. The error is a sentence for the user, and then
/// nothing is to be written.
pub fn complete_repeating(task_line: &str, today: Date) -> Result<(String, String), String> {
    let task = line::parse_task_line(task_line).ok_or_else(|| EditError::NotATask.message())?;
    if task.status != Status::Open {
        return Err("This task is already done in the note.".to_string());
    }
    let written = task.recurrence.as_deref().ok_or_else(|| "This task does not repeat.".to_string())?;
    let rule = parse_rule(written)?;
    if let Some(date) = line::unreadable_date(task_line) {
        return Err(format!("Tickpane cannot read the date “{date}” of this task."));
    }
    let reference = task.due.or(task.scheduled).or(task.start).map(|field| field.date).ok_or_else(|| {
        format!(
            "Tickpane cannot work out when “{}” comes next, because the task has no due, scheduled or start date.",
            rule.text
        )
    })?;
    let next = next_reference(&rule, Some(reference), today).ok_or_else(|| cannot(&rule.text))?;
    let open = line::next_occurrence(task_line, next.to_days() - reference.to_days(), today)?;
    let done = line::edit_line(task_line, &[LineEdit::Complete { on: today }]).map_err(|error| error.message())?;
    Ok((open, done))
}

fn cannot(rule: &str) -> String {
    format!("Tickpane cannot work out when “{rule}” comes next.")
}

/// "on Monday, Friday" after "week(s)", or nothing.
fn on_weekdays(words: &[&str]) -> Option<Vec<u8>> {
    match words {
        [] => Some(Vec::new()),
        ["on", days @ ..] => weekday_list(days),
        _ => None,
    }
}

/// "on the 15th", "on the last" (or "on the last day") after "month(s)", or nothing.
fn on_month_day(words: &[&str]) -> Option<MonthDay> {
    let words = match words {
        [] => return Some(MonthDay::Same),
        ["on", "the", rest @ ..] | ["on", rest @ ..] => rest,
        _ => return None,
    };
    match words {
        ["last"] | ["last", "day"] => Some(MonthDay::Last),
        [nth] | [nth, "day"] => ordinal(nth).map(MonthDay::Nth),
        _ => None,
    }
}

/// "15th", "1st", "22nd", "3rd", or plain digits: 1 to 31.
fn ordinal(word: &str) -> Option<u8> {
    let digits = ["st", "nd", "rd", "th"].iter().find_map(|suffix| word.strip_suffix(suffix)).unwrap_or(word);
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u8>().ok().filter(|day| (1..=31).contains(day))
}

/// Weekday names with commas or "and" between them (", and" too).
fn weekday_list(words: &[&str]) -> Option<Vec<u8>> {
    let mut days = Vec::new();
    let mut want_day = true;
    let mut previous = "";
    for &word in words {
        if want_day {
            if word == "and" && previous == "," {
                previous = word;
                continue;
            }
            days.push(weekday(word)?);
            want_day = false;
        } else if word == "," || word == "and" {
            want_day = true;
        } else {
            return None;
        }
        previous = word;
    }
    if want_day {
        return None;
    }
    days.sort_unstable();
    days.dedup();
    Some(days)
}

/// 0 Sunday … 6 Saturday, from a lowercase name: full ("monday", also
/// "mondays"), three letters, or "tues", "thur", "thurs".
fn weekday(word: &str) -> Option<u8> {
    let word = word.strip_suffix('s').filter(|singular| singular.ends_with("day")).unwrap_or(word);
    let day = match word {
        "sunday" | "sun" => 0,
        "monday" | "mon" => 1,
        "tuesday" | "tue" | "tues" => 2,
        "wednesday" | "wed" => 3,
        "thursday" | "thu" | "thur" | "thurs" => 4,
        "friday" | "fri" => 5,
        "saturday" | "sat" => 6,
        _ => return None,
    };
    Some(day)
}

/// Digits, or a number word up to twelve.
fn number(word: &str) -> Option<u32> {
    if !word.is_empty() && word.len() <= 6 && word.bytes().all(|b| b.is_ascii_digit()) {
        return word.parse().ok();
    }
    let words = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    words.iter().position(|w| *w == word).map(|index| index as u32 + 1)
}

/// The first of `days` strictly after `base` in the weeks the recurrence
/// meets: weeks start on Monday (the rrule default), and with an interval of
/// N only every Nth week counts, starting with the week of `base`.
fn next_in_weeks(base: Date, weeks: i64, days: &[u8]) -> Option<Date> {
    let own = [base.weekday()];
    let days = if days.is_empty() { &own[..] } else { days };
    let base_days = base.to_days();
    let monday = base_days - i64::from((base.weekday() + 6) % 7);
    let in_week = |week_monday: i64| {
        (week_monday..week_monday + 7).find(|&day| day > base_days && days.contains(&((day + 4).rem_euclid(7) as u8)))
    };
    let day = in_week(monday).or_else(|| in_week(monday + 7 * weeks))?;
    Date::from_days_checked(day)
}

/// The first date `pick` gives strictly after `base`, in `base`'s month or
/// every `months` months after it; a month where `pick` finds no day is skipped.
fn first_month_after(base: Date, months: i64, pick: impl Fn(Date) -> Option<Date>) -> Option<Date> {
    let first = Date { day: 1, ..base };
    for step in 0..=MAX_STEPS {
        let month = first.add_months(step * months)?;
        if let Some(date) = pick(month).filter(|date| *date > base) {
            return Some(date);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: &str = "2026-11-13"; // a Friday

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap_or_else(|| panic!("{text} is a date"))
    }

    fn rule(text: &str) -> Rule {
        parse_rule(text).unwrap_or_else(|error| panic!("{text:?}: {error}"))
    }

    /// The next reference date of `text` from `reference`, today being TODAY.
    fn next(text: &str, reference: &str) -> Option<String> {
        next_reference(&rule(text), Some(d(reference)), d(TODAY)).map(Date::format)
    }

    fn next_when_done(text: &str, today: &str) -> Option<String> {
        next_reference(&rule(text), Some(d("2026-01-01")), d(today)).map(Date::format)
    }

    fn check(text: &str, cases: &[(&str, &str)]) {
        for (reference, expected) in cases {
            assert_eq!(next(text, reference).as_deref(), Some(*expected), "{text:?} from {reference}");
        }
    }

    fn complete(line: &str, today: &str) -> (String, String) {
        complete_repeating(line, d(today)).unwrap_or_else(|error| panic!("{line:?}: {error}"))
    }

    // --- Reading rules -----------------------------------------------------

    #[test]
    fn reads_the_rules_it_can_work_out() {
        for (text, interval, unit, when_done) in [
            ("every day", 1, Unit::Days, false),
            ("Every Day", 1, Unit::Days, false),
            ("every 3 days", 3, Unit::Days, false),
            ("every 1 days", 1, Unit::Days, false),
            ("every 2 day", 2, Unit::Days, false),
            ("every other day", 2, Unit::Days, false),
            ("every weekday", 1, Unit::Weekdays, false),
            ("every weekdays", 1, Unit::Weekdays, false),
            ("every week", 1, Unit::Weeks(vec![]), false),
            ("every 2 weeks", 2, Unit::Weeks(vec![]), false),
            ("every other week", 2, Unit::Weeks(vec![]), false),
            ("every two weeks", 2, Unit::Weeks(vec![]), false),
            ("every week on Monday", 1, Unit::Weeks(vec![1]), false),
            ("every week on Mon, Fri", 1, Unit::Weeks(vec![1, 5]), false),
            ("every week on Monday,Friday", 1, Unit::Weeks(vec![1, 5]), false),
            ("every week on Thursday and Monday", 1, Unit::Weeks(vec![1, 4]), false),
            ("every week on Tuesday, Thursday, and Saturday", 1, Unit::Weeks(vec![2, 4, 6]), false),
            ("every week on tues, thurs, sun", 1, Unit::Weeks(vec![0, 2, 4]), false),
            ("every 2 weeks on Mondays", 2, Unit::Weeks(vec![1]), false),
            ("every week on wed, Wednesday", 1, Unit::Weeks(vec![3]), false),
            ("every monday", 1, Unit::Weeks(vec![1]), false),
            ("every Saturday, Sunday", 1, Unit::Weeks(vec![0, 6]), false),
            ("every month", 1, Unit::Months(MonthDay::Same), false),
            ("every 3 months", 3, Unit::Months(MonthDay::Same), false),
            ("every other month", 2, Unit::Months(MonthDay::Same), false),
            ("every month on the 15th", 1, Unit::Months(MonthDay::Nth(15)), false),
            ("every month on the 1st", 1, Unit::Months(MonthDay::Nth(1)), false),
            ("every month on the 2nd", 1, Unit::Months(MonthDay::Nth(2)), false),
            ("every month on the 3rd", 1, Unit::Months(MonthDay::Nth(3)), false),
            ("every month on the 31st", 1, Unit::Months(MonthDay::Nth(31)), false),
            ("every month on the 15", 1, Unit::Months(MonthDay::Nth(15)), false),
            ("every month on 20th", 1, Unit::Months(MonthDay::Nth(20)), false),
            ("every 6 months on the 10th day", 6, Unit::Months(MonthDay::Nth(10)), false),
            ("every month on the last", 1, Unit::Months(MonthDay::Last), false),
            ("every month on the last day", 1, Unit::Months(MonthDay::Last), false),
            ("every year", 1, Unit::Years, false),
            ("every 2 years", 2, Unit::Years, false),
            ("every other year", 2, Unit::Years, false),
            ("every day when done", 1, Unit::Days, true),
            ("every week on Monday when done", 1, Unit::Weeks(vec![1]), true),
            ("EVERY MONTH WHEN DONE", 1, Unit::Months(MonthDay::Same), true),
        ] {
            let read = rule(text);
            assert_eq!((read.interval, &read.unit, read.when_done), (interval, &unit, when_done), "{text:?}");
            assert_eq!(read.text(), text);
            assert_eq!((read.interval(), read.when_done()), (interval, when_done));
        }
        assert_eq!(rule("  every week   when   done  ").text(), "every week   when   done");
    }

    #[test]
    fn refuses_other_rules_naming_them_as_written() {
        for text in [
            "every 2nd Tuesday",
            "every month on the 2nd Tuesday",
            "every January",
            "every year on March 3",
            "every 0 days",
            "every",
            "daily",
            "every day at 9am",
            "every week on",
            "every week on Funday",
            "every month on the 32nd",
            "every month on the 0th",
            "every 2 weekdays",
            "every other monday",
            "every day when",
            "every weekday on Monday",
            "every 1234567 days",
            "every 100001 days",
            "every day,",
            "every week on Monday,",
            "every week on and Monday",
            "every ăzi",
            "when done",
            "every 3",
            "every year on the 1st",
        ] {
            assert_eq!(parse_rule(text), Err(format!("Tickpane cannot work out when “{text}” comes next.")), "{text:?}");
        }
        assert_eq!(
            parse_rule("  every 2nd Tuesday "),
            Err("Tickpane cannot work out when “every 2nd Tuesday” comes next.".to_string())
        );
    }

    // --- Working out the next date ------------------------------------------

    #[test]
    fn days_count_across_month_year_and_leap_day_ends() {
        check("every day", &[("2026-12-31", "2027-01-01"), ("2028-02-28", "2028-02-29"), ("2026-02-28", "2026-03-01")]);
        check("every 3 days", &[("2026-11-30", "2026-12-03"), ("2028-02-27", "2028-03-01")]);
        check("every 10 days", &[("2026-12-25", "2027-01-04")]);
        check("every other day", &[("2026-11-13", "2026-11-15")]);
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        check(
            "every weekday",
            &[
                ("2026-11-09", "2026-11-10"), // Monday
                ("2026-11-12", "2026-11-13"), // Thursday
                ("2026-11-13", "2026-11-16"), // Friday
                ("2026-11-14", "2026-11-16"), // Saturday
                ("2026-11-15", "2026-11-16"), // Sunday
                ("2026-12-31", "2027-01-01"), // Thursday to Friday across the year
                ("2027-01-01", "2027-01-04"),
            ],
        );
    }

    #[test]
    fn weeks_count_from_the_reference_week() {
        check("every week", &[("2026-11-13", "2026-11-20"), ("2026-12-28", "2027-01-04")]);
        check("every 2 weeks", &[("2026-11-13", "2026-11-27")]);
        check("every week on Sunday", &[("2026-11-09", "2026-11-15"), ("2026-11-15", "2026-11-22")]);
        check("every week on Monday", &[("2026-12-31", "2027-01-04")]);
        check(
            "every 2 weeks on Monday, Friday",
            &[
                ("2026-11-09", "2026-11-13"),
                ("2026-11-11", "2026-11-13"),
                ("2026-11-13", "2026-11-23"),
                ("2026-11-15", "2026-11-23"),
            ],
        );
        check("every 3 weeks on Tuesday", &[("2026-11-11", "2026-12-01")]);
        check("every 2 weeks on Sunday", &[("2026-11-15", "2026-11-29"), ("2026-11-14", "2026-11-15")]);
    }

    #[test]
    fn every_weekday_name_from_every_weekday_is_the_next_one() {
        let names = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
        for start in 0..14 {
            let base = d("2026-12-26").add_days(start); // across the year end
            for (target, name) in names.iter().enumerate() {
                for text in [format!("every week on {name}"), format!("every {}", &name[..3])] {
                    let found = next_reference(&rule(&text), Some(base), d(TODAY)).unwrap();
                    let gap = found.to_days() - base.to_days();
                    assert_eq!(found.weekday() as usize, target, "{text} from {base}");
                    assert!((1..=7).contains(&gap), "{text} from {base}: {found}");
                }
            }
        }
    }

    #[test]
    fn months_keep_the_day_or_hold_it_to_the_months_end() {
        check(
            "every month",
            &[
                ("2026-01-31", "2026-02-28"),
                ("2028-01-31", "2028-02-29"),
                ("2026-03-31", "2026-04-30"),
                ("2026-12-15", "2027-01-15"),
                ("2026-11-13", "2026-12-13"),
            ],
        );
        check("every 2 months", &[("2026-12-31", "2027-02-28"), ("2027-12-31", "2028-02-29")]);
        check("every 12 months", &[("2028-02-29", "2029-02-28")]);
        check("every 18 months", &[("2026-11-13", "2028-05-13")]);
    }

    #[test]
    fn a_month_end_or_29_february_moves_earlier_and_stays_there_as_in_the_tasks_plugin() {
        // The Tasks plugin's documentation (Recurring Tasks): "because 2021-11-31 does not exist,
        // the due date is moved earlier, to 2021-11-30", and from February "the due date will be
        // based on the 28th day of the month". Each date counts from the line's own date only.
        let mut day = "2026-01-31".to_string();
        let mut seen = Vec::new();
        for _ in 0..4 {
            day = next("every month", &day).unwrap();
            seen.push(day.clone());
        }
        assert_eq!(seen, ["2026-02-28", "2026-03-28", "2026-04-28", "2026-05-28"]);
        check("every year", &[("2024-02-29", "2025-02-28"), ("2025-02-28", "2026-02-28"), ("2027-02-28", "2028-02-28")]);
        // To stay on the last day of each month, the plugin's own advice: "every month on the last".
        check("every month on the last", &[("2026-02-28", "2026-03-31")]);
    }

    #[test]
    fn months_on_a_day_skip_months_without_it() {
        check("every month on the 31st", &[("2026-01-31", "2026-03-31"), ("2026-04-30", "2026-05-31"), ("2026-03-31", "2026-05-31")]);
        check("every month on the 15th", &[("2026-01-20", "2026-02-15"), ("2026-01-10", "2026-01-15"), ("2026-01-15", "2026-02-15")]);
        check("every month on the 1st", &[("2026-12-05", "2027-01-01")]);
        check("every 2 months on the 15th", &[("2026-01-20", "2026-03-15"), ("2026-11-20", "2027-01-15")]);
        check("every month on the 29th", &[("2026-01-30", "2026-03-29"), ("2028-01-30", "2028-02-29")]);
        check(
            "every month on the last",
            &[
                ("2026-01-31", "2026-02-28"),
                ("2028-02-28", "2028-02-29"),
                ("2028-02-29", "2028-03-31"),
                ("2026-01-15", "2026-01-31"),
                ("2026-12-31", "2027-01-31"),
            ],
        );
        assert_eq!(next("every 12 months on the 31st", "2026-04-10"), None);
        assert_eq!(next("every 48 months on the 29th", "2026-02-10"), None);
    }

    #[test]
    fn years_move_february_29_to_the_28th() {
        check("every year", &[("2028-02-29", "2029-02-28"), ("2026-12-31", "2027-12-31"), ("2026-11-13", "2027-11-13")]);
        check("every 4 years", &[("2028-02-29", "2032-02-29")]);
        check("every 2 years", &[("2027-02-28", "2029-02-28")]);
        assert_eq!(next("every year", "9999-03-01"), None);
    }

    #[test]
    fn when_done_counts_from_today() {
        assert_eq!(next_when_done("every day when done", "2026-11-13").as_deref(), Some("2026-11-14"));
        assert_eq!(next_when_done("every week when done", "2026-11-13").as_deref(), Some("2026-11-20"));
        assert_eq!(next_when_done("every week on Monday when done", "2026-11-13").as_deref(), Some("2026-11-16"));
        assert_eq!(next_when_done("every 2 weeks on Monday when done", "2026-11-13").as_deref(), Some("2026-11-23"));
        assert_eq!(next_when_done("every weekday when done", "2026-11-13").as_deref(), Some("2026-11-16"));
        assert_eq!(next_when_done("every month when done", "2026-01-31").as_deref(), Some("2026-02-28"));
        assert_eq!(next_when_done("every month on the 15th when done", "2026-11-13").as_deref(), Some("2026-11-15"));
        assert_eq!(next_when_done("every year when done", "2028-02-29").as_deref(), Some("2029-02-28"));
        // Even when the reference date is still to come.
        let read = rule("every 3 days when done");
        assert_eq!(next_reference(&read, Some(d("2027-01-01")), d(TODAY)), Some(d("2026-11-16")));
        assert_eq!(next_reference(&read, None, d(TODAY)), Some(d("2026-11-16")));
    }

    #[test]
    fn a_rule_without_a_reference_date_has_no_next_date() {
        assert_eq!(next_reference(&rule("every week"), None, d(TODAY)), None);
    }

    #[test]
    fn large_intervals_stay_within_the_calendar() {
        assert_eq!(next("every 100000 days", "2026-11-13").as_deref(), Some("2300-08-29"));
        assert_eq!(next("every 100000 weeks", "2026-11-13").as_deref(), Some("3943-05-28"));
        assert_eq!(next("every 100000 years", "2026-11-13"), None);
        assert_eq!(next("every 100000 months", "2026-11-13"), None);
        assert_eq!(next("every 100000 months on the 31st", "2026-11-13"), None);
        assert_eq!(next("every 100000 months on the last", "2026-11-13").as_deref(), Some("2026-11-30"));
    }

    // --- Completing a repeating task ------------------------------------------

    #[test]
    fn completing_writes_the_next_occurrence_and_the_done_line() {
        let (open, done) = complete("- [ ] Pay rent 🔁 every month 📅 2026-11-30", TODAY);
        assert_eq!(open, "- [ ] Pay rent 🔁 every month 📅 2026-12-30");
        assert_eq!(done, "- [x] Pay rent 🔁 every month 📅 2026-11-30 ✅ 2026-11-13");
    }

    #[test]
    fn every_date_keeps_its_distance_from_the_reference() {
        let (open, _) = complete("- [ ] Report 🔁 every week 🛫 2026-11-10 ⏳ 2026-11-12 📅 2026-11-13", TODAY);
        assert_eq!(open, "- [ ] Report 🔁 every week 🛫 2026-11-17 ⏳ 2026-11-19 📅 2026-11-20");
        // Without a due date the scheduled date is the reference, then the start date.
        let (open, _) = complete("- [ ] Water 🔁 every 3 days 🛫 2026-11-11 ⏳ 2026-11-12", TODAY);
        assert_eq!(open, "- [ ] Water 🔁 every 3 days 🛫 2026-11-14 ⏳ 2026-11-15");
        let (open, _) = complete("- [ ] Stretch 🔁 every day 🛫 2026-11-12", TODAY);
        assert_eq!(open, "- [ ] Stretch 🔁 every day 🛫 2026-11-13");
        // A month-end due date and a start date a week before it.
        let (open, _) = complete("- [ ] Invoice 🔁 every month 🛫 2026-01-24 📅 2026-01-31", "2026-01-31");
        assert_eq!(open, "- [ ] Invoice 🔁 every month 🛫 2026-02-21 📅 2026-02-28");
    }

    #[test]
    fn the_new_line_leaves_the_ids_and_the_done_dates_to_the_completed_one() {
        let (open, done) = complete("- [ ] Pay 🆔 pay1 ⛔ bank 🔁 every month 🏁 keep 📅 2026-11-30 ^rent", TODAY);
        assert_eq!(open, "- [ ] Pay ⛔ bank 🔁 every month 🏁 keep 📅 2026-12-30");
        assert_eq!(done, "- [x] Pay 🆔 pay1 ⛔ bank 🔁 every month 🏁 keep 📅 2026-11-30 ✅ 2026-11-13 ^rent");
        let (open, _) = complete("- [ ] x 🔁 every week ➕ 2026-11-01 📅 2026-11-13", TODAY);
        assert_eq!(open, "- [ ] x 🔁 every week ➕ 2026-11-13 📅 2026-11-20");
        let (open, _) = complete("- [ ] x 🔁 every week ❌ 2026-11-01 📅 2026-11-13", TODAY);
        assert_eq!(open, "- [ ] x 🔁 every week 📅 2026-11-20");
    }

    #[test]
    fn the_new_line_keeps_everything_else_byte_for_byte() {
        let line = "\t> 2) [/] Stretch #health ⏫\u{FE0F} 🔁 every weekday 📅\u{FE0F} 2026-11-13  ";
        let (open, done) = complete(line, TODAY);
        assert_eq!(open, "\t> 2) [ ] Stretch #health ⏫\u{FE0F} 🔁 every weekday 📅\u{FE0F} 2026-11-16  ");
        assert_eq!(done, "\t> 2) [x] Stretch #health ⏫\u{FE0F} 🔁 every weekday 📅\u{FE0F} 2026-11-13 ✅ 2026-11-13  ");
        let (open, _) = complete("* [ ] Plătește întreținerea 🏠 🔁 every month on the 25th 📅 2026-11-25", TODAY);
        assert_eq!(open, "* [ ] Plătește întreținerea 🏠 🔁 every month on the 25th 📅 2026-12-25");
    }

    #[test]
    fn when_done_moves_on_from_today() {
        let (open, done) = complete("- [ ] Haircut 🔁 every 4 weeks when done 📅 2026-10-01", TODAY);
        assert_eq!(open, "- [ ] Haircut 🔁 every 4 weeks when done 📅 2026-12-11");
        assert_eq!(done, "- [x] Haircut 🔁 every 4 weeks when done 📅 2026-10-01 ✅ 2026-11-13");
        // An overdue task without "when done" moves on from its own date, as in the plugin.
        let (open, _) = complete("- [ ] Water 🔁 every day 📅 2026-01-01", TODAY);
        assert_eq!(open, "- [ ] Water 🔁 every day 📅 2026-01-02");
    }

    #[test]
    fn dataview_lines_repeat_in_their_own_form() {
        let (open, done) = complete("- [ ] Review [repeat:: every week] [due:: 2026-11-13] [id:: r1]", TODAY);
        assert_eq!(open, "- [ ] Review [repeat:: every week] [due:: 2026-11-20]");
        assert_eq!(done, "- [x] Review [repeat:: every week] [due:: 2026-11-13] [id:: r1] [completion:: 2026-11-13]");
        let (open, _) = complete("- [ ] Review (repeat:: every week on Monday) (due:: 2026-11-15T09:00)", TODAY);
        assert_eq!(open, "- [ ] Review (repeat:: every week on Monday) (due:: 2026-11-16T09:00)");
    }

    #[test]
    fn refuses_what_it_cannot_complete_with_a_sentence() {
        for (line, sentence) in [
            ("- [ ] x 🔁 every 2nd Tuesday 📅 2026-11-13", "Tickpane cannot work out when “every 2nd Tuesday” comes next."),
            (
                "- [ ] x 🔁 every week",
                "Tickpane cannot work out when “every week” comes next, because the task has no due, scheduled or start date.",
            ),
            ("- [ ] x 🔁 every week 📅 2026-02-30", "Tickpane cannot read the date “2026-02-30” of this task."),
            ("- [ ] x 🔁 every week ⏳ 2026-11-12 📅 2026-02-30", "Tickpane cannot read the date “2026-02-30” of this task."),
            ("- [ ] x 📅 2026-11-13", "This task does not repeat."),
            ("- [x] x 🔁 every week 📅 2026-11-13", "This task is already done in the note."),
            ("- [-] x 🔁 every week 📅 2026-11-13", "This task is already done in the note."),
            ("x 🔁 every week 📅 2026-11-13", "This line is not a task."),
            ("- [ ] x 🔁 every 12 months on the 31st 📅 2026-04-10", "Tickpane cannot work out when “every 12 months on the 31st” comes next."),
            ("- [ ] x 🔁 every 100000 years 📅 2026-11-13", "Tickpane cannot work out when “every 100000 years” comes next."),
        ] {
            assert_eq!(complete_repeating(line, d(TODAY)), Err(sentence.to_string()), "{line:?}");
        }
    }

    #[test]
    fn odd_repeating_lines_never_panic() {
        for line in [
            "- [ ] 🔁 every day",
            "- [ ] 🔁 every day 📅 9999-12-31",
            "- [ ] 🔁 every day 🛫 9999-12-31 📅 9999-12-30",
            "- [ ] 🔁 every day 📅 0000-01-01",
            "- [ ] x 🔁 every day 📅 2026-11-13 📅 2026-11-20",
            "- [ ] x 🔁 every day 📅 2026-11-13 [due:: nonsense]",
            "- [ ] x 🔁 every day [repeat:: every week] 📅 2026-11-13",
            "- [ ] 🔁\u{FE0F} every day 📅\u{FE0F}2026-11-13 ✅ 2026-11-01 ✅ 2026-11-02",
            "- [ ]",
            "",
        ] {
            if let Ok((open, done)) = complete_repeating(line, d(TODAY)) {
                assert!(line::parse_task_line(&open).is_some_and(|task| task.status == Status::Open), "{line:?}");
                assert!(line::parse_task_line(&done).is_some_and(|task| task.status == Status::Done), "{line:?}");
            }
        }
        assert_eq!(
            complete_repeating("- [ ] 🔁 every day 📅 9999-12-31", d(TODAY)),
            Err("Tickpane cannot work out when “every day” comes next.".to_string())
        );
    }
}
