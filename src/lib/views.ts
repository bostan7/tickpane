// Turns the synced tasks into what a view shows: groups of rows, already
// filtered, ordered and worded, and the subtasks an opened task shows. Pure
// functions, so the rules can be tested.

import { addDays, dayOf, formatDay, formatDayHeading, formatTime, parseDue, type Day, type DueMoment } from "./dates";
import type { CalendarEvent, SourceKind } from "./backend";
import { descriptionText } from "./description";
import { eventsOnDay, type EventRow } from "./events";
import { matchTask, snippet, terms, type Match, type Snippet } from "./search";
import { colorOf, isCompletable, plainText, priorityLevel, type Project, type Task, type TaskData } from "./todoist";

/**
 * What the widget lists. "day" is the Timeline: today's tasks and events laid
 * out by time. It shows exactly what Today shows, in another arrangement.
 */
export type View =
  | { kind: "today" }
  | { kind: "day" }
  | { kind: "upcoming" }
  | { kind: "projects" }
  | { kind: "project"; projectId: string }
  | { kind: "filter"; query: string; name?: string | null };

export interface DueChip {
  text: string;
  overdue: boolean;
  recurring: boolean;
}

export interface Row {
  task: Task;
  due: DueChip | null;
  /** Set when the surrounding group does not already say which project this is. */
  project: Project | null;
  /** Open subtasks directly under this task. */
  subtasks: number;
  /**
   * Multi mode only (absent with one source shown): the source the task
   * belongs to, for the row's source mark and every action on it.
   */
  source?: SourceKind;
  /**
   * Multi mode only: where the task is, shown in place of the project's name
   * when the group does not already say it: "Todoist · Work", or the source's
   * name alone ("Notion") for a task in no project. Null under a project heading.
   */
  label?: string | null;
}

/**
 * A group of rows under a heading. In multi mode "All projects" also has
 * source headings: a group with `heading` set (the source's kind), the
 * source's name as `title`, id `source:<kind>`, no rows and no events, never
 * collapsible and counted as 0, followed by that source's groups. A component
 * draws it as a heading with the source's mark (`var(--source-<kind>)`).
 */
export interface Group {
  /** Stable key; also what "collapsed" is remembered under. */
  id: string;
  /** `null` for a list that needs no heading. */
  title: string | null;
  tone: "normal" | "overdue" | "muted";
  /** Project colour, for project headings. */
  color: string | null;
  /** Nesting level of a sub-project heading. */
  depth: number;
  collapsible: boolean;
  collapsed: boolean;
  /** Tasks in the group; calendar events are not tasks and are never counted. */
  count: number;
  rows: Row[];
  /** Calendar events of the day, listed above the rows; empty except in the Today and Upcoming day groups. */
  events: EventRow[];
  /** Where a task dropped on this heading goes; "none" removes the date; null takes no drop. */
  dropDay: Day | "none" | null;
  /** Set on a source heading only (multi mode's "All projects"): whose groups follow. */
  heading?: SourceKind;
}

export interface ViewModel {
  groups: Group[];
  total: number;
  /** What to say when `total` is zero. */
  emptyMessage: string;
}

/** What a view needs to know about one source, when several are shown. */
export interface SourceRules {
  /** As `ViewOptions.projects`, for this source's tasks. */
  projects: boolean;
  /** As `ViewOptions.unfiled`, for this source's tasks. */
  unfiled: boolean;
  /** What the service is called, for its heading and its tasks' labels. */
  name: string;
}

/**
 * What a view needs to know about the source of the tasks. The defaults are
 * Todoist's: every task is in a project that is listed. With `sources` set
 * (several sources shown), each task follows its own source's rules, and
 * `projects`, `unfiled` and `sourceName` speak only for the list as a whole.
 */
export interface ViewOptions {
  /** False when the source has no projects: no project on rows, and the "projects" view lists every open task in one group. */
  projects?: boolean;
  /** Tasks that are in no listed project stay in the lists, and have a group of their own in the "projects" view. */
  unfiled?: boolean;
  /** What the service is called, for the messages that name it. */
  sourceName?: string;
  /** Upcoming lists all seven days, even empty ones, and its "No date" group even when empty (while a task is dragged, so each can take a drop). */
  allDays?: boolean;
  /**
   * The rules of each shown source, in the shown order, which is the order
   * the sources' groups come in. With it, the "task of an unlisted project"
   * rule and the project a row names follow each task's own `source`.
   */
  sources?: Partial<Record<SourceKind, SourceRules>>;
  /** Several sources are shown: rows carry their source and a label, "All projects" has source headings, a project's title names its source. */
  multi?: boolean;
}

/** Whether a view shows the Today model: Today itself, and the Timeline, which lays the same tasks out by time. */
export function showsToday(view: View): boolean {
  return view.kind === "today" || view.kind === "day";
}

/** Today plus the six days after it. */
export const UPCOMING_DAYS = 7;
/** The id of the group that lists overdue tasks, in the views that have one. */
export const OVERDUE_GROUP = "overdue";

interface Context {
  /** Rows say which project a task is in, where the group does not. */
  showProjects: boolean;
  unfiled: boolean;
  sourceName: string;
  /** Each source's rules when several are shown; null with one, when the fields above apply to every task. */
  rules: Partial<Record<SourceKind, SourceRules>> | null;
  multi: boolean;
  today: Day;
  now: number;
  /** By `projectKey`: the id alone with one source; with several, the source and the id. */
  projects: Map<string, Project>;
  /** By id alone, the first of each, for a view that names its project by the id only. */
  projectsById: Map<string, Project>;
  /** How many projects each source has, with several shown. */
  projectCounts: Map<SourceKind | "", number>;
  /** Every task in the snapshot, shown or not. */
  byId: Map<string, Task>;
  /** Tasks being completed, which no list shows. */
  hidden: Set<string>;
  /**
   * Tasks in a project we know about that are not being completed; tasks of
   * archived projects are left out.
   */
  visible: Task[];
  visibleIds: Set<string>;
  subtasks: Map<string, number>;
  due: Map<string, DueMoment | null>;
}

/**
 * The tasks no list shows because they are being completed: the ticked tasks
 * themselves and, under a one-off task, its subtasks, which Todoist completes
 * along with it. A repeating task only moves to its next date, so its subtasks stay.
 */
export function hiddenIds(data: TaskData): Set<string> {
  const hidden = new Set(data.closing.map((each) => each.id));
  if (hidden.size === 0) return hidden;

  const byId = new Map(data.tasks.map((task) => [task.id, task]));
  const takesSubtasks = new Set([...hidden].filter((id) => !(byId.get(id)?.due?.is_recurring ?? false)));
  for (const task of data.tasks) {
    // Walk up; the depth limit only guards against a loop in bad data.
    let parent = task.parent_id;
    for (let depth = 0; parent && depth < 20; depth++) {
      if (takesSubtasks.has(parent)) {
        hidden.add(task.id);
        break;
      }
      parent = byId.get(parent)?.parent_id ?? null;
    }
  }
  return hidden;
}

/** Where `projects` keeps a project: by its id with one source; with several, by its source and its id, so that two services' ids never meet. */
function projectKey(rules: Context["rules"], source: SourceKind | undefined, id: string): string {
  return rules ? `${source ?? ""}|${id}` : id;
}

/** The rules a task follows: its source's, else those of the whole list. */
function rulesOf(context: Pick<Context, "rules" | "showProjects" | "unfiled" | "sourceName">, source: SourceKind | undefined): SourceRules {
  const own = context.rules && source ? context.rules[source] : undefined;
  return own ?? { projects: context.showProjects, unfiled: context.unfiled, name: context.sourceName };
}

/** Two objects of the same source; one without a source matches any. */
function sameSource(a: { source?: SourceKind }, b: { source?: SourceKind }): boolean {
  return a.source === undefined || b.source === undefined || a.source === b.source;
}

function createContext(data: TaskData, now: Date, options: ViewOptions = {}): Context {
  const showProjects = options.projects ?? true;
  const unfiled = options.unfiled ?? false;
  const sourceName = options.sourceName ?? "Todoist";
  const rules = options.sources ?? null;
  const projects = new Map(data.projects.map((project) => [projectKey(rules, project.source, project.id), project]));
  const projectsById = new Map<string, Project>();
  const projectCounts = new Map<SourceKind | "", number>();
  for (const project of data.projects) {
    if (!projectsById.has(project.id)) projectsById.set(project.id, project);
    if (rules) projectCounts.set(project.source ?? "", (projectCounts.get(project.source ?? "") ?? 0) + 1);
  }
  const hidden = hiddenIds(data);
  // With no project list at all, hiding by project would hide everything; nor does a source without projects hide any.
  // With several sources, each task goes by its own source's rules and project list.
  const base = { rules, showProjects, unfiled, sourceName };
  const visible = data.tasks.filter((task) => {
    if (hidden.has(task.id)) return false;
    if (!rules) return projects.size === 0 || !showProjects || unfiled || (task.project_id !== null && projects.has(task.project_id));
    const own = rulesOf(base, task.source);
    return (
      (projectCounts.get(task.source ?? "") ?? 0) === 0 ||
      !own.projects ||
      own.unfiled ||
      (task.project_id !== null && projects.has(projectKey(rules, task.source, task.project_id)))
    );
  });

  const subtasks = new Map<string, number>();
  for (const task of visible) {
    if (task.parent_id) subtasks.set(task.parent_id, (subtasks.get(task.parent_id) ?? 0) + 1);
  }
  return {
    showProjects,
    unfiled,
    sourceName,
    rules,
    multi: options.multi ?? false,
    today: dayOf(now),
    now: now.getTime(),
    projects,
    projectsById,
    projectCounts,
    byId: new Map(data.tasks.map((task) => [task.id, task])),
    hidden,
    visible,
    visibleIds: new Set(visible.map((task) => task.id)),
    subtasks,
    due: new Map(visible.map((task) => [task.id, parseDue(task.due)])),
  };
}

function dueOf(context: Context, task: Task): DueMoment | null {
  const known = context.due.get(task.id);
  return known !== undefined ? known : parseDue(task.due);
}

/** `full` says the day ("Tomorrow 9:00"); `time` only the time, for lists already under a day heading. */
function dueChip(context: Context, task: Task, style: "full" | "time"): DueChip | null {
  const due = dueOf(context, task);
  if (!due) return null;
  const overdue = due.day < context.today || (due.at !== null && due.at < context.now);
  const recurring = task.due?.is_recurring ?? false;
  const time = due.at !== null ? formatTime(due.at) : null;
  if (style === "time") {
    return time || recurring ? { text: time ?? "", overdue, recurring } : null;
  }
  const day = formatDay(due.day, context.today);
  return { text: time ? `${day} ${time}` : day, overdue, recurring };
}

/** The listed project a task is in, of its own source; null when it is in none, or in one that is not listed. */
function projectOf(context: Context, task: Task): Project | null {
  return task.project_id ? (context.projects.get(projectKey(context.rules, task.source, task.project_id)) ?? null) : null;
}

/** "Todoist · Work" for a task in a project, the source's name alone for one in none. */
function placeLabel(project: Pick<Project, "name"> | null, sourceName: string): string {
  return project ? `${sourceName} · ${project.name}` : sourceName;
}

/**
 * The row for a task. `showProject`: the group does not say which project the
 * task is in, so the row does (and, in multi mode, which source).
 */
function row(context: Context, task: Task, style: "full" | "time" | "none", showProject: boolean): Row {
  const own = rulesOf(context, task.source);
  const project = showProject && own.projects ? projectOf(context, task) : null;
  const built: Row = {
    task,
    due: style === "none" ? null : dueChip(context, task, style),
    project,
    subtasks: context.subtasks.get(task.id) ?? 0,
  };
  if (context.multi) {
    if (task.source) built.source = task.source;
    built.label = showProject ? placeLabel(project, own.name) : null;
  }
  return built;
}

/** A subtask as an opened task lists it. */
export interface SubtaskRow {
  task: Task;
  /** 0 directly under the opened task, 1 under one of those, and so on. */
  depth: number;
  due: DueChip | null;
}

/**
 * The open subtasks under a task, at any depth, each right after its parent
 * and in Todoist's order. Those being completed are left out, and, under a
 * one-off one, the subtasks Todoist completes along with it.
 */
export function subtaskRows(data: TaskData, parentId: string, now: Date, options: ViewOptions = {}): SubtaskRow[] {
  const context = createContext(data, now, options);
  const children = new Map<string, Task[]>();
  for (const task of context.visible) {
    if (task.parent_id) children.set(task.parent_id, [...(children.get(task.parent_id) ?? []), task]);
  }
  const rows: SubtaskRow[] = [];
  // The depth limit and the record of what was listed only guard against a loop in bad data.
  const listed = new Set<string>([parentId]);
  const walk = (id: string, depth: number) => {
    if (depth > 20) return;
    const under = [...(children.get(id) ?? [])].sort((a, b) => a.child_order - b.child_order || (a.id < b.id ? -1 : 1));
    for (const task of under) {
      if (listed.has(task.id)) continue;
      listed.add(task.id);
      rows.push({ task, depth, due: dueChip(context, task, "full") });
      walk(task.id, depth + 1);
    }
  };
  walk(parentId, 0);
  return rows;
}

/** Whether a task has a description worth opening it for. */
export function hasDescription(task: Pick<Task, "description">): boolean {
  return (task.description ?? "").trim() !== "";
}

function group(
  id: string,
  title: string | null,
  rows: Row[],
  collapsed: ReadonlySet<string>,
  options: Partial<Pick<Group, "tone" | "color" | "depth" | "collapsible" | "dropDay">> = {},
  events: EventRow[] = [],
): Group {
  const collapsible = options.collapsible ?? false;
  return {
    id,
    title,
    tone: options.tone ?? "normal",
    color: options.color ?? null,
    depth: options.depth ?? 0,
    collapsible,
    collapsed: collapsible && collapsed.has(id),
    count: rows.length,
    rows,
    events,
    dropDay: options.dropDay ?? null,
  };
}

function model(groups: Group[], emptyMessage: string): ViewModel {
  return { groups, total: groups.reduce((sum, each) => sum + each.count, 0), emptyMessage };
}

/** Earlier day first; within a day timed tasks by time, then untimed; then by priority. */
function byDue(context: Context) {
  return (a: Task, b: Task) => {
    const dueA = dueOf(context, a);
    const dueB = dueOf(context, b);
    const dayA = dueA?.day ?? "9999";
    const dayB = dueB?.day ?? "9999";
    if (dayA !== dayB) return dayA < dayB ? -1 : 1;
    const timeA = dueA?.at ?? Number.POSITIVE_INFINITY;
    const timeB = dueB?.at ?? Number.POSITIVE_INFINITY;
    if (timeA !== timeB) return timeA < timeB ? -1 : 1;
    if (a.priority !== b.priority) return b.priority - a.priority;
    if (a.day_order !== b.day_order) return a.day_order - b.day_order;
    return a.child_order - b.child_order;
  };
}

/** Projects in the order Todoist lists them: Inbox first, children under their parent. */
export function projectTree(projects: Project[]): { project: Project; depth: number }[] {
  const ids = new Set(projects.map((project) => project.id));
  const children = new Map<string | null, Project[]>();
  for (const project of projects) {
    const parent = project.parent_id && ids.has(project.parent_id) ? project.parent_id : null;
    children.set(parent, [...(children.get(parent) ?? []), project]);
  }
  const ordered: { project: Project; depth: number }[] = [];
  const seen = new Set<string>();
  const walk = (parent: string | null, depth: number) => {
    const list = [...(children.get(parent) ?? [])].sort(
      (a, b) => Number(b.inbox_project) - Number(a.inbox_project) || a.child_order - b.child_order,
    );
    for (const project of list) {
      if (seen.has(project.id)) continue;
      seen.add(project.id);
      ordered.push({ project, depth });
      walk(project.id, depth + 1);
    }
  };
  walk(null, 0);
  return ordered;
}

/** Tasks that are not a subtask of another visible task. */
function topLevel(context: Context): Task[] {
  return context.visible.filter((task) => !task.parent_id || !context.visibleIds.has(task.parent_id));
}

/** The tasks that are overdue and the ones due today, each in the order they are listed. */
function dueNow(context: Context): { overdue: Task[]; dueToday: Task[] } {
  const dated = context.visible.filter((task) => dueOf(context, task) !== null).sort(byDue(context));
  return {
    overdue: dated.filter((task) => dueOf(context, task)!.day < context.today),
    dueToday: dated.filter((task) => dueOf(context, task)!.day === context.today),
  };
}

/**
 * How many tasks are due today and how many are overdue: the two lists of the
 * Today view, counted the same way, for the tray icon's tooltip.
 */
export function dueCounts(data: TaskData, now: Date, options: ViewOptions = {}): { today: number; overdue: number } {
  const { overdue, dueToday } = dueNow(createContext(data, now, options));
  return { today: dueToday.length, overdue: overdue.length };
}

/** A task the lists show that has a time of day: when that is, and its project. */
export interface TimedTask {
  task: Task;
  /** Milliseconds since the epoch, as the lists read the due date. */
  at: number;
  project: Project | null;
}

/**
 * The tasks with a time of day, earliest first, with when that time is: what
 * reminders are about. They are read exactly as the lists read them (a time
 * fixed to a zone, a floating one, daylight saving), and the same tasks are
 * left out: those being completed, those of archived projects, and headings,
 * which cannot be completed.
 */
export function timedTasks(data: TaskData, now: Date, options: ViewOptions = {}): TimedTask[] {
  const context = createContext(data, now, options);
  const timed: TimedTask[] = [];
  for (const task of context.visible) {
    const due = dueOf(context, task);
    if (due?.at == null || !isCompletable(task)) continue;
    timed.push({ task, at: due.at, project: projectOf(context, task) });
  }
  return timed.sort((a, b) => a.at - b.at || (a.task.id < b.task.id ? -1 : 1));
}

function todayView(context: Context, collapsed: ReadonlySet<string>, events: readonly CalendarEvent[], now: Date): ViewModel {
  const { overdue, dueToday } = dueNow(context);
  const todaysEvents = eventsOnDay(events, context.today, now);

  const groups: Group[] = [];
  if (overdue.length > 0) {
    groups.push(group(OVERDUE_GROUP, "Overdue", overdue.map((task) => row(context, task, "full", true)), collapsed, { tone: "overdue" }));
  }
  if (dueToday.length > 0 || todaysEvents.length > 0) {
    // "Today" only needs saying when there is an Overdue list above it.
    groups.push(group("today", overdue.length > 0 ? "Today" : null, dueToday.map((task) => row(context, task, "time", true)), collapsed, { dropDay: context.today }, todaysEvents));
  }
  return model(groups, "Nothing due today");
}

function upcomingView(
  context: Context,
  data: TaskData,
  collapsed: ReadonlySet<string>,
  events: readonly CalendarEvent[],
  now: Date,
  allDays: boolean,
): ViewModel {
  const dated = context.visible.filter((task) => dueOf(context, task) !== null).sort(byDue(context));
  const groups: Group[] = [];

  const overdue = dated.filter((task) => dueOf(context, task)!.day < context.today);
  if (overdue.length > 0) {
    groups.push(group(OVERDUE_GROUP, "Overdue", overdue.map((task) => row(context, task, "full", true)), collapsed, { tone: "overdue" }));
  }
  for (let offset = 0; offset < UPCOMING_DAYS; offset++) {
    const day = addDays(context.today, offset);
    const tasks = dated.filter((task) => dueOf(context, task)!.day === day);
    const onDay = eventsOnDay(events, day, now);
    if (tasks.length === 0 && onDay.length === 0 && !allDays) continue;
    groups.push(group(`day:${day}`, formatDayHeading(day, context.today), tasks.map((task) => row(context, task, "time", true)), collapsed, { dropDay: day }, onDay));
  }

  const position = projectPositions(context, data);
  const undated = context.visible
    .filter((task) => dueOf(context, task) === null)
    .sort((a, b) => position(a) - position(b) || a.child_order - b.child_order);
  if (undated.length > 0 || allDays) {
    groups.push(group("undated", "No date", undated.map((task) => row(context, task, "none", true)), collapsed, { tone: "muted", collapsible: true, dropDay: "none" }));
  }
  return model(groups, "Nothing scheduled, and no undated tasks");
}

/**
 * Where a task comes in the order of the projects, for Upcoming's "No date":
 * with one source, by the project tree, tasks of an unknown project last; with
 * several, each source's tasks together in the shown order, each by its own tree.
 */
function projectPositions(context: Context, data: TaskData): (task: Task) => number {
  const rules = context.rules;
  if (!rules) {
    const projectOrder = new Map(projectTree(data.projects).map(({ project }, index) => [project.id, index]));
    return (task) => projectOrder.get(task.project_id ?? "") ?? Number.MAX_SAFE_INTEGER;
  }
  const kinds = Object.keys(rules) as SourceKind[];
  const span = data.projects.length + 1;
  const order = new Map<string, number>();
  kinds.forEach((kind, at) => {
    projectTree(projectsOfSource(data.projects, kind, true)).forEach(({ project }, index) => order.set(projectKey(rules, kind, project.id), at * span + index));
  });
  return (task) => {
    const known = task.project_id ? order.get(projectKey(rules, task.source, task.project_id)) : undefined;
    if (known !== undefined) return known;
    const at = task.source ? kinds.indexOf(task.source) : -1;
    return at < 0 ? Number.MAX_SAFE_INTEGER : at * span + span - 1;
  };
}

function bySectionThenOrder(data: TaskData) {
  const sectionOrder = new Map(data.sections.map((section) => [section.id, section.section_order]));
  // Tasks outside any section come first, as in Todoist.
  const position = (task: Task) => (task.section_id ? (sectionOrder.get(task.section_id) ?? 0) + 1 : 0);
  return (a: Task, b: Task) => position(a) - position(b) || a.child_order - b.child_order;
}

/**
 * Every open task in one group, sorted as the other views sort: for a source
 * with no projects. In multi mode (no shown source has projects) each row
 * names its source.
 */
function allTasksView(context: Context, collapsed: ReadonlySet<string>): ViewModel {
  const tasks = topLevel(context).sort(byDue(context));
  return model(tasks.length > 0 ? [group("all", null, tasks.map((task) => row(context, task, "full", context.multi)), collapsed)] : [], "No open tasks");
}

/** The id of the group of tasks in no listed project: `project:none` with one source, `project:none:<kind>` for each of several. */
export function noProjectGroupId(source?: SourceKind | null): string {
  return source ? `project:none:${source}` : "project:none";
}

/** The id of a source heading in multi mode's "All projects". */
export function sourceHeadingId(source: SourceKind): string {
  return `source:${source}`;
}

/** One source's project groups, in its tree's order, then its "No project" group (`noGroup` is that group's id). */
function projectGroups(context: Context, tasks: Task[], projects: Project[], unfiled: boolean, noGroup: string, collapsed: ReadonlySet<string>): Group[] {
  const groups: Group[] = [];
  for (const { project, depth } of projectTree(projects)) {
    const own = tasks.filter((task) => task.project_id === project.id && sameSource(task, project));
    if (own.length === 0) continue;
    groups.push(
      group(`project:${project.id}`, project.name, own.map((task) => row(context, task, "full", false)), collapsed, {
        color: colorOf(project.color),
        depth,
        collapsible: true,
      }),
    );
  }
  if (unfiled) {
    const loose = tasks.filter((task) => projectOf(context, task) === null);
    if (loose.length > 0) {
      groups.push(group(noGroup, "No project", loose.map((task) => row(context, task, "full", false)), collapsed, { tone: "muted", collapsible: true }));
    }
  }
  return groups;
}

function allProjectsView(context: Context, data: TaskData, collapsed: ReadonlySet<string>): ViewModel {
  const tasks = topLevel(context).sort(bySectionThenOrder(data));
  const rules = context.rules;
  if (!rules || !context.multi) {
    return model(projectGroups(context, tasks, data.projects, context.unfiled, noProjectGroupId(), collapsed), "No open tasks");
  }
  // Each shown source in turn, under a heading naming it. A source without
  // projects lists its tasks in one group without a title, as "All tasks" does.
  // A source with no open tasks has no heading either.
  const groups: Group[] = [];
  for (const kind of Object.keys(rules) as SourceKind[]) {
    const own = tasks.filter((task) => task.source === kind);
    const { projects, unfiled, name } = rules[kind]!;
    let under: Group[];
    if (projects && (context.projectCounts.get(kind) ?? 0) > 0) {
      under = projectGroups(context, own, projectsOfSource(data.projects, kind, true), unfiled, noProjectGroupId(kind), collapsed);
    } else {
      const sorted = [...own].sort(byDue(context));
      under = sorted.length > 0 ? [group(noProjectGroupId(kind), null, sorted.map((task) => row(context, task, "full", false)), collapsed)] : [];
    }
    if (under.length === 0) continue;
    groups.push({ ...group(sourceHeadingId(kind), name, [], collapsed), heading: kind }, ...under);
  }
  return model(groups, "No open tasks");
}

function oneProjectView(context: Context, data: TaskData, projectId: string, collapsed: ReadonlySet<string>): ViewModel {
  // A view names its project by the id alone; with several sources, the first source that has it.
  const project = context.rules ? context.projectsById.get(projectId) : context.projects.get(projectId);
  if (!project) return model([], `This project is no longer in ${context.sourceName}`);

  const tasks = topLevel(context)
    .filter((task) => task.project_id === projectId && sameSource(task, project))
    .sort((a, b) => a.child_order - b.child_order);
  const sections = data.sections
    .filter((section) => section.project_id === projectId && sameSource(section, project))
    .sort((a, b) => a.section_order - b.section_order);
  const sectionIds = new Set(sections.map((section) => section.id));

  const groups: Group[] = [];
  const loose = tasks.filter((task) => !task.section_id || !sectionIds.has(task.section_id));
  if (loose.length > 0) {
    groups.push(group("loose", null, loose.map((task) => row(context, task, "full", false)), collapsed));
  }
  for (const section of sections) {
    const own = tasks.filter((task) => task.section_id === section.id);
    if (own.length === 0) continue;
    groups.push(group(`section:${section.id}`, section.name, own.map((task) => row(context, task, "full", false)), collapsed, { collapsible: true }));
  }
  return model(groups, "No open tasks in this project");
}

function filterView(context: Context, tasks: Task[], collapsed: ReadonlySet<string>): ViewModel {
  // Todoist says which tasks match and in what order. Each is shown as the
  // snapshot has it, because that is where a change made here shows first.
  const shown = tasks.filter((task) => !context.hidden.has(task.id)).map((task) => context.byId.get(task.id) ?? task);
  return model(shown.length > 0 ? [group("results", null, shown.map((task) => row(context, task, "full", true)), collapsed)] : [], "No tasks match this filter");
}

/**
 * Builds what `view` shows. `filterTasks` is the filter endpoint's answer and is
 * only used by the filter view; `collapsed` holds the ids of folded groups.
 * `events` are calendar events: they are listed in the Today view and on the
 * days of the Upcoming view, and nowhere else. They are not tasks, so no total
 * or count includes them. The Timeline ("day") gets Today's model, which
 * src/lib/timeline.ts then lays out by time.
 */
export function buildView(
  view: View,
  data: TaskData,
  filterTasks: Task[] | null,
  collapsed: ReadonlySet<string>,
  now: Date,
  options: ViewOptions = {},
  events: readonly CalendarEvent[] = [],
): ViewModel {
  const context = createContext(data, now, options);
  switch (view.kind) {
    case "today":
    case "day":
      return todayView(context, collapsed, events, now);
    case "upcoming":
      return upcomingView(context, data, collapsed, events, now, options.allDays ?? false);
    case "projects":
      return context.showProjects ? allProjectsView(context, data, collapsed) : allTasksView(context, collapsed);
    case "project":
      return !context.showProjects ? allTasksView(context, collapsed) : oneProjectView(context, data, view.projectId, collapsed);
    case "filter":
      return filterView(context, filterTasks ?? [], collapsed);
  }
}

/** What the Undo bar says, or null when no ticked task can still be brought back. */
export function undoSummary(data: TaskData): string | null {
  const waiting = data.closing.filter((each) => each.undoable);
  if (waiting.length === 0) return null;
  if (waiting.length > 1) return `${waiting.length} tasks completed`;
  const task = data.tasks.find((each) => each.id === waiting[0].id);
  return task ? `Completed “${plainText(task.content)}”` : "1 task completed";
}

/** "No tasks", "1 task", "12 tasks". */
export function countLabel(total: number): string {
  if (total === 0) return "No tasks";
  return total === 1 ? "1 task" : `${total} tasks`;
}

/** How many tasks the view lists as overdue; zero for a view that has no such list. */
export function overdueCount(model: ViewModel): number {
  return model.groups.find((each) => each.id === OVERDUE_GROUP)?.count ?? 0;
}

/**
 * What to say when moving several tasks at once did not work for all of them:
 * which ones, and why. `attempted` is how many were to be moved. The tasks
 * that were not moved also stay where they were in the list.
 */
export function moveFailure(unchanged: { name: string; reason: string }[], attempted: number): string {
  if (unchanged.length === 0) return "";
  const reason = unchanged[0].reason;
  if (unchanged.length >= attempted) return `No tasks were moved. ${reason}`.trim();

  const names = unchanged.filter((each) => each.name !== "").map((each) => `“${plainText(each.name)}”`);
  const shown = names.slice(0, 3);
  const rest = unchanged.length - shown.length;
  let which: string;
  if (shown.length === 0) which = countLabel(rest).toLowerCase();
  else if (rest > 0) which = `${shown.join(", ")} and ${rest} more`;
  else which = shown.length === 1 ? shown[0] : `${shown.slice(0, -1).join(", ")} and ${shown.at(-1)}`;
  return `Could not move ${which}. ${reason}`.trim();
}

/** What to say when tasks that were ticked off come back because Todoist was not told. */
export function closeFailure(names: string[], reason: string): string {
  const what = names.length === 1 && names[0] !== "" ? `“${plainText(names[0])}”` : names.length === 1 ? "the task" : `${names.length} tasks`;
  return `Could not complete ${what}. ${reason}`.trim();
}

/**
 * One line saying what Quick Add made of the text, such as
 * "Added to Personal · Tomorrow 9:00 · P1 · @phone". `task` is null when
 * Todoist added it without describing it. `source` is the source it was added
 * to, in multi mode: its project is looked for among that source's only.
 */
export function addedSummary(task: Task | null, data: TaskData, now: Date, source?: SourceKind | null): string {
  if (!task) return "Added";
  const project = data.projects.find((each) => each.id === task.project_id && (!source || !each.source || each.source === source));
  const parts = [project ? `Added to ${project.name}` : "Added"];
  const due = parseDue(task.due);
  if (due) {
    const day = formatDay(due.day, dayOf(now));
    parts.push(due.at !== null ? `${day} ${formatTime(due.at)}` : day);
  }
  const level = priorityLevel(task);
  if (level < 4) parts.push(`P${level}`);
  for (const label of task.labels) parts.push(`@${label}`);
  return parts.join(" · ");
}

export function viewTitle(view: View, data: TaskData, options: ViewOptions = {}): string {
  if (options.projects === false && (view.kind === "projects" || view.kind === "project")) return "All tasks";
  switch (view.kind) {
    case "today":
      return "Today";
    case "day":
      return "Timeline";
    case "upcoming":
      return "Upcoming";
    case "projects":
      return "All projects";
    case "project": {
      const project = data.projects.find((each) => each.id === view.projectId);
      if (!project) return "Project";
      // In multi mode the title says whose project it is: "Todoist · Work".
      const name = options.multi && project.source ? options.sources?.[project.source]?.name : undefined;
      return name !== undefined ? placeLabel(project, name) : project.name;
    }
    case "filter":
      return view.name || view.query;
  }
}

/**
 * The projects of one source: for a chooser that must not offer another
 * source's, such as the task editor's (a task never moves to another source)
 * and the add box's for the source it adds to. A project without a source is
 * taken to be of any source, unless `strict`. All of them without a source.
 */
export function projectsOfSource(projects: Project[], source: SourceKind | null | undefined, strict = false): Project[] {
  if (!source) return projects;
  return projects.filter((project) => project.source === source || (!strict && project.source === undefined));
}

/** The project a task is in, of its own source, from a list of projects; null when it is in none that is listed. */
export function projectOfTask(projects: readonly Project[], task: Pick<Task, "project_id" | "source">): Project | null {
  if (task.project_id === null) return null;
  return projects.find((project) => project.id === task.project_id && sameSource(project, task)) ?? null;
}

/**
 * What the focus card, a Done today row and the like say about where a task
 * is, outside the lists: with one source the project's name (null without
 * one, as before); in multi mode "Todoist · Work", or the source's name alone.
 */
export function whereLabel(project: Pick<Project, "name"> | null, source: SourceKind | null | undefined, options: ViewOptions = {}): string | null {
  const name = options.multi && source ? options.sources?.[source]?.name : undefined;
  if (name !== undefined) return placeLabel(project, name);
  return project?.name ?? null;
}

/** One source's projects in a picker, under the source's name in multi mode. */
export interface ProjectChoices {
  /** Null with one source, whose projects need no heading. */
  source: SourceKind | null;
  /** The source's name, for the heading; null with one source. */
  name: string | null;
  projects: { project: Project; depth: number }[];
}

/**
 * The projects a picker offers (the view switcher, the add box's and quick
 * add's list choosers): with one source, its project tree as one list without
 * a heading (exactly `projectTree`); in multi mode each shown source that has
 * projects in turn, in the shown order, named, each with its own tree. Empty
 * lists are left out. The task editor offers only the task's own source's
 * projects instead: `projectTree(projectsOfSource(projects, task.source))`.
 */
export function projectChoices(projects: Project[], options: ViewOptions = {}): ProjectChoices[] {
  const rules = options.sources;
  if (!options.multi || !rules) {
    const tree = projectTree(projects);
    return tree.length > 0 ? [{ source: null, name: null, projects: tree }] : [];
  }
  const choices: ProjectChoices[] = [];
  for (const kind of Object.keys(rules) as SourceKind[]) {
    if (!rules[kind]!.projects) continue;
    const tree = projectTree(projectsOfSource(projects, kind, true));
    if (tree.length > 0) choices.push({ source: kind, name: rules[kind]!.name, projects: tree });
  }
  return choices;
}

/** The most matches a search lists; `total` still says how many there were. */
export const SEARCH_LIMIT = 50;

/** Which parts of a task a search looks in besides its name, as the source allows. */
export interface SearchFields {
  descriptions: boolean;
  projects: boolean;
  labels: boolean;
}

export interface SearchRow extends Row {
  match: Match;
  /** A piece of the description around the first match, when the description matched. */
  snippet: Snippet | null;
  /** The plain name of the task it is under, for a subtask. */
  parent: string | null;
}

export interface SearchModel {
  rows: SearchRow[];
  /** How many matched, before the limit. */
  total: number;
}

/**
 * The open tasks that match `query`, subtasks too, best match first. Only
 * tasks the lists can show are searched: not those being completed, nor those
 * of archived projects. An empty query finds nothing.
 */
export function searchTasks(data: TaskData, query: string, now: Date, options: ViewOptions, fields: SearchFields): SearchModel {
  const wanted = terms(query);
  if (wanted.length === 0) return { rows: [], total: 0 };

  const context = createContext(data, now, options);
  const found: SearchRow[] = [];
  for (const task of context.visible) {
    // Line breaks and runs of spaces are collapsed, so that the snippet's offsets are those of the text it shows.
    // As the opened task reads it: Markdown marks off, a Markdown link by its text (its target is not searched).
    const description = fields.descriptions ? descriptionText(task.description ?? "").replace(/\s+/g, " ").trim() : "";
    // With several sources, only where the task's own source has projects.
    const projectName = fields.projects && (!context.rules || rulesOf(context, task.source).projects) ? (projectOf(context, task)?.name ?? null) : null;
    const match = matchTask(
      {
        name: plainText(task.content),
        description: description !== "" ? description : null,
        project: projectName,
        labels: fields.labels ? task.labels : [],
      },
      wanted,
    );
    if (!match) continue;
    const parent = task.parent_id ? context.byId.get(task.parent_id) : undefined;
    found.push({
      ...row(context, task, "full", true),
      match,
      snippet: match.description.length > 0 ? snippet(description, match.description) : null,
      parent: parent ? plainText(parent.content) : null,
    });
  }

  const dueOrder = byDue(context);
  found.sort((a, b) => b.match.score - a.match.score || dueOrder(a.task, b.task) || a.task.child_order - b.task.child_order);
  return { rows: found.slice(0, SEARCH_LIMIT), total: found.length };
}

/** Where to show a task: a view that lists it (or the task it is under), the row to put the keyboard on, and a folded group to open first. */
export interface Placement {
  view: View;
  /** The row to open and put the keyboard on: the task, or the nearest listed task it is under. */
  rowId: string;
  /** A folded group to unfold first, or null. */
  expand: string | null;
}

/**
 * The first of `candidates` that lists the task, so that a found task can be
 * shown in the widget. Three passes, each over the candidates in order: a view
 * listing the task in a group that is not folded; one listing the nearest
 * task above it that it lists, in a group that is not folded; then the same
 * two with folded groups allowed, which then say which group to unfold. Null
 * when no candidate lists the task or any task above it.
 */
export function placeTask(
  taskId: string,
  data: TaskData,
  candidates: View[],
  collapsed: ReadonlySet<string>,
  now: Date,
  options: ViewOptions = {},
  filterTasks: Task[] | null = null,
): Placement | null {
  const byId = new Map(data.tasks.map((task) => [task.id, task]));
  // The tasks above it, nearest first. The length limit and the check only guard against a loop in bad data.
  const above: string[] = [];
  for (let parent = byId.get(taskId)?.parent_id ?? null; parent && above.length < 20 && parent !== taskId && !above.includes(parent); parent = byId.get(parent)?.parent_id ?? null) {
    above.push(parent);
  }

  const listings = candidates.map((view) => {
    const built = buildView(view, data, filterTasks, collapsed, now, options);
    const groupOf = new Map<string, Group>();
    for (const each of built.groups) for (const listed of each.rows) groupOf.set(listed.task.id, each);
    return { view, groupOf };
  });

  const find = (ids: string[], allowFolded: boolean): Placement | null => {
    for (const { view, groupOf } of listings) {
      for (const id of ids) {
        const where = groupOf.get(id);
        if (!where || (where.collapsed && !allowFolded)) continue;
        return { view, rowId: id, expand: where.collapsed ? where.id : null };
      }
    }
    return null;
  };

  return find([taskId], false) ?? find(above, false) ?? find([taskId], true) ?? find(above, true);
}
