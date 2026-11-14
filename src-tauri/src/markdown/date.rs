//! A calendar date as the Tasks plugin writes one in a note: `YYYY-MM-DD`, a
//! day on the wall calendar with no time of day and no time zone. The
//! calendar is the proleptic Gregorian one, so the arithmetic is the same for
//! every year.
//!
//! The form has four-digit years, so every date here lies between 0000-01-01
//! and 9999-12-31. Arithmetic that would leave that range stops at its ends
//! (`from_days`, `add_days`) or says so (`from_days_checked`, `add_months`,
//! `add_years`), so that a date Tickpane writes can always be read back.

use std::fmt;

/// 0000-01-01 and 9999-12-31, counted in days since 1970-01-01.
const FIRST_DAY: i64 = -719_528;
const LAST_DAY: i64 = 2_932_896;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    /// The date, if it is one: a year the form can hold, a month from 1 to 12
    /// and a day that month has in that year.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date> {
        let valid = (0..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= Date::days_in_month(year, month);
        valid.then_some(Date { year, month, day })
    }

    /// Reads `YYYY-MM-DD` and nothing else: no other separators, no missing
    /// zeros, no time after it, and only dates the calendar has (2026-02-30
    /// is not one).
    pub fn parse(text: &str) -> Option<Date> {
        let bytes = text.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let number = |from: usize, to: usize| -> Option<u32> {
            bytes[from..to]
                .iter()
                .try_fold(0u32, |n, &b| b.is_ascii_digit().then(|| n * 10 + u32::from(b - b'0')))
        };
        let year = i32::try_from(number(0, 4)?).ok()?;
        let month = u8::try_from(number(5, 7)?).ok()?;
        let day = u8::try_from(number(8, 10)?).ok()?;
        Date::new(year, month, day)
    }

    /// `YYYY-MM-DD`, the form the plugin reads.
    pub fn format(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Days since 1970-01-01 (negative before it).
    pub fn to_days(self) -> i64 {
        days_from_civil(i64::from(self.year), i64::from(self.month), i64::from(self.day))
    }

    /// The date `days` after 1970-01-01, held to the range the form can write.
    pub fn from_days(days: i64) -> Date {
        let (year, month, day) = civil_from_days(days.clamp(FIRST_DAY, LAST_DAY));
        // The clamp keeps the year within 0..=9999, so these always fit.
        Date { year: year as i32, month: month as u8, day: day as u8 }
    }

    /// The date `days` after 1970-01-01, or None outside 0000-01-01 to 9999-12-31.
    pub fn from_days_checked(days: i64) -> Option<Date> {
        (FIRST_DAY..=LAST_DAY).contains(&days).then(|| Date::from_days(days))
    }

    /// `n` days later (earlier when negative), held to the range the form can write.
    pub fn add_days(self, n: i64) -> Date {
        Date::from_days(self.to_days().saturating_add(n))
    }

    /// 0 Sunday, 1 Monday … 6 Saturday. 1970-01-01 was a Thursday.
    pub fn weekday(self) -> u8 {
        (self.to_days() + 4).rem_euclid(7) as u8
    }

    /// 28 to 31; 0 for a month that does not exist, so that no day fits in it.
    pub fn days_in_month(year: i32, month: u8) -> u8 {
        match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if Date::is_leap_year(year) => 29,
            2 => 28,
            _ => 0,
        }
    }

    pub fn is_leap_year(year: i32) -> bool {
        year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
    }

    /// The last day of this date's month.
    pub fn end_of_month(self) -> Date {
        Date { day: Date::days_in_month(self.year, self.month), ..self }
    }

    /// `months` calendar months later, on the same day of the month or, when
    /// that month is shorter, on its last day (January 31 + 1 month = February
    /// 28 or 29). None when the year would leave 0000 to 9999.
    pub fn add_months(self, months: i64) -> Option<Date> {
        let index = i64::from(self.year)
            .checked_mul(12)?
            .checked_add(i64::from(self.month) - 1)?
            .checked_add(months)?;
        let year = i32::try_from(index.div_euclid(12)).ok()?;
        let month = (index.rem_euclid(12) + 1) as u8;
        let day = self.day.min(Date::days_in_month(year, month));
        Date::new(year, month, day)
    }

    /// `years` later on the same day, except that February 29 becomes February
    /// 28 in a year without one. None when the year would leave 0000 to 9999.
    pub fn add_years(self, years: i64) -> Option<Date> {
        let year = i32::try_from(i64::from(self.year).checked_add(years)?).ok()?;
        let day = self.day.min(Date::days_in_month(year, self.month));
        Date::new(year, self.month, day)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

// Days to and from a civil date, after Howard Hinnant's well-known
// algorithms ("chrono-compatible low-level date algorithms"), which count in
// 400-year eras so that they are exact for every year, before 1970 too.

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Date {
        Date::parse(text).unwrap_or_else(|| panic!("{text} is a date"))
    }

    #[test]
    fn reads_only_whole_valid_dates() {
        assert_eq!(Date::parse("2026-11-13"), Some(Date { year: 2026, month: 11, day: 13 }));
        assert_eq!(Date::parse("0000-01-01"), Some(Date { year: 0, month: 1, day: 1 }));
        assert_eq!(Date::parse("9999-12-31"), Some(Date { year: 9999, month: 12, day: 31 }));
        assert_eq!(Date::parse("2028-02-29"), Some(Date { year: 2028, month: 2, day: 29 }));
        assert_eq!(Date::parse("2000-02-29"), Some(Date { year: 2000, month: 2, day: 29 }));
        for text in [
            "",
            "2026-1-13",
            "2026-11-3",
            "2026/11/13",
            "2026-11-13T10:00",
            " 2026-11-13",
            "2026-11-13 ",
            "2026-13-01",
            "2026-00-10",
            "2026-11-00",
            "2026-11-31",
            "2026-02-29",
            "1900-02-29",
            "2100-02-29",
            "2026-02-30",
            "+026-11-13",
            "-026-11-13",
            "２０２６-11-13",
            "2026-1１-13",
            "abcd-ef-gh",
            "2026-11-1\u{301}",
            "📅📅-1",
        ] {
            assert_eq!(Date::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn writes_with_zeros() {
        assert_eq!(Date { year: 7, month: 3, day: 4 }.format(), "0007-03-04");
        assert_eq!(d("2026-11-13").format(), "2026-11-13");
        assert_eq!(d("2026-01-05").to_string(), "2026-01-05");
    }

    #[test]
    fn counts_days_from_1970() {
        assert_eq!(d("1970-01-01").to_days(), 0);
        assert_eq!(d("1970-01-02").to_days(), 1);
        assert_eq!(d("1969-12-31").to_days(), -1);
        assert_eq!(d("2000-03-01").to_days(), 11_017);
        assert_eq!(d("2026-11-13").to_days(), 20_770);
        assert_eq!(d("0000-01-01").to_days(), FIRST_DAY);
        assert_eq!(d("9999-12-31").to_days(), LAST_DAY);
    }

    #[test]
    fn days_go_there_and_back_for_every_day_of_many_years() {
        // Every day from 1896 to 2104 covers the century years and the leap years around them.
        let first = d("1896-01-01").to_days();
        let last = d("2104-12-31").to_days();
        let mut previous = Date::from_days(first - 1);
        for days in first..=last {
            let date = Date::from_days(days);
            assert_eq!(date.to_days(), days);
            assert!(date > previous, "{date} after {previous}");
            assert_eq!(Date::parse(&date.format()), Some(date));
            assert_eq!(date.weekday(), ((previous.weekday() + 1) % 7));
            previous = date;
        }
    }

    #[test]
    fn days_stop_at_the_ends_of_the_range() {
        assert_eq!(Date::from_days(i64::MIN), d("0000-01-01"));
        assert_eq!(Date::from_days(i64::MAX), d("9999-12-31"));
        assert_eq!(Date::from_days_checked(LAST_DAY + 1), None);
        assert_eq!(Date::from_days_checked(FIRST_DAY - 1), None);
        assert_eq!(Date::from_days_checked(0), Some(d("1970-01-01")));
        assert_eq!(d("9999-12-30").add_days(5), d("9999-12-31"));
        assert_eq!(d("0000-01-02").add_days(-5), d("0000-01-01"));
        assert_eq!(d("2026-11-13").add_days(i64::MAX), d("9999-12-31"));
        assert_eq!(d("2026-11-13").add_days(i64::MIN), d("0000-01-01"));
    }

    #[test]
    fn adds_days_across_month_and_year_ends() {
        assert_eq!(d("2026-12-31").add_days(1), d("2027-01-01"));
        assert_eq!(d("2027-01-01").add_days(-1), d("2026-12-31"));
        assert_eq!(d("2028-02-28").add_days(1), d("2028-02-29"));
        assert_eq!(d("2026-02-28").add_days(1), d("2026-03-01"));
        assert_eq!(d("2026-01-31").add_days(1), d("2026-02-01"));
        assert_eq!(d("2026-11-13").add_days(365), d("2027-11-13"));
        assert_eq!(d("2027-11-13").add_days(366), d("2028-11-13"));
    }

    #[test]
    fn knows_the_weekday() {
        assert_eq!(d("1970-01-01").weekday(), 4); // Thursday
        assert_eq!(d("2026-11-13").weekday(), 5); // Friday
        assert_eq!(d("2026-11-15").weekday(), 0); // Sunday
        assert_eq!(d("2026-11-16").weekday(), 1); // Monday
        assert_eq!(d("2000-01-01").weekday(), 6); // Saturday
        assert_eq!(d("1969-12-31").weekday(), 3); // Wednesday
        assert_eq!(d("0000-01-01").weekday(), 6); // Saturday, proleptic
    }

    #[test]
    fn knows_month_lengths_and_leap_years() {
        let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        for (index, length) in lengths.iter().enumerate() {
            assert_eq!(Date::days_in_month(2026, index as u8 + 1), *length);
        }
        assert_eq!(Date::days_in_month(2028, 2), 29);
        assert_eq!(Date::days_in_month(2000, 2), 29);
        assert_eq!(Date::days_in_month(1900, 2), 28);
        assert_eq!(Date::days_in_month(2100, 2), 28);
        assert_eq!(Date::days_in_month(2026, 0), 0);
        assert_eq!(Date::days_in_month(2026, 13), 0);
        assert!(Date::is_leap_year(2024) && Date::is_leap_year(2400) && !Date::is_leap_year(2026));
        assert_eq!(Date::new(2026, 2, 29), None);
        assert_eq!(Date::new(2026, 4, 31), None);
        assert_eq!(Date::new(10_000, 1, 1), None);
        assert_eq!(Date::new(-1, 1, 1), None);
        assert_eq!(d("2028-02-10").end_of_month(), d("2028-02-29"));
        assert_eq!(d("2026-04-10").end_of_month(), d("2026-04-30"));
    }

    #[test]
    fn adds_months_holding_the_day_to_the_month() {
        assert_eq!(d("2026-01-31").add_months(1), Some(d("2026-02-28")));
        assert_eq!(d("2028-01-31").add_months(1), Some(d("2028-02-29")));
        assert_eq!(d("2026-03-31").add_months(1), Some(d("2026-04-30")));
        assert_eq!(d("2026-12-15").add_months(1), Some(d("2027-01-15")));
        assert_eq!(d("2026-12-31").add_months(2), Some(d("2027-02-28")));
        assert_eq!(d("2026-11-13").add_months(12), Some(d("2027-11-13")));
        assert_eq!(d("2026-11-13").add_months(-11), Some(d("2025-12-13")));
        assert_eq!(d("2026-11-13").add_months(25), Some(d("2028-12-13")));
        assert_eq!(d("9999-12-01").add_months(1), None);
        assert_eq!(d("0000-01-01").add_months(-1), None);
        assert_eq!(d("2026-01-01").add_months(i64::MAX), None);
    }

    #[test]
    fn adds_years_moving_february_29_to_the_28th() {
        assert_eq!(d("2028-02-29").add_years(1), Some(d("2029-02-28")));
        assert_eq!(d("2028-02-29").add_years(4), Some(d("2032-02-29")));
        assert_eq!(d("2026-12-31").add_years(1), Some(d("2027-12-31")));
        assert_eq!(d("2026-11-13").add_years(-1), Some(d("2025-11-13")));
        assert_eq!(d("9999-01-01").add_years(1), None);
        assert_eq!(d("2026-01-01").add_years(i64::MAX), None);
    }

    #[test]
    fn orders_by_calendar() {
        assert!(d("2026-11-13") < d("2026-11-14"));
        assert!(d("2026-11-30") < d("2026-12-01"));
        assert!(d("2026-12-31") < d("2027-01-01"));
    }
}
