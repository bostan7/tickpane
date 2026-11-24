// What the sources of tasks can do, and what the pages therefore show.
// The rules live here so that the components stay thin: each asks one of these
// functions instead of knowing about Todoist or Notion. Pure functions, so the
// rules can be tested.
//
// Several sources can be shown at once (multi mode, `UiState.shown` holding two
// or more). Then each task goes by its own source's rules (`capabilitiesFor`,
// `sourceNameFor` with `task.source`), and what applies to the whole view
// (which views there are, what a search looks in) by the union of the shown
// sources' (`unionCapabilities`, `searchFieldsFor`). With one source shown
// every helper gives exactly what it gave before.

import type { Capabilities, SourceInfo, SourceKind, UiState } from "./backend";
import type { Day } from "./dates";
import { dueInput, parseTime } from "./edits";
import type { DueInput, Project, Task } from "./todoist";
import type { SearchFields, SourceRules, View, ViewOptions } from "./views";
import { hasDescription, projectsOfSource } from "./views";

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

/**
 * The project a new task goes to: the project being viewed, for a source that
 * does not read it from the text. With `projects` (the projects of the source
 * the task goes to, in multi mode), only when the viewed project is one of them.
 */
export function addProjectId(view: View, caps: Capabilities, projects?: Pick<Project, "id">[]): string | null {
  if (caps.naturalLanguageAdd || !caps.projects || view.kind !== "project") return null;
  return projects === undefined || projects.some((each) => each.id === view.projectId) ? view.projectId : null;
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

// Several sources at once.

/**
 * What the per-source helpers read of the UI state. `shown` is absent from an
 * older payload, and then the default source (`source`) alone is shown.
 */
export type SourcesState = Pick<UiState, "source" | "sources"> & { shown?: SourceKind[]; parseAddText?: boolean };

/** What each source is called when the backend has not said: for a source that is not in `UiState.sources`. */
export const SOURCE_NAMES: Record<SourceKind, string> = {
  todoist: "Todoist",
  notion: "Notion",
  googletasks: "Google Tasks",
  markdown: "Markdown notes",
  microsofttodo: "Microsoft To Do",
};

/** The kinds of the shown sources, in the order of `ui.sources` (Todoist first); none before the backend has said. */
export function shownKinds(ui: SourcesState | null | undefined): SourceKind[] {
  if (!ui) return [];
  const listed = ui.shown && ui.shown.length > 0 ? ui.shown : [ui.source.kind];
  const order = ui.sources.map((each) => each.kind);
  const rank = (kind: SourceKind) => (order.includes(kind) ? order.indexOf(kind) : order.length);
  return [...new Set(listed)].sort((a, b) => rank(a) - rank(b));
}

/** Two or more sources are shown: the only time the pages show source marks, labels, headings and a choice of where to add. */
export function isMulti(ui: SourcesState | null | undefined): boolean {
  return shownKinds(ui).length >= 2;
}

/** The source of `kind` as the backend describes it; the default source without a kind; null when it is not known. */
export function sourceInfoFor(ui: SourcesState | null | undefined, kind: SourceKind | null | undefined): SourceInfo | null {
  if (!ui) return null;
  if (!kind) return ui.source;
  return ui.sources.find((each) => each.kind === kind) ?? (ui.source.kind === kind ? ui.source : null);
}

/** The shown sources, in the order of `shownKinds`. */
export function shownSources(ui: SourcesState | null | undefined): SourceInfo[] {
  return shownKinds(ui).flatMap((kind) => sourceInfoFor(ui, kind) ?? []);
}

/** Where new tasks go unless the user picks another source: the default source. Todoist until the backend has said. */
export function defaultKind(ui: SourcesState | null | undefined): SourceKind {
  return ui?.sources.find((each) => each.isDefault)?.kind ?? ui?.source.kind ?? "todoist";
}

/** What a source can do: for a task, its own source (`task.source`); without a kind, the default source's. */
export function capabilitiesFor(ui: SourcesState | null | undefined, kind: SourceKind | null | undefined): Capabilities {
  return capabilitiesOf(sourceInfoFor(ui, kind));
}

/** What a source is called, for every text that names it: for a task, its own source; without a kind, the default source. */
export function sourceNameFor(ui: SourcesState | null | undefined, kind: SourceKind | null | undefined): string {
  const info = sourceInfoFor(ui, kind);
  if (info) return sourceNameOf(info);
  return kind ? SOURCE_NAMES[kind] : sourceNameOf(null);
}

/** "Todoist", "Todoist or Notion", "Todoist, Notion or Google Tasks". */
function eitherOf(names: string[]): string {
  return names.length <= 1 ? names.join("") : `${names.slice(0, -1).join(", ")} or ${names.at(-1)}`;
}

/**
 * What the views need to know about the shown sources. With one shown, that
 * source's `viewOptions`, exactly as before. With several, each source's rules
 * in `sources` (in the shown order) and `multi`; `projects` is whether any of
 * them has projects (the "All projects" view), `unfiled` the default source's
 * rule, for a task that names no source, and `sourceName` names them all
 * ("Todoist or Notion"), for a project that is in none of them any more.
 */
export function viewOptionsFor(ui: SourcesState | null | undefined): ViewOptions {
  const shown = shownSources(ui);
  if (shown.length < 2) return viewOptions(ui?.source);
  const sources: Partial<Record<SourceKind, SourceRules>> = {};
  for (const each of shown) {
    const own = viewOptions(each);
    sources[each.kind] = { projects: own.projects ?? true, unfiled: own.unfiled ?? false, name: own.sourceName ?? sourceNameOf(each) };
  }
  return {
    projects: shown.some((each) => capabilitiesOf(each).projects),
    unfiled: viewOptions(ui?.source).unfiled,
    sourceName: eitherOf(shown.map(sourceNameOf)),
    sources,
    multi: true,
  };
}

/**
 * What the shown sources can do between them, for the choices that are about
 * the whole widget, not one task: whether there is a Projects view, saved
 * filters (Todoist's only), a Done today list, what a search looks in. With
 * one source shown, its own capabilities. Never for an action on a task: that
 * goes by `capabilitiesFor(ui, task.source)`.
 */
export function unionCapabilities(ui: SourcesState | null | undefined): Capabilities {
  const shown = shownSources(ui);
  if (shown.length < 2) return capabilitiesOf(ui?.source);
  const all = shown.map((each) => capabilitiesOf(each));
  const any = (key: Exclude<keyof Capabilities, "descriptions">) => all.some((caps) => caps[key]);
  return {
    projects: any("projects"),
    labels: any("labels"),
    priorities: any("priorities"),
    timesOfDay: any("timesOfDay"),
    repeating: any("repeating"),
    subtasks: any("subtasks"),
    descriptions: all.some((caps) => caps.descriptions === "inline") ? "inline" : all.some((caps) => caps.descriptions === "onDemand") ? "onDemand" : "none",
    naturalLanguageAdd: any("naturalLanguageAdd"),
    completedToday: any("completedToday"),
    filters: any("filters"),
    editDescriptions: any("editDescriptions"),
    chooseProjectOnAdd: any("chooseProjectOnAdd"),
    moveTasks: any("moveTasks"),
  };
}

/** What a search looks in besides the names: what any shown source has (each task has only what its own source has). */
export function searchFieldsFor(ui: SourcesState | null | undefined): SearchFields {
  const caps = unionCapabilities(ui);
  return { descriptions: caps.descriptions === "inline", projects: caps.projects, labels: caps.labels };
}

/** The view switcher's heading over the saved filters: "Filters", or in multi mode whose they are ("Todoist filters"). */
export function filtersHeading(ui: SourcesState | null | undefined): string {
  if (!isMulti(ui)) return "Filters";
  const owner = shownSources(ui).find((each) => capabilitiesOf(each).filters);
  return `${owner ? sourceNameOf(owner) : "Todoist"} filters`;
}

/** Everything the add box and quick add need to add to one source. */
export interface AddTarget {
  kind: SourceKind;
  name: string;
  caps: Capabilities;
  /** The page reads the typed text itself (the quick-add parser), as `readsAddText`. */
  parses: boolean;
  /** The field's tooltip, its text while empty, and quick add's line of help. */
  title: string;
  placeholder: string;
  hint: string;
  /** This source's projects: for its list chooser, its parser's #project and `addProjectId`. */
  projects: Project[];
  /** The project being viewed when it is one of this source's, else null: where the list chooser starts. */
  viewedProject: string | null;
}

/**
 * The add box set for adding to `kind`, with `view` on screen and `projects`
 * the projects on hand (the merged ones in multi mode: only this source's are
 * taken). With one source shown and `kind` the default, every field is what
 * the add box was given before.
 */
export function addTargetFor(ui: SourcesState | null | undefined, kind: SourceKind | null | undefined, view: View, projects: Project[]): AddTarget {
  const target = kind ?? defaultKind(ui);
  const caps = capabilitiesFor(ui, target);
  const name = sourceNameFor(ui, target);
  const parses = readsAddText(caps, ui?.parseAddText ?? true);
  const own = projectsOfSource(projects, target);
  const viewed = viewedProjectId(view);
  return {
    kind: target,
    name,
    caps,
    parses,
    title: addTitle(caps, name, parses),
    placeholder: addPlaceholder(caps, parses),
    hint: quickAddHint(caps, name, parses),
    projects: own,
    viewedProject: viewed !== null && own.some((each) => each.id === viewed) ? viewed : null,
  };
}

/**
 * The sources the connect screen offers in place of the one being connected:
 * the others that are not in use. Google Tasks and Microsoft To Do are left out until they can be
 * used, as it has nothing to switch to before a sign-in and its setup is done.
 */
export function switchOptions(sources: SourceInfo[], kind: SourceInfo["kind"]): SourceInfo[] {
  return sources.filter((each) => each.kind !== kind && !each.active && ((each.kind !== "googletasks" && each.kind !== "microsofttodo") || (each.connected && !each.setup)));
}
