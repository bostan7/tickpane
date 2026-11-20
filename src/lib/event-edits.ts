// Adding, changing, moving and deleting Google Calendar events from the
// widget: what the event form holds, turned into Google's start and end in the
// PC's time zone and back; moves that keep an event's local time and its
// length; the edit that undoes a change; the checks the backend makes too; and
// the words for the Undo bar. Pure functions, so the rules can be tested.
//
// Google takes an all-day event as dates, its end being the day after the last
// day, and a timed one as instants written with their offset. Every start and
// end is written with all three keys, the unused ones null, so that a change
// from timed to all-day clears the time (src-tauri/src/google/calendar.rs
// sends them as they are).

import type { CalendarEvent, EventEdit, EventTime, GoogleStatus, NewEvent } from "./backend";
import { addDays, daysBetween, dayOf, formatDay, formatTime, parseDue, type Day } from "./dates";
import { clockOf, clockText, parseTime, type ClockTime } from "./edits";
import { dayInWords } from "./events";
import { plainText, type Task } from "./todoist";

/** What the event form holds. Times are the PC's local wall-clock times. */
export interface EventDraft {
  title: string;
  /** The day the event starts on. */
  day: Day;
  allDay: boolean;
  /** "HH:MM" on a 24-hour clock; only used when the event is not all day. */
  start: string;
  /** "HH:MM"; earlier on the clock than `start` means the next day (an evening to after midnight). */
  end: string;
  /** The last day of an all-day event; the same as `day` for a one-day event. */
  lastDay: Day;
}

/** The longest name the backend takes, in characters. */
export const MAX_TITLE = 1024;
/** The longest an event may last, in days. */
export const MAX_DAYS = 366;
/** How long an event made from a task lasts, in minutes. */
export const BLOCK_MINUTES = 30;
/** The times a form shows for an all-day event, in case it is made a timed one. */
const DEFAULT_START = "09:00";
const DEFAULT_END = "10:00";

/** The sentences, as the backend words them where it checks the same thing. */
export const NO_NAME = "Give the event a name.";
export const NAME_TOO_LONG = "That name is too long.";
export const END_BEFORE_START = "The end must be after the start.";
export const TOO_LONG = `An event can last at most ${MAX_DAYS} days.`;
export const NO_DAY = "Choose the day of the event.";
export const NO_TIMES = "Give a start and an end time, or tick All day.";
export const UNCLEAR_TIME = "That time is not clear. Try 14:30 or 2pm.";

const DATE = /^(\d{4})-(\d{2})-(\d{2})$/;
const CLOCK = /^([01]\d|2[0-3]):([0-5]\d)$/;
const pad = (value: number) => String(value).padStart(2, "0");

/** The PC's time zone as an IANA name, such as "Europe/Bucharest", or null when it cannot be known. */
export function localZone(): string | null {
  try {
    const zone = new Intl.DateTimeFormat().resolvedOptions().timeZone;
    return typeof zone === "string" && zone !== "" && zone !== "Etc/Unknown" ? zone : null;
  } catch {
    return null;
  }
}

/** Whether `text` is a real calendar day written `YYYY-MM-DD`. */
export function isDay(text: string): boolean {
  const match = DATE.exec(text);
  if (!match) return false;
  const date = new Date(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  return dayOf(date) === text;
}

function clockFrom(text: string): ClockTime | null {
  const match = CLOCK.exec(text);
  return match ? { hour: Number(match[1]), minute: Number(match[2]) } : null;
}

const minutesOf = (clock: ClockTime) => clock.hour * 60 + clock.minute;

/** The local moment `clock` on `day`. Where the clocks go forward, the browser moves a missing time on. */
function momentOf(day: Day, clock: ClockTime, second = 0): Date {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(year, month - 1, date, clock.hour, clock.minute, second);
}

/** An offset east of UTC, in minutes, as RFC 3339 writes it: "+02:00", "-05:30". */
export function offsetText(minutesEast: number): string {
  const whole = Math.round(minutesEast);
  const sign = whole < 0 ? "-" : "+";
  const size = Math.abs(whole);
  return `${sign}${pad(Math.floor(size / 60))}:${pad(size % 60)}`;
}

/** A local moment as RFC 3339 with the offset it has here: "2026-11-16T09:00:00+02:00". */
export function localDateTime(date: Date): string {
  return `${dayOf(date)}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}${offsetText(-date.getTimezoneOffset())}`;
}

const dateOnly = (day: Day): EventTime => ({ date: day, dateTime: null, timeZone: null });
const timed = (date: Date, zone: string | null): EventTime => ({ date: null, dateTime: localDateTime(date), timeZone: zone });

function dateOf(time: EventTime | null | undefined): Day | null {
  const date = time?.date?.trim();
  return date && isDay(date) ? date : null;
}

function instantOf(time: EventTime | null | undefined): number | null {
  const text = time?.dateTime?.trim();
  if (!text) return null;
  const at = new Date(text).getTime();
  return Number.isNaN(at) ? null : at;
}

const clockAt = (date: Date) => `${pad(date.getHours())}:${pad(date.getMinutes())}`;

/** What a typed time field means as "HH:MM": "9" is "09:00", "2:30pm" is "14:30". Text that is not a time comes back as it is. */
export function typedClock(text: string): string {
  const time = parseTime(text);
  return time ? clockText(time) : text.trim();
}

/** Where a draft's times lie, or why they cannot be read. */
type Placed = { allDay: true; firstDay: Day; endDay: Day } | { allDay: false; startAt: Date; endAt: Date } | { problem: string };

function place(draft: EventDraft): Placed {
  if (!isDay(draft.day)) return { problem: NO_DAY };
  if (draft.allDay) {
    if (!isDay(draft.lastDay) || draft.lastDay < draft.day) return { problem: END_BEFORE_START };
    const endDay = addDays(draft.lastDay, 1);
    if (daysBetween(draft.day, endDay) > MAX_DAYS) return { problem: TOO_LONG };
    return { allDay: true, firstDay: draft.day, endDay };
  }
  if (draft.start.trim() === "" || draft.end.trim() === "") return { problem: NO_TIMES };
  const start = clockFrom(draft.start);
  const end = clockFrom(draft.end);
  if (!start || !end) return { problem: UNCLEAR_TIME };
  // An end earlier on the clock than the start is on the next day: an evening to after midnight. The same time is no event.
  if (minutesOf(end) === minutesOf(start)) return { problem: END_BEFORE_START };
  const endDay = minutesOf(end) < minutesOf(start) ? addDays(draft.day, 1) : draft.day;
  const startAt = momentOf(draft.day, start);
  const endAt = momentOf(endDay, end);
  // A time the clocks skip when they go forward does not exist here.
  if (clockAt(startAt) !== draft.start) return { problem: missingTime(draft.start, draft.day) };
  if (clockAt(endAt) !== draft.end) return { problem: missingTime(draft.end, endDay) };
  if (endAt.getTime() <= startAt.getTime()) return { problem: END_BEFORE_START };
  return { allDay: false, startAt, endAt };
}

function missingTime(clock: string, day: Day): string {
  return `There is no ${clock} on ${dayInWords(day, day)} here: the clocks go forward.`;
}

/**
 * Why the draft cannot be saved, as a sentence, or null when it can: a name
 * (1 to 1024 characters, as the backend counts them), a real day, times as
 * "HH:MM" with the end after the start, and at most 366 days.
 */
export function checkDraft(draft: EventDraft): string | null {
  const title = draft.title.trim();
  if (title === "") return NO_NAME;
  if ([...title].length > MAX_TITLE) return NAME_TOO_LONG;
  const placed = place(draft);
  return "problem" in placed ? placed.problem : null;
}

/**
 * Google's start and end for the draft, or null when it has a problem
 * (`checkDraft`). All-day: dates, the end the day after `lastDay`. Timed: the
 * local times with the offset they have here, and `zone` as the time zone.
 */
export function timesOf(draft: EventDraft, zone: string | null): { start: EventTime; end: EventTime } | null {
  const placed = place(draft);
  if ("problem" in placed) return null;
  if (placed.allDay) return { start: dateOnly(placed.firstDay), end: dateOnly(placed.endDay) };
  return { start: timed(placed.startAt, zone), end: timed(placed.endAt, zone) };
}

/** The new event the draft describes, on calendar `calendarId`, or null when the draft has a problem. */
export function newEventOf(draft: EventDraft, calendarId: string, zone: string | null): NewEvent | null {
  if (checkDraft(draft) !== null) return null;
  const times = timesOf(draft, zone);
  return times ? { calendarId, title: draft.title.trim(), start: times.start, end: times.end } : null;
}

/** The form for an event as it is, in local time. */
export function draftOf(event: CalendarEvent): EventDraft {
  const title = event.title;
  const firstDate = dateOf(event.start);
  if (firstDate !== null) {
    const endDate = dateOf(event.end);
    const lastDay = endDate !== null && endDate > firstDate ? addDays(endDate, -1) : firstDate;
    return { title, day: firstDate, allDay: true, start: DEFAULT_START, end: DEFAULT_END, lastDay };
  }
  const startAt = instantOf(event.start);
  if (startAt === null) return { title, day: "", allDay: false, start: "", end: "", lastDay: "" };
  const endAt = instantOf(event.end);
  const start = new Date(startAt);
  const end = new Date(endAt !== null && endAt > startAt ? endAt : startAt);
  return { title, day: dayOf(start), allDay: false, start: clockAt(start), end: clockAt(end), lastDay: dayOf(start) };
}

/** The draft moved to start on `day`. An all-day event keeps its number of days. */
export function withDay(draft: EventDraft, day: Day): EventDraft {
  if (!isDay(day)) return { ...draft, day };
  const length = isDay(draft.day) && isDay(draft.lastDay) && draft.lastDay >= draft.day ? daysBetween(draft.day, draft.lastDay) : 0;
  return { ...draft, day, lastDay: addDays(day, length) };
}

/**
 * The event to add for a task ("Add to calendar"): the task's name as plain
 * text, on its day (today for an overdue or undated one), at its time of day,
 * or else at the next half hour from now, for 30 minutes.
 */
export function draftForTask(task: Pick<Task, "content" | "due">, today: Day, now: Date): EventDraft {
  const due = parseDue(task.due);
  const upcoming = due !== null && due.day >= today;
  let day = upcoming ? due.day : today;
  let start = upcoming ? clockOf(task.due) : null;
  if (start === null) {
    const next = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours(), now.getMinutes() < 30 ? 30 : 60);
    start = { hour: next.getHours(), minute: next.getMinutes() };
    // Just before midnight, the next half hour is tomorrow's.
    if (day === dayOf(now) && dayOf(next) !== day) day = dayOf(next);
  }
  const endMinutes = (minutesOf(start) + BLOCK_MINUTES) % 1440;
  const end = { hour: Math.floor(endMinutes / 60), minute: endMinutes % 60 };
  return { title: plainText(task.content), day, allDay: false, start: clockText(start), end: clockText(end), lastDay: day };
}

/** The form for a new event: no name yet, today at the next half hour from now, for 30 minutes. */
export function blankDraft(today: Day, now: Date): EventDraft {
  return draftForTask({ content: "", due: null }, today, now);
}

/** What the add box adds: a task, or a calendar event. */
export type AddMode = "task" | "event";

/** Whether the fields that place the event differ between two drafts; the hidden ones are not looked at. */
function timesDiffer(before: EventDraft, after: EventDraft): boolean {
  if (before.allDay !== after.allDay || before.day !== after.day) return true;
  return after.allDay ? before.lastDay !== after.lastDay : before.start !== after.start || before.end !== after.end;
}

/** Whether `times` place an event where `event` already is: the same dates, or the same instants. */
function sameTimes(times: { start: EventTime; end: EventTime }, event: CalendarEvent): boolean {
  if (times.start.date !== null) return times.start.date === dateOf(event.start) && times.end.date === dateOf(event.end);
  return instantOf(times.start) === instantOf(event.start) && instantOf(times.end) === instantOf(event.end) && dateOf(event.start) === null;
}

/** The time zones a timed event's new start and end are written with: its own, when it has them, else the PC's. */
function zonesOf(event: CalendarEvent, zone: string | null): { start: string | null; end: string | null } {
  const start = event.start.timeZone || zone;
  return { start, end: event.end.timeZone || start };
}

/**
 * What saving the form changes about `event`: the name (trimmed) when it
 * differs, and the start and end together when the day or the times were
 * changed. Null when nothing changes, or when the draft has a problem. A timed
 * event keeps its own time zone.
 */
export function editOf(event: CalendarEvent, draft: EventDraft, zone: string | null): EventEdit | null {
  if (checkDraft(draft) !== null) return null;
  const edit: EventEdit = {};
  const title = draft.title.trim();
  if (title !== event.title) edit.title = title;
  if (timesDiffer(draftOf(event), draft)) {
    const times = timesOf(draft, null);
    if (times && !sameTimes(times, event)) {
      if (times.start.dateTime !== null) {
        const zones = zonesOf(event, zone);
        times.start.timeZone = zones.start;
        times.end.timeZone = zones.end;
      }
      edit.start = times.start;
      edit.end = times.end;
    }
  }
  return Object.keys(edit).length > 0 ? edit : null;
}

/**
 * The edit that moves `event` to start on `day`: a timed event at the same
 * local time and for as long as before, keeping its own time zone; an all-day
 * event for the same number of days. Null when it starts on that day already,
 * or when its start cannot be read.
 */
export function moveToDay(event: CalendarEvent, day: Day, zone: string | null): EventEdit | null {
  if (!isDay(day)) return null;
  const firstDate = dateOf(event.start);
  if (firstDate !== null) {
    if (firstDate === day) return null;
    const endDate = dateOf(event.end);
    const length = endDate !== null && endDate > firstDate ? daysBetween(firstDate, endDate) : 1;
    return { start: dateOnly(day), end: dateOnly(addDays(day, length)) };
  }
  const startAt = instantOf(event.start);
  if (startAt === null) return null;
  const start = new Date(startAt);
  if (dayOf(start) === day) return null;
  const endAt = instantOf(event.end);
  const length = endAt !== null && endAt > startAt ? endAt - startAt : 0;
  const moved = momentOf(day, { hour: start.getHours(), minute: start.getMinutes() }, start.getSeconds());
  const zones = zonesOf(event, zone);
  return { start: timed(moved, zones.start), end: timed(new Date(moved.getTime() + length), zones.end) };
}

const copyOf = (time: EventTime): EventTime => ({ date: time.date ?? null, dateTime: time.dateTime ?? null, timeZone: time.timeZone ?? null });

/**
 * What the backend shows for an event without a title: `NO_TITLE` in
 * src-tauri/src/google/calendar.rs, which must stay the same.
 */
export const NO_TITLE = "(No title)";

/**
 * The edit that puts back what `edit` changes about `event`: its old name,
 * its old start and end exactly as it had them. An event that had no title
 * gets none back (an empty title, which the backend takes as removing it),
 * not the placeholder it was shown with.
 */
export function undoEditOf(event: CalendarEvent, edit: EventEdit): EventEdit {
  const undo: EventEdit = {};
  if (edit.title !== undefined) undo.title = event.title === NO_TITLE ? "" : event.title;
  if (edit.start !== undefined || edit.end !== undefined) {
    undo.start = copyOf(event.start);
    undo.end = copyOf(event.end);
  }
  return undo;
}

// The words for the Undo bar and the add box, in the style of moves.ts.

/** "Moved “Dentist” to Tomorrow". */
export function eventMoveSummary(event: Pick<CalendarEvent, "title">, day: Day, today: Day): string {
  return `Moved “${event.title}” to ${formatDay(day, today)}`;
}

/** "Changed “Dentist”", by the name it has after the change. */
export function eventChangeSummary(event: Pick<CalendarEvent, "title">, edit: EventEdit): string {
  return `Changed “${edit.title ?? event.title}”`;
}

/** "Deleted “Dentist”". */
export function eventDeleteSummary(event: Pick<CalendarEvent, "title">): string {
  return `Deleted “${event.title}”`;
}

/**
 * What the add box says once an event is added, from the event as it came
 * back: "Added “Dentist” to Personal, Mon 16 Nov, 09:00", or for an all-day
 * one "…, Mon 16 Nov, all day" (the year is added outside `today`'s year).
 */
export function eventAddedSummary(event: CalendarEvent, today: Day): string {
  const head = `Added “${event.title}” to ${event.calendarName}`;
  const firstDate = dateOf(event.start);
  if (firstDate !== null) return `${head}, ${dayInWords(firstDate, today)}, all day`;
  const startAt = instantOf(event.start);
  if (startAt === null) return head;
  return `${head}, ${dayInWords(dayOf(new Date(startAt)), today)}, ${formatTime(startAt)}`;
}

/**
 * Why an event cannot be changed from the widget, as a quiet line for its
 * details, or null when it can. An Outlook event's line does not mention
 * Google.
 */
export function readOnlyReason(event: Pick<CalendarEvent, "editable" | "provider">, google: Pick<GoogleStatus, "calendarWriteAllowed"> | null | undefined): string | null {
  if (event.editable) return null;
  if (event.provider === "outlook") return "Outlook events are shown read-only.";
  if (!google?.calendarWriteAllowed) return "To change events here, sign in to Google again with “Add and change events” ticked (Settings → Google).";
  return "Tickpane changes only your own events without guests, on calendars you own. Change this one in Google Calendar.";
}
