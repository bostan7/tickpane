// The Timeline: today laid out by time. From the Today view's model and the
// calendar events it makes the overdue tasks, an all-day part (all-day and
// continuing events, and today's tasks without a time of day), then the
// timed events and tasks together by start, each with the free time before
// it, and where the line that says "now" goes. Pure functions, so the rules
// can be tested; src/widget/Timeline.svelte draws it.

import type { CalendarEvent } from "./backend";
import { formatTime, parseDue, type Day } from "./dates";
import { eventsOnDay, spanOf, type EventRow } from "./events";
import { plainText } from "./todoist";
import { OVERDUE_GROUP, type Row, type ViewModel } from "./views";

interface TimedCommon {
  /** Unique in the timeline: "task:<id>" (with its source in front of the id when tagged, "task:notion|<id>") or "event:<key>". */
  key: string;
  /** Milliseconds since the epoch. */
  startAt: number;
  /** The same as `startAt` for a task, and for an event with no length. */
  endAt: number;
  /** The start, written the way the lists write a time. */
  start: string;
  /** The end of an event that has a length, written the same way; null for a task. */
  end: string | null;
  /** An event that goes on past midnight, into tomorrow. */
  continues: boolean;
  /** Free minutes between the latest end so far and this start; 0 when they overlap, null for the first item. */
  freeBefore: number | null;
  /** When that free time begins, while there is some; null otherwise. */
  freeFrom: number | null;
  /** Over: an event that has ended, a task whose time has gone by. */
  past: boolean;
}

/** One task or event with a time of day, as the axis lists it. */
export type TimedItem = (TimedCommon & { kind: "task"; row: Row }) | (TimedCommon & { kind: "event"; event: EventRow });

export interface Timeline {
  /** The Overdue list, as Today shows it. */
  overdue: Row[];
  /** All-day events and events that began on an earlier day, in the order a day lists them. */
  allDayEvents: EventRow[];
  /** Today's tasks without a time of day, in Today's order. */
  allDayTasks: Row[];
  /** Events and tasks with a time, by start. */
  timed: TimedItem[];
  /** The now line goes before `timed[nowIndex]`: the first item that starts after now, or after them all (`timed.length`). */
  nowIndex: number;
  /** "Now 13:20". */
  nowLabel: string;
  /** The moment it was made for, in milliseconds since the epoch. */
  now: number;
}

export interface TimelineOptions {
  /** False for a source that has no times of day: every task is then in the all-day part. */
  timesOfDay?: boolean;
}

const byTitle = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });

/**
 * Lays out today. `todayModel` is what `buildView` gives for Today (or the
 * Timeline, which is the same); its Overdue and today groups give the tasks,
 * read exactly as the lists read them. `events` are the calendar's events,
 * of which those touching `today` are taken. Timed items are ordered by
 * start; at the same time, events come before tasks, then by name.
 */
export function buildTimeline(todayModel: ViewModel, events: readonly CalendarEvent[], today: Day, now: Date, options: TimelineOptions = {}): Timeline {
  const timesOfDay = options.timesOfDay ?? true;
  const at = now.getTime();
  const overdue = todayModel.groups.find((each) => each.id === OVERDUE_GROUP)?.rows ?? [];
  const todays = todayModel.groups.find((each) => each.id === "today")?.rows ?? [];

  const allDayTasks: Row[] = [];
  // The free time is filled in once they are in order.
  const unsorted: { item: TimedItem; title: string }[] = [];
  for (const row of todays) {
    const due = timesOfDay ? parseDue(row.task.due) : null;
    if (due?.at == null) {
      allDayTasks.push(row);
      continue;
    }
    const start = due.at;
    unsorted.push({
      item: { kind: "task", row, key: `task:${row.task.source ? `${row.task.source}|` : ""}${row.task.id}`, startAt: start, endAt: start, start: formatTime(start), end: null, continues: false, freeBefore: null, freeFrom: null, past: start < at },
      title: plainText(row.task.content),
    });
  }

  const allDayEvents: EventRow[] = [];
  for (const row of eventsOnDay(events, today, now)) {
    // Where the event lies, read as the lists read it: a timed one that is not at the top starts today.
    const span = row.top ? null : spanOf(row.event);
    if (span === null || span.allDay) {
      allDayEvents.push(row);
      continue;
    }
    // An end that is missing or not after the start makes a moment: `endAt` is then `startAt`.
    const { startAt: start, endAt: end } = span;
    unsorted.push({
      item: {
        kind: "event",
        event: row,
        key: `event:${row.key}`,
        startAt: start,
        endAt: end,
        start: formatTime(start),
        end: end > start ? formatTime(end) : null,
        // A moment's last day is the day it starts, today.
        continues: span.lastDay > today,
        freeBefore: null,
        freeFrom: null,
        past: end < at,
      },
      title: row.title,
    });
  }

  unsorted.sort(
    (a, b) =>
      a.item.startAt - b.item.startAt ||
      (a.item.kind === b.item.kind ? 0 : a.item.kind === "event" ? -1 : 1) ||
      byTitle(a.title, b.title) ||
      (a.item.key < b.item.key ? -1 : a.item.key > b.item.key ? 1 : 0),
  );

  const timed: TimedItem[] = [];
  let latestEnd: number | null = null;
  for (const { item } of unsorted) {
    const free = latestEnd === null ? null : Math.max(0, Math.round((item.startAt - latestEnd) / 60_000));
    timed.push({ ...item, freeBefore: free, freeFrom: free !== null && free > 0 ? latestEnd : null });
    latestEnd = latestEnd === null ? item.endAt : Math.max(latestEnd, item.endAt);
  }

  const after = timed.findIndex((item) => item.startAt > at);
  return {
    overdue,
    allDayEvents,
    allDayTasks,
    timed,
    nowIndex: after < 0 ? timed.length : after,
    nowLabel: `Now ${formatTime(at)}`,
    now: at,
  };
}

/**
 * Whether a time as the lists write it has more than digits and separators,
 * such as the "AM" of "10:00 AM" on a 12-hour clock: the axis then needs a
 * wider column for its times than "10:00" does, or they break onto two lines.
 */
export function hasDayPeriod(time: string): boolean {
  return /[^\d\s:.  ]/u.test(time);
}

/** A gap of this many free minutes or more says when it is free. */
export const FREE_LABEL_MINUTES = 60;
/** How the free time is drawn: a pixel for every four minutes, at least 2 and at most 36, so that a long morning does not push the day out of a 360-pixel widget. */
export const MINUTES_PER_PIXEL = 4;
export const GAP_MIN_PX = 2;
export const GAP_MAX_PX = 36;
/** The room a gap's label needs. */
export const FREE_LABEL_PX = 15;

/** The height, in pixels, of a stretch of free minutes; nothing for none. */
export function gapHeight(minutes: number | null): number {
  if (minutes === null || minutes <= 0) return 0;
  return Math.min(GAP_MAX_PX, Math.max(GAP_MIN_PX, Math.round(minutes / MINUTES_PER_PIXEL)));
}

/** "Free 10:00–12:00", for free time of an hour or more before `item`; null otherwise. */
export function freeLabel(item: Pick<TimedItem, "freeBefore" | "freeFrom" | "startAt">): string | null {
  if (item.freeBefore === null || item.freeBefore < FREE_LABEL_MINUTES || item.freeFrom === null) return null;
  return `Free ${formatTime(item.freeFrom)}–${formatTime(item.startAt)}`;
}

/** The free time before an item as drawn: a part above the now line (or all of it) and a part below, in pixels, and which part has the label. */
export interface GapParts {
  top: number;
  bottom: number;
  label: "top" | "bottom" | null;
}

/**
 * How the free time before `item` is drawn. `nowHere` says the now line goes
 * just before this item: it then sits inside the gap, at the point the time
 * has reached (at the top while now is before the free time begins), and the
 * label goes in the larger part, which is made tall enough for it.
 */
export function gapParts(item: Pick<TimedItem, "freeBefore" | "freeFrom" | "startAt">, nowHere: boolean, now: number): GapParts {
  const height = gapHeight(item.freeBefore);
  const labelled = freeLabel(item) !== null;
  if (!nowHere || item.freeFrom === null || height === 0) {
    return { top: labelled ? Math.max(height, FREE_LABEL_PX) : height, bottom: 0, label: labelled ? "top" : null };
  }
  const length = item.startAt - item.freeFrom;
  const share = length > 0 ? Math.min(1, Math.max(0, (now - item.freeFrom) / length)) : 0;
  const top = Math.round(height * share);
  const bottom = height - top;
  if (!labelled) return { top, bottom, label: null };
  // What is left of the free time is what matters: a tie goes below the line.
  return top > bottom ? { top: Math.max(top, FREE_LABEL_PX), bottom, label: "top" } : { top, bottom: Math.max(bottom, FREE_LABEL_PX), label: "bottom" };
}
