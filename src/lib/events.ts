// Calendar events placed on the PC's local days. Events are read-only and never
// tasks: this only decides on which days an event shows and how its time is
// worded there. All-day events are dates (the end is the day after the last
// day, as Google gives it); timed events are instants with an offset, so their
// local day and time come from the PC's time zone, and daylight saving and
// other zones are right. Pure functions, so the rules can be tested.

import { addDays, dayOf, formatTime, type Day } from "./dates";
import type { CalendarEvent, EventTime } from "./backend";

/** One event as one day's list shows it. */
export interface EventRow {
  /** The event's own key, "<calendarId>|<eventId>". */
  key: string;
  event: CalendarEvent;
  title: string;
  /** What the time chip says: "All day", "10:00–11:00", "10:00 →", "until 17:00", "all day", or "10:00". */
  chip: string;
  /** Listed at the top of the day: all-day events, and a timed one that began on an earlier day. */
  top: boolean;
  /** The calendar's colour, only when it is exactly `#rrggbb`; otherwise null (the skin's event accent is used). */
  color: string | null;
  tentative: boolean;
  /** The event has ended: still shown on its day, muted. */
  past: boolean;
}

/** Where an event lies on the PC's calendar. */
export type EventSpan = {
  firstDay: Day;
  /** The last day the event touches (an end exactly at midnight does not touch the day it begins). */
  lastDay: Day;
} & (
  | { allDay: true; startAt: null; endAt: null }
  | {
      allDay: false;
      /** Milliseconds since the epoch. */
      startAt: number;
      /** After `startAt`, or the same for an event with no length (no end, or one not after the start). */
      endAt: number;
    }
);

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const HEX_COLOUR = /^#[0-9a-fA-F]{6}$/;

/** `#rrggbb` as it was given, or null. A calendar's colour comes from Google and is only used once it has this form. */
export function safeColor(value: string | null | undefined): string | null {
  return typeof value === "string" && HEX_COLOUR.test(value) ? value : null;
}

function dateOf(time: EventTime | null | undefined): Day | null {
  const date = time?.date?.trim();
  return date && DATE.test(date) ? date : null;
}

function instantOf(time: EventTime | null | undefined): number | null {
  const text = time?.dateTime?.trim();
  if (!text) return null;
  const at = new Date(text).getTime();
  return Number.isNaN(at) ? null : at;
}

/**
 * Where `event` lies, or null when its start cannot be read. The one reading
 * of an event's start and end for the lists, the details and the Timeline.
 */
export function spanOf(event: CalendarEvent): EventSpan | null {
  const startDay = dateOf(event.start);
  if (startDay !== null) {
    const endDay = dateOf(event.end);
    // `end` is the day after the last day; one day when it is missing or not after the start.
    const lastDay = endDay !== null && endDay > startDay ? addDays(endDay, -1) : startDay;
    return { allDay: true, firstDay: startDay, lastDay, startAt: null, endAt: null };
  }
  const startAt = instantOf(event.start);
  if (startAt === null) return null;
  const given = instantOf(event.end);
  // No end, or one that is not after the start: a moment, shown by its start only.
  const endAt = given !== null && given > startAt ? given : startAt;
  return {
    allDay: false,
    firstDay: dayOf(new Date(startAt)),
    lastDay: endAt > startAt ? dayOf(new Date(endAt - 1)) : dayOf(new Date(startAt)),
    startAt,
    endAt,
  };
}

/** The days an event touches, first to last, or an empty list when it cannot be read. */
export function eventDays(event: CalendarEvent): Day[] {
  const span = spanOf(event);
  if (!span) return [];
  const days: Day[] = [];
  // The limit only guards against a bad date far in the future.
  for (let day = span.firstDay, count = 0; day <= span.lastDay && count < 400; day = addDays(day, 1), count++) days.push(day);
  return days;
}

function rowFor(event: CalendarEvent, span: EventSpan, day: Day, now: number): EventRow {
  const base = { key: event.key, event, title: event.title, color: safeColor(event.color), tentative: event.tentative };
  if (span.allDay) return { ...base, chip: "All day", top: true, past: false };

  const { startAt, endAt } = span;
  const past = endAt < now;
  const starts = day === span.firstDay;
  const ends = day === span.lastDay;
  if (starts && ends) {
    const chip = endAt > startAt ? `${formatTime(startAt)}–${formatTime(endAt)}` : formatTime(startAt);
    return { ...base, chip, top: false, past };
  }
  if (starts) return { ...base, chip: `${formatTime(startAt)} →`, top: false, past: false };
  if (ends) return { ...base, chip: `until ${formatTime(endAt)}`, top: true, past };
  return { ...base, chip: "all day", top: true, past: false };
}

const byTitle = (a: EventRow, b: EventRow) =>
  a.title.localeCompare(b.title, undefined, { sensitivity: "base" }) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);

/**
 * The events that touch `day`, in the order a day lists them: all-day and
 * continuing events first, by title; then timed ones by start time, then by
 * title. An event that ended earlier today is still listed, marked `past`.
 */
export function eventsOnDay(events: readonly CalendarEvent[], day: Day, now: Date): EventRow[] {
  const at = now.getTime();
  const listed: { row: EventRow; startAt: number }[] = [];
  for (const event of events) {
    const span = spanOf(event);
    if (!span || day < span.firstDay || day > span.lastDay) continue;
    listed.push({ row: rowFor(event, span, day, at), startAt: span.startAt ?? 0 });
  }
  listed.sort((a, b) => {
    if (a.row.top !== b.row.top) return a.row.top ? -1 : 1;
    if (!a.row.top && a.startAt !== b.startAt) return a.startAt - b.startAt;
    return byTitle(a.row, b.row);
  });
  return listed.map((each) => each.row);
}

/** The events of each of `days`, for a view that lists several days; days without events are left out. */
export function eventsByDay(events: readonly CalendarEvent[], days: readonly Day[], now: Date): Map<Day, EventRow[]> {
  const byDay = new Map<Day, EventRow[]>();
  for (const day of days) {
    const rows = eventsOnDay(events, day, now);
    if (rows.length > 0) byDay.set(day, rows);
  }
  return byDay;
}

const dayFormat = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" });
const dayYearFormat = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short", year: "numeric" });

/** A day as an event's details word it: "Thu 12 Nov", with the year for a day outside `today`'s year. */
export function dayInWords(day: Day, today: Day): string {
  const [year, month, date] = day.split("-").map(Number);
  const shown = new Date(year, month - 1, date);
  return (year === Number(today.slice(0, 4)) ? dayFormat : dayYearFormat).format(shown);
}

/**
 * When an event is, in words, for its details: "Thu 12 Nov, 10:00–11:00",
 * "Thu 12 Nov, all day", "Thu 12 Nov – Sat 14 Nov, all day", or, across
 * midnight, "Thu 12 Nov 22:00 – Fri 13 Nov 02:00". The year is added for a
 * day outside `today`'s year.
 */
export function whenInWords(event: CalendarEvent, today: Day): string {
  const span = spanOf(event);
  if (!span) return "";
  const first = dayInWords(span.firstDay, today);
  if (span.allDay) {
    return span.lastDay === span.firstDay ? `${first}, all day` : `${first} – ${dayInWords(span.lastDay, today)}, all day`;
  }
  const { startAt, endAt } = span;
  if (endAt === startAt) return `${first}, ${formatTime(startAt)}`;
  if (span.lastDay === span.firstDay) return `${first}, ${formatTime(startAt)}–${formatTime(endAt)}`;
  return `${first} ${formatTime(startAt)} – ${dayInWords(span.lastDay, today)} ${formatTime(endAt)}`;
}
