// The focus task and its timer, as the page shows them: which task is the
// focus, how much of the time is left, and how it is worded. The timer itself
// is kept by Rust; these are pure functions over the state it sends, so the
// rules can be tested.

import type { FocusState, FocusTask, FocusTimer, SourceKind } from "./backend";
import { plainText, type Task, type TaskData } from "./todoist";
import { hiddenIds } from "./views";

export interface FocusLength {
  work: number;
  break: number;
}

/** The lengths offered besides the ones last used, in minutes. */
export const FOCUS_PRESETS: FocusLength[] = [
  { work: 25, break: 5 },
  { work: 50, break: 10 },
];

/**
 * The task the focus card shows: the focus task if its source is shown
 * (`shown`: the source in use, or the shown sources) and it is in the tasks,
 * the same id in the same source, and not being completed; otherwise null.
 */
export function focusTaskOf(focus: FocusState | null, data: TaskData, shown: SourceKind | readonly SourceKind[]): Task | null {
  const pinned = focus?.task;
  if (!pinned || !(typeof shown === "string" ? pinned.source === shown : shown.includes(pinned.source))) return null;
  if (hiddenIds(data).has(pinned.id)) return null;
  return data.tasks.find((task) => task.id === pinned.id && (task.source === undefined || task.source === pinned.source)) ?? null;
}

/** Milliseconds left in the timer's phase: counting down while running, held while paused. */
export function remainingMs(timer: FocusTimer, now: number): number {
  const left = timer.endsAt !== null ? timer.endsAt - now : (timer.remaining ?? 0);
  return Math.max(0, left);
}

/** How much of the phase has gone, from 0 to 1. */
export function progress(timer: FocusTimer, now: number): number {
  if (timer.length <= 0) return 1;
  return Math.min(1, Math.max(0, 1 - remainingMs(timer, now) / timer.length));
}

const pad = (value: number) => String(value).padStart(2, "0");

/** "25:00", "4:05", "1:02:00". A started second counts as a whole one, so 0:00 only shows at the very end. */
export function clock(ms: number): string {
  const total = Math.ceil(Math.max(0, ms) / 1000);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return hours > 0 ? `${hours}:${pad(minutes)}:${pad(seconds)}` : `${minutes}:${pad(seconds)}`;
}

/** "Focus 18:42", "Break 4:12", or "Paused 18:42" while it is held. */
export function timerLabel(timer: FocusTimer, now: number): string {
  const time = clock(remainingMs(timer, now));
  if (timer.endsAt === null) return `Paused ${time}`;
  return `${timer.phase === "work" ? "Focus" : "Break"} ${time}`;
}

/** Reads a length typed in minutes: "" is null (nothing typed), "25" or "25 min" is 25, anything else undefined. */
export function parseMinutes(text: string): number | null | undefined {
  const typed = text.trim().toLowerCase();
  if (typed === "") return null;
  const match = /^(\d{1,4})\s*(?:m|min|mins|minute|minutes)?$/.exec(typed);
  return match ? Number(match[1]) : undefined;
}

/** Why these lengths cannot be started, in the words the backend uses too, or null when they can. */
export function lengthProblem(work: number, rest: number): string | null {
  const fine = Number.isInteger(work) && Number.isInteger(rest) && work >= 1 && work <= 180 && rest >= 0 && rest <= 60;
  return fine ? null : "A focus time is 1 to 180 minutes and a break 0 to 60.";
}

/** The lengths to offer: the ones last started with first, then the presets, none twice. */
export function presetsFor(state: FocusState): FocusLength[] {
  const offered: FocusLength[] = [];
  for (const each of [{ work: state.workMinutes, break: state.breakMinutes }, ...FOCUS_PRESETS]) {
    if (!offered.some((have) => have.work === each.work && have.break === each.break)) offered.push(each);
  }
  return offered;
}

/** What to send the backend to pin `task`: of its own source, else of `source` (the source in use) for a task that does not say. */
export function focusFromTask(task: Task, source?: SourceKind): FocusTask {
  return { source: task.source ?? source ?? "todoist", id: task.id, title: plainText(task.content) };
}
