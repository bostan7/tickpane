//! The PC's clock, read as the notes need it: today's date on the wall
//! calendar here, the local day a moment falls on, and when a local day
//! begins. Windows' own time-zone rules (daylight saving time included) do
//! the work, the same functions the Notion dates use.

use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Time::{
    GetDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, TzSpecificLocalTimeToSystemTimeEx,
    DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID,
};

use super::date::Date;

const DAY_MS: i64 = 86_400_000;
/// 100-nanosecond intervals from 1601-01-01 (a FILETIME's start) to 1970-01-01.
const FILETIME_UNIX_OFFSET: u64 = 116_444_736_000_000_000;

/// Unix milliseconds now.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

/// Today on the wall calendar here.
pub fn today() -> Date {
    local_date(now_ms())
}

/// A file time (100 ns since 1601) as Unix milliseconds.
pub fn filetime_to_ms(filetime: u64) -> u64 {
    filetime.saturating_sub(FILETIME_UNIX_OFFSET) / 10_000
}

/// Unix milliseconds as a file time.
pub fn ms_to_filetime(ms: u64) -> u64 {
    ms.saturating_mul(10_000).saturating_add(FILETIME_UNIX_OFFSET)
}

fn zone() -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    // SAFETY: a plain structure Windows fills in; zeroed is a valid value for it.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    (unsafe { GetDynamicTimeZoneInformation(&mut zone) } != TIME_ZONE_ID_INVALID).then_some(zone)
}

fn system_time(date: Date, ms_of_day: i64) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: date.year as u16,
        wMonth: u16::from(date.month),
        wDayOfWeek: u16::from(date.weekday()),
        wDay: u16::from(date.day),
        wHour: (ms_of_day / 3_600_000) as u16,
        wMinute: (ms_of_day / 60_000 % 60) as u16,
        wSecond: (ms_of_day / 1000 % 60) as u16,
        wMilliseconds: (ms_of_day % 1000) as u16,
    }
}

fn ms_of(time: &SYSTEMTIME) -> Option<i64> {
    let date = Date::new(i32::from(time.wYear), time.wMonth as u8, time.wDay as u8)?;
    let of_day = i64::from(time.wHour) * 3_600_000 + i64::from(time.wMinute) * 60_000 + i64::from(time.wSecond) * 1000 + i64::from(time.wMilliseconds);
    Some(date.to_days() * DAY_MS + of_day)
}

/// The local day a moment falls on. Should Windows not say, the UTC day.
pub fn local_date(ms: u64) -> Date {
    let utc_day = Date::from_days(ms as i64 / DAY_MS);
    let utc = system_time(utc_day, ms as i64 % DAY_MS);
    let local = zone().and_then(|zone| {
        // SAFETY: valid pointers to initialised structures, for the length of the call.
        let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
        (unsafe { SystemTimeToTzSpecificLocalTimeEx(&zone, &utc, &mut local) } != 0).then_some(local)
    });
    local.and_then(|local| Date::new(i32::from(local.wYear), local.wMonth as u8, local.wDay as u8)).unwrap_or(utc_day)
}

/// When a local day begins, in Unix milliseconds. Should Windows not say, UTC midnight.
pub fn local_midnight(date: Date) -> u64 {
    let local = system_time(date, 0);
    let utc = zone().and_then(|zone| {
        // SAFETY: as above.
        let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
        (unsafe { TzSpecificLocalTimeToSystemTimeEx(&zone, &local, &mut utc) } != 0).then_some(utc)
    });
    let ms = utc.as_ref().and_then(ms_of).unwrap_or(date.to_days() * DAY_MS);
    ms.max(0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_falls_on_the_local_day_that_begins_at_local_midnight() {
        let now = now_ms();
        let today = local_date(now);
        assert_eq!(today, super::today());
        let midnight = local_midnight(today);
        assert!(midnight <= now && now - midnight < 26 * 3_600_000, "{midnight} {now}");
        // The day before ends where today begins.
        assert_eq!(local_date(midnight), today);
        assert_eq!(local_date(midnight - 1), today.add_days(-1));
        assert_eq!(local_date(local_midnight(today.add_days(1))), today.add_days(1));
    }

    #[test]
    fn file_times_and_unix_milliseconds_turn_into_each_other() {
        assert_eq!(filetime_to_ms(FILETIME_UNIX_OFFSET), 0);
        assert_eq!(filetime_to_ms(ms_to_filetime(1_794_503_933_190)), 1_794_503_933_190);
        assert_eq!(filetime_to_ms(0), 0);
    }
}
