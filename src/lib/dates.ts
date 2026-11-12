// Due dates: parsing what Todoist sends, and wording it the way a person would.
// Everything is in the PC's local time zone, since "today" on a desktop widget
// means today where the PC is.

import type { Due } from "./todoist";

/** A calendar day as `YYYY-MM-DD`. Sorts and compares correctly as text. */
export type Day = string;

export interface DueMoment {
  day: Day;
  /** Milliseconds since the epoch when the task has a time of day, otherwise null. */
  at: number | null;
}

const pad = (value: number) => String(value).padStart(2, "0");

export function dayOf(date: Date): Day {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

// 2026-11-09 | 2026-11-09T09:00:00 | 2026-11-09T08:00:00Z | 2026-11-09T09:00:00.000+01:00
const DUE_PATTERN = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d+)?)?\s*(Z|[+-]\d{2}:?\d{2})?)?$/;

export function parseDue(due: Due | null | undefined): DueMoment | null {
  if (!due) return null;
  const match = DUE_PATTERN.exec((due.datetime ?? due.date ?? "").trim());
  if (!match) return null;
  const [, year, month, day, hour, minute, second, zone] = match;
  if (hour === undefined) return { day: `${year}-${month}-${day}`, at: null };

  let date: Date;
  if (zone) {
    // A fixed instant: convert it to local time.
    const offset = zone === "Z" || zone.includes(":") ? zone : `${zone.slice(0, 3)}:${zone.slice(3)}`;
    date = new Date(`${year}-${month}-${day}T${hour}:${minute}:${second ?? "00"}${offset}`);
  } else {
    // A wall time with a time zone named (Notion sends that): the time in that zone. An unknown zone is read as floating.
    const instant = due.timezone ? wallTimeInZone(+year, +month, +day, +hour, +minute, +(second ?? 0), due.timezone) : null;
    // No zone: a "floating" time, meant as wall-clock time wherever the user is.
    date = instant !== null ? new Date(instant) : new Date(+year, +month - 1, +day, +hour, +minute, +(second ?? 0));
  }
  if (Number.isNaN(date.getTime())) return null;
  return { day: dayOf(date), at: date.getTime() };
}

/**
 * The instant, in milliseconds since the epoch, at which the clocks in the IANA
 * zone `timeZone` show the given wall time; null when the zone is not known.
 */
function wallTimeInZone(year: number, month: number, day: number, hour: number, minute: number, second: number, timeZone: string): number | null {
  let format: Intl.DateTimeFormat;
  try {
    format = new Intl.DateTimeFormat("en-US", { timeZone, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
  } catch {
    return null;
  }
  // What the zone's clocks show at an instant, as if that were UTC; minus the instant is the zone's offset.
  const offsetAt = (instant: number) => {
    const parts: Record<string, number> = {};
    for (const part of format.formatToParts(instant)) if (part.type !== "literal") parts[part.type] = Number(part.value);
    return Date.UTC(parts.year, parts.month - 1, parts.day, parts.hour % 24, parts.minute, parts.second) - instant;
  };
  const wall = Date.UTC(year, month - 1, day, hour, minute, second);
  // The offset at the wall time taken as UTC is close; the offset at the result settles it across a change of clocks.
  const first = wall - offsetAt(wall);
  return wall - offsetAt(first);
}

function dateOfDay(day: Day): Date {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(year, month - 1, date);
}

export function addDays(day: Day, count: number): Day {
  const date = dateOfDay(day);
  date.setDate(date.getDate() + count);
  return dayOf(date);
}

/** 0 (Sunday) to 6 (Saturday). */
export function weekdayOf(day: Day): number {
  return dateOfDay(day).getDay();
}

/** Whole days from `from` to `to`; negative when `to` is earlier. */
export function daysBetween(from: Day, to: Day): number {
  const utc = (day: Day) => {
    const [year, month, date] = day.split("-").map(Number);
    return Date.UTC(year, month - 1, date);
  };
  return Math.round((utc(to) - utc(from)) / 86_400_000);
}

const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const weekdayShort = new Intl.DateTimeFormat(undefined, { weekday: "short" });
const weekdayLong = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const dayMonth = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short" });
const dayMonthYear = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });

export function formatTime(at: number): string {
  return timeFormat.format(at);
}

/** "Today", "Tomorrow", "Yesterday", a weekday within the coming week, otherwise a date. */
export function formatDay(day: Day, today: Day): string {
  const delta = daysBetween(today, day);
  if (delta === 0) return "Today";
  if (delta === 1) return "Tomorrow";
  if (delta === -1) return "Yesterday";
  const date = dateOfDay(day);
  if (delta > 1 && delta < 7) return weekdayShort.format(date);
  return day.slice(0, 4) === today.slice(0, 4) ? dayMonth.format(date) : dayMonthYear.format(date);
}

/** Heading for a day in the Upcoming view, such as "Tomorrow · Tue 10 Nov". */
export function formatDayHeading(day: Day, today: Day): string {
  const date = dateOfDay(day);
  const delta = daysBetween(today, day);
  if (delta === 0) return `Today · ${weekdayShort.format(date)} ${dayMonth.format(date)}`;
  if (delta === 1) return `Tomorrow · ${weekdayShort.format(date)} ${dayMonth.format(date)}`;
  return `${weekdayLong.format(date)} · ${dayMonth.format(date)}`;
}
