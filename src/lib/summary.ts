// The morning summary, page side: what today holds, in the few words a quiet
// notification has room for. The page reads the tasks and events exactly as
// the Today view and the Timeline do, and sends the result to the backend
// (src-tauri/src/summary.rs), which shows it once a day at the set time.
// Pure functions, so the rules can be tested.

import type { CalendarEvent, DaySummary } from "./backend";
import type { Day } from "./dates";
import { eventsOnDay } from "./events";
import { buildTimeline, type TimelineOptions } from "./timeline";
import { plainText } from "./todoist";
import { OVERDUE_GROUP, type ViewModel } from "./views";

/** The most lines the summary names; the backend keeps to it too. */
export const SUMMARY_ITEMS = 4;
/** The most characters a line has; the backend keeps to it too. */
export const SUMMARY_LINE_LENGTH = 80;

/** One line as the notification shows it: on one line, and at most 80 characters, ending in "…" when cut. */
export function summaryLine(text: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  const characters = Array.from(flat);
  return characters.length <= SUMMARY_LINE_LENGTH ? flat : `${characters.slice(0, SUMMARY_LINE_LENGTH - 1).join("").trimEnd()}…`;
}

/**
 * What today holds, from the Today view's model (`todayModel`, built for
 * `now`) and the calendar's events. `tasks` are those due today, not the
 * overdue ones, which `overdue` counts; `events` counts every event on today,
 * all-day ones included. `items` names at most four, in this order: the timed
 * events and tasks still ahead (an event under way counts), by time, as
 * "09:00 Stand-up"; then today's tasks without a time; then the all-day
 * events that are not over.
 */
export function daySummary(todayModel: ViewModel, events: readonly CalendarEvent[], today: Day, now: Date, options: TimelineOptions = {}): DaySummary {
  const line = buildTimeline(todayModel, events, today, now, options);
  const ahead = line.timed
    .filter((item) => !item.past)
    .map((item) => `${item.start} ${item.kind === "task" ? plainText(item.row.task.content) || "A task" : item.event.title}`);
  const untimed = line.allDayTasks.map((row) => plainText(row.task.content) || "A task");
  const allDay = line.allDayEvents.filter((row) => !row.past).map((row) => row.title);
  return {
    day: today,
    tasks: todayModel.groups.find((each) => each.id === "today")?.count ?? 0,
    overdue: todayModel.groups.find((each) => each.id === OVERDUE_GROUP)?.count ?? 0,
    events: eventsOnDay(events, today, now).length,
    items: [...ahead, ...untimed, ...allDay].slice(0, SUMMARY_ITEMS).map(summaryLine),
  };
}

/** The time the summary comes at when the setting cannot be read: 08:00. */
export const DEFAULT_SUMMARY_MINUTES = 480;

/** Minutes after midnight as a time field holds them, "08:00"; anything that is not a time of day is 08:00. */
export function minutesToTime(minutes: number): string {
  const valid = Number.isInteger(minutes) && minutes >= 0 && minutes < 24 * 60 ? minutes : DEFAULT_SUMMARY_MINUTES;
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${pad(Math.floor(valid / 60))}:${pad(valid % 60)}`;
}

/** A time field's "HH:MM" (seconds, if any, are dropped) as minutes after midnight; null when it is empty or not a time. */
export function timeToMinutes(text: string): number | null {
  const match = /^(\d{1,2}):(\d{2})(?::\d{2}(?:\.\d+)?)?$/.exec(text.trim());
  if (!match) return null;
  const hours = Number(match[1]);
  const minutes = Number(match[2]);
  return hours < 24 && minutes < 60 ? hours * 60 + minutes : null;
}
