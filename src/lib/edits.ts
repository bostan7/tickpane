// Turning what the user picks in the widget into changes for Todoist: the day a
// quick button means, the due date to send, and what an edit actually changes.
// Pure functions, so the rules can be tested.

import type { TaskEdit } from "./backend";
import { addDays, parseDue, weekdayOf, type Day } from "./dates";
import { priorityLevel, storedPriority, type Due, type DueInput, type Task } from "./todoist";

const pad = (value: number) => String(value).padStart(2, "0");

export type QuickDay = "today" | "tomorrow" | "nextWeek";

/** The day a quick button means. "Next week" is the coming Monday, as in the Todoist apps. */
export function quickDay(choice: QuickDay, today: Day): Day {
  if (choice === "today") return today;
  if (choice === "tomorrow") return addDays(today, 1);
  return addDays(today, (8 - weekdayOf(today)) % 7 || 7);
}

/** A time of day on a 24-hour clock. */
export interface ClockTime {
  hour: number;
  minute: number;
}

/**
 * Reads a time the way people type one: "9", "9:30", "930", "14.30", "9am",
 * "2:30 pm". Null for an empty field; undefined for text that is not a time.
 */
export function parseTime(text: string): ClockTime | null | undefined {
  const typed = text.trim().toLowerCase();
  if (typed === "") return null;
  const match = /^(\d{1,2})(?:\s*[:.h]?\s*(\d{2}))?\s*(a|p)?\.?\s*(?:m\.?)?$/.exec(typed);
  if (!match) return undefined;

  let hour = Number(match[1]);
  const minute = Number(match[2] ?? 0);
  const half = match[3];
  if (half) {
    if (hour < 1 || hour > 12) return undefined;
    hour = (hour % 12) + (half === "p" ? 12 : 0);
  }
  return hour <= 23 && minute <= 59 ? { hour, minute } : undefined;
}

/** As the time field shows it: "09:30". */
export function clockText(time: ClockTime): string {
  return `${pad(time.hour)}:${pad(time.minute)}`;
}

/** The time of day a due date has, in the PC's time zone; null for a whole-day date. */
export function clockOf(due: Due | null | undefined): ClockTime | null {
  const moment = parseDue(due);
  if (!moment || moment.at === null) return null;
  const date = new Date(moment.at);
  return { hour: date.getHours(), minute: date.getMinutes() };
}

/**
 * The due date to send for `day`, at `time` if there is one. It keeps what the
 * task's present due date has that a new date must not lose: the repeat rule,
 * and the time zone a time is fixed to.
 */
export function dueInput(day: Day, time: ClockTime | null, current: Due | null | undefined): DueInput {
  let input: DueInput;
  if (time === null) {
    input = { date: day };
  } else if (current?.timezone) {
    // Fixed to a zone: Todoist takes the instant in UTC.
    const [year, month, date] = day.split("-").map(Number);
    const instant = new Date(year, month - 1, date, time.hour, time.minute);
    input = { date: `${instant.toISOString().slice(0, 19)}Z`, timezone: current.timezone };
  } else {
    // "Floating": the same wall-clock time wherever the user is.
    input = { date: `${day}T${clockText(time)}:00` };
  }
  if (current?.is_recurring && current.string) {
    input.string = current.string;
    input.is_recurring = true;
    if (current.lang) input.lang = current.lang;
  }
  return input;
}

/** The due date to send when only the day changes: the time of day stays. */
export function rescheduled(task: Pick<Task, "due">, day: Day): DueInput {
  return dueInput(day, clockOf(task.due), task.due);
}

/**
 * The start of every change to a task: its id, and its source when it says
 * (merged data says, so each change goes to the task's own source). A task
 * that does not say gives the change there always was.
 */
export function editOf(task: Pick<Task, "id" | "source">): TaskEdit {
  return task.source ? { id: task.id, source: task.source } : { id: task.id };
}

/**
 * The change a quick reschedule makes: a new day, or no date for null. Null
 * when the task is already due then, so nothing needs sending.
 */
export function rescheduleEdit(task: Pick<Task, "id" | "due" | "source">, day: Day | null): TaskEdit | null {
  if (day === null) return task.due === null ? null : { ...editOf(task), due: null };
  return parseDue(task.due)?.day === day ? null : { ...editOf(task), due: rescheduled(task, day) };
}

/**
 * The changes that move every one of `tasks` to `day`, each keeping its time
 * of day and its repeat rule, as a single quick reschedule does. A task that
 * is due then already needs none. Each change goes to its task's own source.
 */
export function moveAllTo(tasks: Pick<Task, "id" | "due" | "source">[], day: Day): TaskEdit[] {
  return tasks.flatMap((task) => rescheduleEdit(task, day) ?? []);
}

/** What the editor holds while the user is changing a task. */
export interface Draft {
  content: string;
  /** Null for no date. */
  day: Day | null;
  /** The time field as typed; empty for a whole-day date. */
  time: string;
  /** 1 (P1, urgent) to 4, numbered the way the Todoist apps do. */
  level: 1 | 2 | 3 | 4;
  projectId: string | null;
  /** The notes, as typed. Only used for a source whose descriptions can be edited. */
  description: string;
}

/** The longest notes Google Tasks keeps, in characters. */
export const MAX_DESCRIPTION = 8192;

/** How many characters notes hold, counted as the backend counts them: an emoji is one, not two. */
export const noteLength = (text: string): number => [...text].length;

/** Line breaks the way a text box gives them, so that a Windows-style break is not a change. */
const normalLines = (text: string) => text.replace(/\r\n?/g, "\n");

export function draftOf(task: Task): Draft {
  const clock = clockOf(task.due);
  return {
    content: task.content,
    day: parseDue(task.due)?.day ?? null,
    time: clock ? clockText(clock) : "",
    level: priorityLevel(task),
    projectId: task.project_id,
    description: normalLines(task.description ?? ""),
  };
}

/**
 * Why the draft cannot be saved as it stands, or null if it can. With
 * `editDescriptions`, notes over the limit are a problem too.
 */
export function draftProblem(draft: Draft, editDescriptions = false): string | null {
  if (draft.content.trim() === "") return "A task needs a name.";
  if (parseTime(draft.time) === undefined) return "That time is not clear. Try 14:30 or 2pm.";
  if (editDescriptions && noteLength(draft.description) > MAX_DESCRIPTION) {
    const over = noteLength(draft.description) - MAX_DESCRIPTION;
    return `The notes are ${over} ${over === 1 ? "character" : "characters"} too long. Google Tasks keeps notes up to ${MAX_DESCRIPTION} characters.`;
  }
  return null;
}

/**
 * What saving the draft has to change about the task: only the fields that
 * differ from it. Null when nothing does, or when the draft has a problem.
 * The notes are looked at only with `editDescriptions` (Google Tasks): for
 * Todoist and Notion the edit never has a `description`.
 */
export function editFor(task: Task, draft: Draft, today: Day, editDescriptions = false): TaskEdit | null {
  if (draftProblem(draft, editDescriptions) !== null) return null;

  const edit: TaskEdit = editOf(task);
  const fixed = Object.keys(edit).length;
  const content = draft.content.trim();
  if (content !== task.content) edit.content = content;
  if (editDescriptions) {
    const notes = normalLines(draft.description);
    if (notes !== normalLines(task.description ?? "")) edit.description = notes;
  }
  if (draft.level !== priorityLevel(task)) edit.priority = storedPriority(draft.level);
  if (draft.projectId !== null && draft.projectId !== task.project_id) edit.projectId = draft.projectId;

  const time = parseTime(draft.time) ?? null;
  // A time with no day means today, as it does in Todoist.
  const day = draft.day ?? (time ? today : null);
  const before = parseDue(task.due);
  const clock = clockOf(task.due);
  const sameTime = time === null ? clock === null : clock !== null && clock.hour === time.hour && clock.minute === time.minute;
  if ((before?.day ?? null) !== day || !sameTime) {
    edit.due = day === null ? null : dueInput(day, time, task.due);
  }

  // Besides the id (and the source), something has to change.
  return Object.keys(edit).length > fixed ? edit : null;
}

/** A month of a year, for the calendar. */
export interface Month {
  year: number;
  /** 1 to 12. */
  month: number;
}

export function monthOf(day: Day): Month {
  return { year: Number(day.slice(0, 4)), month: Number(day.slice(5, 7)) };
}

export function addMonths({ year, month }: Month, count: number): Month {
  const index = year * 12 + (month - 1) + count;
  return { year: Math.floor(index / 12), month: (index % 12) + 1 };
}

/**
 * The weeks of a month as a calendar shows them: seven slots each, null where
 * the slot belongs to the month before or after. `firstWeekday` is the day
 * weeks start on, 0 (Sunday) to 6.
 */
export function monthWeeks({ year, month }: Month, firstWeekday: number): (Day | null)[][] {
  const lead = (new Date(year, month - 1, 1).getDay() - firstWeekday + 7) % 7;
  const length = new Date(year, month, 0).getDate();
  const slots: (Day | null)[] = Array.from({ length: lead }, () => null);
  for (let date = 1; date <= length; date++) slots.push(`${year}-${pad(month)}-${pad(date)}`);
  while (slots.length % 7 !== 0) slots.push(null);

  const weeks: (Day | null)[][] = [];
  for (let start = 0; start < slots.length; start += 7) weeks.push(slots.slice(start, start + 7));
  return weeks;
}
