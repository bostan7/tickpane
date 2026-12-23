// Moving a task to another day: when a drag begins, how the list scrolls while
// one is dragged, which day a drop target means, the keyboard's one-day
// nudges, and how a move is worded and undone. Pure functions, so the rules
// can be tested.

import type { TaskEdit } from "./backend";
import { addDays, formatDay, parseDue, type Day } from "./dates";
import { clockOf, dueInput, editOf } from "./edits";
import { plainText, type Task } from "./todoist";

/** How far, in pixels, the pointer must move before a press on a row becomes a drag. */
export const DRAG_THRESHOLD = 6;
/** How long the Undo bar offers to take a move back. */
export const MOVE_UNDO_MS = 5000;

/** Whether a press that has moved by (dx, dy) pixels has become a drag. */
export function dragBegins(dx: number, dy: number): boolean {
  return Math.hypot(dx, dy) >= DRAG_THRESHOLD;
}

/** How near an edge of the list the pointer must be for the list to scroll. */
const SCROLL_BAND = 40;
/** The most pixels the list scrolls in one frame. */
const SCROLL_MAX = 14;

/**
 * Pixels to scroll per frame for a pointer at `y` in a list that runs from
 * `top` to `bottom`: negative near the top, positive near the bottom, faster
 * the nearer the edge (or beyond it), and 0 elsewhere. Bands are 40 px; the
 * most is 14.
 */
export function autoScrollStep(y: number, top: number, bottom: number): number {
  const into = (depth: number) => Math.ceil(SCROLL_MAX * Math.min(1, depth / SCROLL_BAND));
  const nearTop = top + SCROLL_BAND - y;
  const nearBottom = y - (bottom - SCROLL_BAND);
  // In a list too short to have two bands, the nearer edge wins.
  if (nearTop > 0 && nearTop >= nearBottom) return -into(nearTop);
  if (nearBottom > 0) return into(nearBottom);
  return 0;
}

const DAY_PATTERN = /^(\d{4})-(\d{2})-(\d{2})$/;

/**
 * What a drop target's attribute means: "none" is the target that removes the
 * date (null); a real calendar day as `YYYY-MM-DD` is that day; anything else,
 * including a date that does not exist, is undefined and no target.
 */
export function dropDayOf(attribute: string | null | undefined): Day | null | undefined {
  if (attribute === "none") return null;
  const match = DAY_PATTERN.exec(attribute ?? "");
  if (!match) return undefined;
  const [year, month, day] = [Number(match[1]), Number(match[2]), Number(match[3])];
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const length = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][month - 1];
  return month >= 1 && month <= 12 && day >= 1 && day <= length ? (attribute as Day) : undefined;
}

export interface StripDay {
  day: Day;
  label: string;
}

/** The targets of the strip shown while a task is dragged. */
export function stripDays(today: Day): StripDay[] {
  return [
    { day: today, label: "Today" },
    { day: addDays(today, 1), label: "Tomorrow" },
  ];
}

/**
 * A drop target under the pointer: its `data-drop-day`, and whether it is one
 * of the strip's. A day can have two, the strip's and its heading in Upcoming.
 */
export interface DropTarget {
  day: string;
  strip: boolean;
}

/** Whether the target of `day` (null: not a target), in the strip or in the list, is the one under the pointer. */
export function isDropHover(hover: DropTarget | null, day: string | null, strip: boolean): boolean {
  return hover !== null && hover.day === day && hover.strip === strip;
}

/**
 * Where Alt+Down (`by` 1) or Alt+Up (-1) moves a task. Down: a task with no
 * date or an overdue one goes to today, any other to the day after its own.
 * Up: one day earlier, but never before today, so a task due today, overdue or
 * undated does not move (null).
 */
export function nudgeDay(current: Day | null, today: Day, by: 1 | -1): Day | null {
  if (by === 1) return current === null || current < today ? today : addDays(current, 1);
  if (current === null || current <= today) return null;
  return addDays(current, -1);
}

/**
 * The edit that puts a task's date back as it was before a move: no date for
 * a task that had none, otherwise its day, time of day, fixed time zone and
 * repeat rule, sent the way the editor sends them, to the task's own source.
 */
export function undoMoveEdit(before: Pick<Task, "id" | "due" | "source">): TaskEdit {
  if (!before.due) return { ...editOf(before), due: null };
  const day = parseDue(before.due)?.day ?? before.due.date.slice(0, 10);
  return { ...editOf(before), due: dueInput(day, clockOf(before.due), before.due) };
}

/** What the Undo bar says after a move: "Moved “X” to Tomorrow", or "Removed the date of “X”". */
export function moveSummary(task: Pick<Task, "content">, day: Day | null, today: Day): string {
  const name = plainText(task.content);
  return day === null ? `Removed the date of “${name}”` : `Moved “${name}” to ${formatDay(day, today)}`;
}
