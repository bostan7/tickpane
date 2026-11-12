// What the active source of tasks can do, and what the pages therefore show.
// The rules live here so that the components stay thin: each asks one of these
// functions instead of knowing about Todoist or Notion. Pure functions, so the
// rules can be tested.

import type { Capabilities, SourceInfo } from "./backend";
import type { Day } from "./dates";
import { dueInput, parseTime } from "./edits";
import type { DueInput, Task } from "./todoist";
import type { View, ViewOptions } from "./views";
import { hasDescription } from "./views";

/** Todoist can do everything; what the pages assume until the backend says otherwise. */
export const TODOIST_CAPABILITIES: Capabilities = {
  projects: true,
  labels: true,
  priorities: true,
  timesOfDay: true,
  repeating: true,
  subtasks: true,
  descriptions: "inline",
  naturalLanguageAdd: true,
  completedToday: true,
  filters: true,
};

export function capabilitiesOf(source: Pick<SourceInfo, "capabilities"> | null | undefined): Capabilities {
  return source?.capabilities ?? TODOIST_CAPABILITIES;
}

/** What the service is called, for every text that names it. Todoist until the backend says otherwise. */
export function sourceNameOf(source: Pick<SourceInfo, "name"> | null | undefined): string {
  return source?.name ?? "Todoist";
}

/**
 * What the views need to know about the source. A source other than Todoist
 * may have tasks that are in no project, which stay in the lists.
 */
export function viewOptions(source: Pick<SourceInfo, "kind" | "name" | "capabilities"> | null | undefined): ViewOptions {
  const caps = capabilitiesOf(source);
  return { projects: caps.projects, unfiled: (source?.kind ?? "todoist") !== "todoist", sourceName: sourceNameOf(source) };
}

/**
 * The view to show: the one asked for, unless the source cannot do it. A saved
 * filter shows Today without filters; a project, or the list of projects,
 * shows every task ("All tasks") without projects.
 */
export function effectiveView(view: View, caps: Capabilities): View {
  if (view.kind === "filter" && !caps.filters) return { kind: "today" };
  if (view.kind === "project" && !caps.projects) return { kind: "projects" };
  return view;
}

/** Whether a task shows that it has a description: only when the description comes with the task. */
export function showsDescription(task: Pick<Task, "description">, caps: Capabilities): boolean {
  return caps.descriptions === "inline" && hasDescription(task);
}

/** The text of a repeating task's rule, which the opened task shows; null when the source has none or the task does not repeat. */
export function repeatRule(task: Pick<Task, "due">, caps: Capabilities): string | null {
  if (!caps.repeating) return null;
  const due = task.due;
  return due?.is_recurring && due.string.trim() !== "" ? due.string.trim() : null;
}

/** The priority a row, a tick or the editor shows: 4 (normal) for a source without priorities. */
export function shownLevel(level: 1 | 2 | 3 | 4, caps: Capabilities): 1 | 2 | 3 | 4 {
  return caps.priorities ? level : 4;
}

/** The project a new task goes to: the project being viewed, for a source that does not read it from the text. */
export function addProjectId(view: View, caps: Capabilities): string | null {
  return !caps.naturalLanguageAdd && caps.projects && view.kind === "project" ? view.projectId : null;
}

/** The tooltip on the add field. */
export function addTitle(caps: Capabilities, name: string): string {
  return caps.naturalLanguageAdd
    ? `${name} reads dates, #project, @label and p1 to p4 from the text.`
    : caps.timesOfDay
      ? "Choose a day, and a time if you like, under the text."
      : "Choose a day under the text.";
}

/** The one line of help in the quick-add popup. */
export function quickAddHint(caps: Capabilities, name: string): string {
  return caps.naturalLanguageAdd ? `Enter adds it · Esc closes · ${name} reads dates, #project, @label and p1 to p4` : "Enter adds it · Esc closes";
}

/** The text of the add field before anything is typed. */
export function addPlaceholder(caps: Capabilities): string {
  return caps.naturalLanguageAdd ? "Add a task, e.g. Dentist tomorrow 9am p1" : "Add a task";
}

/**
 * The due date for a task added from the plain date field of a source that
 * does not read the text: whole day for a day, floating wall time for a day
 * and a time, as the editor sends them. A time with no day means today. A
 * time is ignored where the source has no times of day. `problem` says why the
 * time cannot be read, and then there is no due date.
 */
export function addBoxDue(day: Day | null, timeText: string, today: Day, timesOfDay: boolean): { due: DueInput | null; problem: string | null } {
  const time = timesOfDay ? parseTime(timeText) : null;
  if (time === undefined) return { due: null, problem: "That time is not clear. Try 14:30 or 2pm." };
  const when = day ?? (time ? today : null);
  return { due: when === null ? null : dueInput(when, time, null), problem: null };
}
