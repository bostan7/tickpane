// The done history, page side: the week strip at the top of Done today, the
// streak, and what an earlier day's list shows. The backend keeps the history
// on this PC (src-tauri/src/history.rs); today's count is always the live
// list's, the one the footer counts. Days are the PC's own, as everywhere.
// Pure functions, so the rules can be tested.

import type { DoneHistory, SourceKind } from "./backend";
import { addDays, daysBetween, dayOf, formatTime, type Day } from "./dates";
import { plainText } from "./todoist";

/** One day of the week strip. */
export interface WeekDay {
  day: Day;
  /** How many were completed that day. */
  count: number;
  /** The short weekday, "Mon". */
  label: string;
  /** Its first letter, which the strip shows. */
  letter: string;
  isToday: boolean;
}

/** How many days the strip shows: the week ending today. */
export const WEEK_DAYS = 7;
/** How far back a streak is followed; the backend keeps counts for 730 days. */
const STREAK_LIMIT = 800;

const weekdayShort = new Intl.DateTimeFormat(undefined, { weekday: "short" });
const weekdayLong = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const dayLong = new Intl.DateTimeFormat(undefined, { weekday: "long", day: "numeric", month: "long" });

function dateOfDay(day: Day): Date {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(year, month - 1, date);
}

/** How many were completed on each of the PC's days, from the history: its entries by the day they were completed on, and the older days' counts. */
export function dayCounts(history: DoneHistory | null): Map<Day, number> {
  const counts = new Map<Day, number>();
  if (!history) return counts;
  for (const { day, count } of history.counts) {
    if (count > 0) counts.set(day, (counts.get(day) ?? 0) + count);
  }
  for (const entry of history.entries) {
    const day = dayOf(new Date(entry.completedAt));
    counts.set(day, (counts.get(day) ?? 0) + 1);
  }
  return counts;
}

/** A day's count: today's from the live list when it is known, else from the history. */
function countOn(counts: Map<Day, number>, day: Day, today: Day, todayCount: number | null): number {
  return day === today && todayCount !== null ? todayCount : (counts.get(day) ?? 0);
}

/**
 * The seven days ending today, oldest first. `todayCount` is how many the
 * live Done today list holds (null while it is not known yet, and then the
 * history's own count for today is taken).
 */
export function doneWeek(history: DoneHistory | null, todayCount: number | null, today: Day): WeekDay[] {
  const counts = dayCounts(history);
  const week: WeekDay[] = [];
  for (let back = WEEK_DAYS - 1; back >= 0; back--) {
    const day = addDays(today, -back);
    const label = weekdayShort.format(dateOfDay(day));
    week.push({ day, count: countOn(counts, day, today, todayCount), label, letter: Array.from(label)[0] ?? "", isToday: back === 0 });
  }
  return week;
}

/**
 * How many days in a row have at least one completion, ending today; while
 * today has none yet, ending yesterday, so that a morning does not break the
 * streak. 0 when yesterday and today both have none.
 */
export function doneStreak(history: DoneHistory | null, todayCount: number | null, today: Day): number {
  const counts = dayCounts(history);
  let day = countOn(counts, today, today, todayCount) > 0 ? today : addDays(today, -1);
  let streak = 0;
  while (streak < STREAK_LIMIT && countOn(counts, day, today, todayCount) > 0) {
    streak++;
    day = addDays(day, -1);
  }
  return streak;
}

/** "4 days in a row", for a streak of two days or more; null otherwise. */
export function streakLabel(streak: number): string | null {
  return streak >= 2 ? `${streak} days in a row` : null;
}

/** The highest count of the week, at least 1, which the bars are scaled to. */
export function weekTop(week: readonly WeekDay[]): number {
  return Math.max(1, ...week.map((each) => each.count));
}

/** How full a day's bar is, from 0 to 1. */
export function barShare(count: number, top: number): number {
  return top > 0 ? Math.min(1, Math.max(0, count / top)) : 0;
}

/** Whether anything was completed in the week. */
export function weekHasDone(week: readonly WeekDay[]): boolean {
  return week.some((each) => each.count > 0);
}

/** The footer offers "Done this week" when today's count is 0 or not known, but the week has completions. */
export function showsWeekButton(todayCount: number | null, week: readonly WeekDay[]): boolean {
  return (todayCount === null || todayCount === 0) && weekHasDone(week);
}

/** What a day's button in the strip says to a screen reader and in its tooltip: "Today: 3 done", "Monday, 9 November: nothing done". */
export function weekDayTitle(each: Pick<WeekDay, "day" | "count" | "isToday">): string {
  const name = each.isToday ? "Today" : dayLong.format(dateOfDay(each.day));
  return `${name}: ${each.count === 0 ? "nothing done" : `${each.count} done`}`;
}

/** The heading of a day's list: "Done today", "Done yesterday", "Done on Monday". */
export function doneHeading(day: Day, today: Day): string {
  const delta = daysBetween(today, day);
  if (delta === 0) return "Done today";
  if (delta === -1) return "Done yesterday";
  return `Done on ${weekdayLong.format(dateOfDay(day))}`;
}

/** What an empty day's list says. */
export function nothingDone(day: Day, today: Day): string {
  return day === today ? "Nothing completed yet today." : "Nothing completed that day.";
}

/** One completion of an earlier day, as its list shows it. */
export interface HistoryRow {
  key: string;
  /** The task's name as plain text. */
  name: string;
  /** When it was completed, written the way the lists write a time. */
  time: string;
  /** Its project, only when it was completed in a source that is shown (another source's projects are not known here). */
  projectId: string | null;
  /** The source it was completed in, for its mark in multi mode and to find its project among that source's. */
  source: SourceKind;
}

/**
 * What was completed on `day`, newest first, from the history. `shown` is the
 * source in use, or the shown sources; a completion names its project only
 * when its source is one of them.
 */
export function historyRows(history: DoneHistory | null, day: Day, shown: SourceKind | readonly SourceKind[] | null): HistoryRow[] {
  if (!history) return [];
  const known = (source: SourceKind) => (shown === null ? false : typeof shown === "string" ? source === shown : shown.includes(source));
  return history.entries
    .filter((entry) => dayOf(new Date(entry.completedAt)) === day)
    .sort((a, b) => b.completedAt - a.completedAt)
    .map((entry) => ({
      key: `${entry.source}|${entry.key}`,
      name: plainText(entry.content) || "A task",
      time: formatTime(entry.completedAt),
      projectId: known(entry.source) ? entry.projectId : null,
      source: entry.source,
    }));
}
