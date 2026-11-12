//! Notion's date property values, read into the due dates the page knows and
//! written back from the ones it sends.
//!
//! Notion writes a date in one of three ways: a whole day (`2026-11-12`), an
//! instant with its offset (`2026-11-12T09:00:00.000+02:00`), or a wall time
//! with a time zone beside it (`2026-11-12T09:00:00.000` and
//! `"time_zone": "Europe/Madrid"`). The page reads all three from `Due`.

use serde::Deserialize;
use serde_json::{json, Map, Value};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{GetDynamicTimeZoneInformation, TzSpecificLocalTimeToSystemTimeEx, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID};

use crate::source::model::{days_from_civil, parse_instant, Due, DueInput};

/// A date property's value as Notion gives it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NotionDate {
    pub start: String,
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// A time on the clock, with no zone or offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Wall {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub millis: i64,
}

impl Wall {
    /// As Notion writes one: `2026-11-12T09:00:00.000`.
    fn text(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }

    /// Seconds from 1970-01-01T00:00 to this wall time, read as if it were UTC.
    fn seconds(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400 + self.hour * 3_600 + self.minute * 60 + self.second
    }
}

/// The three ways a date can be written.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Written {
    /// `YYYY-MM-DD`.
    Day(String),
    /// A time with no offset: on the clock, wherever that is.
    Wall(Wall),
    /// A time with an offset or `Z`, in Unix milliseconds, and as it was written.
    Instant(u64, String),
}

fn digits(text: &str, from: usize, to: usize) -> Option<i64> {
    let part = text.get(from..to)?;
    (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())).then(|| part.parse().ok()).flatten()
}

/// Reads a date as Notion or the page writes it; `None` for anything else.
fn written(text: &str) -> Option<Written> {
    let text = text.trim();
    let (year, month, day) = (digits(text, 0, 4)?, digits(text, 5, 7)?, digits(text, 8, 10)?);
    if text.as_bytes().get(4) != Some(&b'-') || text.as_bytes().get(7) != Some(&b'-') || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if text.len() == 10 {
        return Some(Written::Day(text.to_string()));
    }
    if !matches!(text.as_bytes().get(10), Some(b'T' | b't')) {
        return None;
    }
    // HH:MM, then perhaps :SS and a fraction.
    let (hour, minute) = (digits(text, 11, 13)?, digits(text, 14, 16)?);
    if text.as_bytes().get(13) != Some(&b':') || hour > 23 || minute > 59 {
        return None;
    }
    let mut rest = &text[16..];
    let mut second = 0;
    let mut millis = 0;
    if let Some(after) = rest.strip_prefix(':') {
        second = digits(after, 0, 2)?;
        if second > 59 {
            return None;
        }
        rest = &after[2..];
        if let Some(fraction) = rest.strip_prefix('.') {
            let count = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if count == 0 {
                return None;
            }
            let first = &fraction[..count.min(3)];
            millis = first.parse::<i64>().ok()? * 10_i64.pow(3 - first.len() as u32);
            rest = &fraction[count..];
        }
    }
    if rest.is_empty() {
        return Some(Written::Wall(Wall { year, month, day, hour, minute, second, millis }));
    }
    // An offset: parse_instant wants the seconds, which the page always sends.
    parse_instant(text).map(|ms| Written::Instant(ms, text.to_string()))
}

/// The due date the page reads from a date property's value. A range shows
/// as its start; a value that cannot be read as no date at all.
pub fn due_of(date: &NotionDate) -> Option<Due> {
    let timezone = match written(&date.start)? {
        Written::Wall(_) => date.time_zone.clone().filter(|zone| !zone.trim().is_empty()),
        _ => None,
    };
    Some(Due { date: date.start.trim().to_string(), datetime: None, timezone, string: String::new(), lang: None, is_recurring: false })
}

/// The value to write to a date property for a due date the page sent. A
/// whole day stays one; a wall time with a time zone keeps it; a wall time
/// without one is the PC's time at that moment, written with the PC's UTC
/// offset then (`offset_at` gives it, in minutes east of UTC); an instant is
/// written as it is. `old` is the value the page has now: its end is kept
/// only while it is after the new start and of the same kind.
pub fn date_value(due: &DueInput, old: Option<&NotionDate>, offset_at: &dyn Fn(&Wall) -> Option<i32>) -> Result<Value, String> {
    let unreadable = || "That date could not be read.".to_string();
    let zone = due.timezone.as_deref().map(str::trim).filter(|zone| !zone.is_empty());
    let (start, time_zone, new) = match written(&due.date).ok_or_else(unreadable)? {
        Written::Day(day) => (day.clone(), None, Written::Day(day)),
        Written::Wall(wall) => match zone {
            Some(zone) => (wall.text(), Some(zone.to_string()), Written::Wall(wall)),
            None => {
                let offset = offset_at(&wall).ok_or("The time could not be put into this PC's time zone.")?;
                let text = format!("{}{}", wall.text(), offset_text(offset));
                let ms = parse_instant(&text).ok_or_else(unreadable)?;
                (text.clone(), None, Written::Instant(ms, text))
            }
        },
        Written::Instant(ms, text) => (text.clone(), None, Written::Instant(ms, text)),
    };

    let mut value = Map::new();
    value.insert("start".into(), json!(start));
    if let Some(end) = old.and_then(|old| kept_end(&new, time_zone.as_deref(), old)) {
        value.insert("end".into(), json!(end));
    }
    if let Some(zone) = time_zone {
        value.insert("time_zone".into(), json!(zone));
    }
    Ok(Value::Object(value))
}

/// The end of `old` when it can stay with the new start: the same kind of
/// date (a day, an instant, or a wall time in the same zone) and later.
fn kept_end(new: &Written, new_zone: Option<&str>, old: &NotionDate) -> Option<String> {
    let end = old.end.as_deref().map(str::trim).filter(|end| !end.is_empty())?;
    let later = match (new, written(end)?) {
        (Written::Day(start), Written::Day(end)) => end > *start,
        (Written::Instant(start, _), Written::Instant(end, _)) => end > *start,
        (Written::Wall(start), Written::Wall(end)) => old.time_zone.as_deref() == new_zone && end > *start,
        _ => false,
    };
    later.then(|| end.to_string())
}

/// `+02:00`, `-05:30`, `+00:00`.
fn offset_text(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

/// The PC's UTC offset, in minutes east of UTC, at a wall time: what Windows
/// says the clocks here are ahead of UTC then, daylight saving time included.
pub fn local_offset_at(wall: &Wall) -> Option<i32> {
    if !(1601..=30827).contains(&wall.year) {
        return None;
    }
    // SAFETY: plain structures that Windows fills in; zeroed is a valid value for both.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let local = SYSTEMTIME {
        wYear: wall.year as u16,
        wMonth: wall.month as u16,
        wDayOfWeek: 0,
        wDay: wall.day as u16,
        wHour: wall.hour as u16,
        wMinute: wall.minute as u16,
        wSecond: wall.second as u16,
        wMilliseconds: 0,
    };
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: valid pointers to initialised structures, for the length of the call.
    if unsafe { TzSpecificLocalTimeToSystemTimeEx(&zone, &local, &mut utc) } == 0 {
        return None;
    }
    let seconds = |time: &SYSTEMTIME| {
        let wall = Wall {
            year: time.wYear.into(),
            month: time.wMonth.into(),
            day: time.wDay.into(),
            hour: time.wHour.into(),
            minute: time.wMinute.into(),
            second: time.wSecond.into(),
            millis: 0,
        };
        wall.seconds()
    };
    i32::try_from((seconds(&local) - seconds(&utc)).div_euclid(60)).ok()
}

/// An HTTP `Date` header (`Wed, 11 Nov 2026 21:15:03 GMT`) in Unix milliseconds.
pub fn http_date(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [_, day, month, year, time, zone] = parts.as_slice() else {
        return None;
    };
    if *zone != "GMT" && *zone != "UTC" {
        return None;
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = MONTHS.iter().position(|name| name.eq_ignore_ascii_case(month))? + 1;
    let iso = format!("{year:0>4}-{month:02}-{day:0>2}T{time}Z");
    parse_instant(&iso)
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, TIME_ZONE_INFORMATION};

    use super::*;

    /// What GetTimeZoneInformation answers while daylight saving time is on
    /// (TIME_ZONE_ID_DAYLIGHT, which windows-sys has under another feature).
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

    fn date(start: &str, end: Option<&str>, zone: Option<&str>) -> NotionDate {
        NotionDate { start: start.into(), end: end.map(Into::into), time_zone: zone.map(Into::into) }
    }

    fn input(date: &str, zone: Option<&str>) -> DueInput {
        DueInput { date: date.into(), timezone: zone.map(Into::into), string: None, lang: None, is_recurring: false }
    }

    /// The PC an hour ahead of UTC, as in Madrid in winter.
    fn plus_one(_: &Wall) -> Option<i32> {
        Some(60)
    }

    #[test]
    fn every_kind_of_notion_date_reads_as_the_page_expects() {
        let day = due_of(&date("2026-11-12", None, None)).unwrap();
        assert_eq!((day.date.as_str(), day.timezone.as_deref(), day.is_recurring, day.string.as_str()), ("2026-11-12", None, false, ""));
        // An instant keeps its offset; the page reads it.
        let fixed = due_of(&date("2026-11-12T09:00:00.000+02:00", None, None)).unwrap();
        assert_eq!((fixed.date.as_str(), fixed.timezone), ("2026-11-12T09:00:00.000+02:00", None));
        // A wall time in a time zone: the zone goes along.
        let zoned = due_of(&date("2026-11-12T09:00:00.000", None, Some("Europe/Madrid"))).unwrap();
        assert_eq!((zoned.date.as_str(), zoned.timezone.as_deref()), ("2026-11-12T09:00:00.000", Some("Europe/Madrid")));
        // A range shows as its start.
        assert_eq!(due_of(&date("2026-11-12", Some("2026-11-14"), None)).unwrap().date, "2026-11-12");
        // A zone beside an instant or a day means nothing more.
        assert_eq!(due_of(&date("2026-11-12", None, Some("Europe/Madrid"))).unwrap().timezone, None);
        assert_eq!(due_of(&date("2026-11-12T09:00:00Z", None, Some("Europe/Madrid"))).unwrap().timezone, None);
        for odd in ["", "tomorrow", "2026-13-01", "2026-11-12 09:00", "2026-11-12T25:00:00", "2026-11-12T09:00:00+2"] {
            assert_eq!(due_of(&date(odd, None, None)), None, "{odd:?}");
        }
    }

    #[test]
    fn due_dates_from_the_page_are_written_as_notion_takes_them() {
        assert_eq!(date_value(&input("2026-11-12", None), None, &plus_one).unwrap(), json!({ "start": "2026-11-12" }));
        // A floating time is the PC's time then, with the PC's offset then.
        assert_eq!(date_value(&input("2026-11-12T09:00:00", None), None, &plus_one).unwrap(), json!({ "start": "2026-11-12T09:00:00.000+01:00" }));
        assert_eq!(date_value(&input("2026-11-12T09:30", None), None, &|_| Some(-330)).unwrap(), json!({ "start": "2026-11-12T09:30:00.000-05:30" }));
        assert_eq!(date_value(&input("2026-11-12T09:00:00", None), None, &|_| Some(0)).unwrap(), json!({ "start": "2026-11-12T09:00:00.000+00:00" }));
        // An instant goes as it is.
        assert_eq!(date_value(&input("2026-11-12T08:00:00Z", None), None, &plus_one).unwrap(), json!({ "start": "2026-11-12T08:00:00Z" }));
        assert_eq!(date_value(&input("2026-11-12T08:00:00Z", Some("Europe/Madrid")), None, &plus_one).unwrap(), json!({ "start": "2026-11-12T08:00:00Z" }));
        // A wall time with a zone keeps the zone.
        assert_eq!(
            date_value(&input("2026-11-12T10:00:00.000", Some("Europe/Madrid")), None, &plus_one).unwrap(),
            json!({ "start": "2026-11-12T10:00:00.000", "time_zone": "Europe/Madrid" })
        );
        assert_eq!(date_value(&input("2026-11-12T09:00:00", None), None, &|_| None).unwrap_err(), "The time could not be put into this PC's time zone.");
        for odd in ["", "next week", "2026-11-12T09", "2026-02-30T09:00:00+0100x"] {
            assert_eq!(date_value(&input(odd, None), None, &plus_one).unwrap_err(), "That date could not be read.", "{odd:?}");
        }
    }

    #[test]
    fn an_end_date_stays_only_while_it_is_after_the_new_start() {
        let conference = date("2026-11-12", Some("2026-11-14"), None);
        assert_eq!(date_value(&input("2026-11-13", None), Some(&conference), &plus_one).unwrap(), json!({ "start": "2026-11-13", "end": "2026-11-14" }));
        assert_eq!(date_value(&input("2026-11-14", None), Some(&conference), &plus_one).unwrap(), json!({ "start": "2026-11-14" }));
        assert_eq!(date_value(&input("2026-11-20", None), Some(&conference), &plus_one).unwrap(), json!({ "start": "2026-11-20" }));
        // A day's end cannot close a range that starts at a time, nor the other way round.
        assert_eq!(date_value(&input("2026-11-12T09:00:00", None), Some(&conference), &plus_one).unwrap(), json!({ "start": "2026-11-12T09:00:00.000+01:00" }));
        let workshop = date("2026-11-12T14:00:00.000+01:00", Some("2026-11-12T16:00:00.000+01:00"), None);
        assert_eq!(
            date_value(&input("2026-11-12T15:00:00", None), Some(&workshop), &plus_one).unwrap(),
            json!({ "start": "2026-11-12T15:00:00.000+01:00", "end": "2026-11-12T16:00:00.000+01:00" })
        );
        assert_eq!(date_value(&input("2026-11-12T13:00:00Z", None), Some(&workshop), &plus_one).unwrap(), json!({ "start": "2026-11-12T13:00:00Z", "end": "2026-11-12T16:00:00.000+01:00" }));
        assert_eq!(date_value(&input("2026-11-12T16:00:00", None), Some(&workshop), &plus_one).unwrap(), json!({ "start": "2026-11-12T16:00:00.000+01:00" }));
        assert_eq!(date_value(&input("2026-11-12", None), Some(&workshop), &plus_one).unwrap(), json!({ "start": "2026-11-12" }));
        // A zoned range keeps its end only in the same zone.
        let zoned = date("2026-11-12T10:00:00.000", Some("2026-11-12T12:00:00.000"), Some("Europe/Madrid"));
        assert_eq!(
            date_value(&input("2026-11-12T11:00:00", Some("Europe/Madrid")), Some(&zoned), &plus_one).unwrap(),
            json!({ "start": "2026-11-12T11:00:00.000", "end": "2026-11-12T12:00:00.000", "time_zone": "Europe/Madrid" })
        );
        assert_eq!(
            date_value(&input("2026-11-12T11:00:00", Some("America/New_York")), Some(&zoned), &plus_one).unwrap(),
            json!({ "start": "2026-11-12T11:00:00.000", "time_zone": "America/New_York" })
        );
        assert_eq!(date_value(&input("2026-11-12T11:00:00", None), Some(&zoned), &plus_one).unwrap(), json!({ "start": "2026-11-12T11:00:00.000+01:00" }));
    }

    fn utc_now() -> SYSTEMTIME {
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (year, month, day) = crate::source::model::civil_from_days(seconds.div_euclid(86_400));
        let of_day = seconds.rem_euclid(86_400);
        SYSTEMTIME {
            wYear: year as u16,
            wMonth: month as u16,
            wDayOfWeek: 0,
            wDay: day as u16,
            wHour: (of_day / 3_600) as u16,
            wMinute: (of_day % 3_600 / 60) as u16,
            wSecond: (of_day % 60) as u16,
            wMilliseconds: 0,
        }
    }

    #[test]
    fn the_pcs_offset_is_the_one_windows_has_for_that_moment() {
        // Now, by another route: the bias Windows gives for the present moment.
        let mut zone: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        let which = unsafe { GetTimeZoneInformation(&mut zone) };
        let bias = zone.Bias + if which == TIME_ZONE_ID_DAYLIGHT { zone.DaylightBias } else { zone.StandardBias };

        let utc = utc_now();
        let mut dynamic: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        unsafe { GetDynamicTimeZoneInformation(&mut dynamic) };
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { SystemTimeToTzSpecificLocalTimeEx(&dynamic, &utc, &mut local) }, 0);
        let wall = Wall {
            year: local.wYear.into(),
            month: local.wMonth.into(),
            day: local.wDay.into(),
            hour: local.wHour.into(),
            minute: local.wMinute.into(),
            second: local.wSecond.into(),
            millis: 0,
        };
        let offset = local_offset_at(&wall).unwrap();
        assert_eq!(offset, -bias);
        assert_eq!(offset % 15, 0);
        assert!((-14 * 60..=14 * 60).contains(&offset));
        // Written with that offset, the wall time is the instant it is now.
        let text = format!("{}{}", wall.text(), offset_text(offset));
        let expected = (days_from_civil(utc.wYear.into(), utc.wMonth.into(), utc.wDay.into()) * 86_400
            + i64::from(utc.wHour) * 3_600
            + i64::from(utc.wMinute) * 60
            + i64::from(utc.wSecond)) as u64
            * 1_000;
        assert_eq!(parse_instant(&text), Some(expected));
        // Every month of a year has an offset, which may differ with daylight saving time.
        for month in 1..=12 {
            assert!(local_offset_at(&Wall { year: 2026, month, day: 15, hour: 12, minute: 0, second: 0, millis: 0 }).is_some());
        }
        assert_eq!(local_offset_at(&Wall { year: 1500, month: 1, day: 1, hour: 0, minute: 0, second: 0, millis: 0 }), None);
    }

    #[test]
    fn offsets_are_written_with_their_sign() {
        assert_eq!(offset_text(60), "+01:00");
        assert_eq!(offset_text(0), "+00:00");
        assert_eq!(offset_text(-330), "-05:30");
        assert_eq!(offset_text(345), "+05:45");
    }

    #[test]
    fn an_http_date_header_is_read_as_an_instant() {
        assert_eq!(http_date("Wed, 11 Nov 2026 21:15:03 GMT"), parse_instant("2026-11-11T21:15:03Z"));
        assert_eq!(http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        for odd in ["", "yesterday", "Wed, 11 Nov 2026 21:15:03 CET", "Wed, 11 Foo 2026 21:15:03 GMT", "11 Nov 2026 21:15:03 GMT"] {
            assert_eq!(http_date(odd), None, "{odd:?}");
        }
    }
}
