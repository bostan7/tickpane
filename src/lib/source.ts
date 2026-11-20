// What the active source of tasks can do, and what the pages therefore show.
// The rules live here so that the components stay thin: each asks one of these
// functions instead of knowing about Todoist or Notion. Pure functions, so the
// rules can be tested.

import type { Capabilities, SourceInfo } from "./backend";
import type { Day } from "./dates";
import { dueInput, parseTime } from "./edits";
import type { DueInput, Project, Task } from "./todoist";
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
  editDescriptions: false,
  chooseProjectOnAdd: false,
  moveTasks: true,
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

/**
 * The page reads the typed text itself (the quick-add parser): for a source
 * that does not, when the user has not turned it off.
 */
export function readsAddText(caps: Pick<Capabilities, "naturalLanguageAdd">, parseAddText: boolean): boolean {
  return !caps.naturalLanguageAdd && parseAddText;
}

/** The tooltip on the add field. */
export function addTitle(caps: Capabilities, name: string, parses = false): string {
  if (parses) {
    return caps.timesOfDay
      ? "Tickpane reads a day, a time, p1 to p4, #project and @label from the text. Put words in \"quotes\" to keep them as typed."
      : "Tickpane reads a day, p1 to p4, #project and @label from the text. Put words in \"quotes\" to keep them as typed.";
  }
  return caps.naturalLanguageAdd
    ? `${name} reads dates, #project, @label and p1 to p4 from the text.`
    : caps.timesOfDay
      ? "Choose a day, and a time if you like, under the text."
      : "Choose a day under the text.";
}

/** The one line of help in the quick-add popup. */
export function quickAddHint(caps: Capabilities, name: string, parses = false): string {
  if (parses) return "Enter adds it · Esc closes";
  return caps.naturalLanguageAdd ? `Enter adds it · Esc closes · ${name} reads dates, #project, @label and p1 to p4` : "Enter adds it · Esc closes";
}

/** The text of the add field before anything is typed. */
export function addPlaceholder(caps: Capabilities, parses = false): string {
  if (parses) return caps.timesOfDay ? "Add a task, e.g. Dentist tomorrow 9am p1" : "Add a task, e.g. Dentist tomorrow p1";
  return caps.naturalLanguageAdd ? "Add a task, e.g. Dentist tomorrow 9am p1" : "Add a task";
}

/** What the "Open in …" button names: the app that opens the task, which for Markdown notes is Obsidian. */
export function openTargetName(sourceName: string): string {
  return sourceName === "Markdown notes" ? "Obsidian" : sourceName;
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

/**
 * The project the add box starts on, for a source where every task must be in
 * one (Google Tasks): the one being viewed, else the default one (what the
 * source marks as `inbox_project`), else the first. Null when there are none.
 */
export function startProjectId(projects: Pick<Project, "id" | "inbox_project">[], viewed: string | null): string | null {
  if (viewed !== null && projects.some((each) => each.id === viewed)) return viewed;
  return (projects.find((each) => each.inbox_project) ?? projects[0])?.id ?? null;
}

/** The project being viewed, or null when the view is not a project. */
export function viewedProjectId(view: View): string | null {
  return view.kind === "project" ? view.projectId : null;
}

/**
 * The project a task goes to from the add box: what was chosen if that
 * project is still there, else where the box starts. Null for a source with
 * no chooser, which keeps its requests as they were.
 */
export function chosenAddProject(caps: Pick<Capabilities, "chooseProjectOnAdd">, projects: Pick<Project, "id" | "inbox_project">[], chosen: string | null, viewed: string | null): string | null {
  if (!caps.chooseProjectOnAdd) return null;
  return chosen !== null && projects.some((each) => each.id === chosen) ? chosen : startProjectId(projects, viewed);
}

/**
 * The sources the connect screen offers in place of the one being connected:
 * the others that are not in use. Google Tasks and Microsoft To Do are left out until they can be
 * used, as it has nothing to switch to before a sign-in and its setup is done.
 */
export function switchOptions(sources: SourceInfo[], kind: SourceInfo["kind"]): SourceInfo[] {
  return sources.filter((each) => each.kind !== kind && !each.active && ((each.kind !== "googletasks" && each.kind !== "microsofttodo") || (each.connected && !each.setup)));
}
