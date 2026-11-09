// Turns the synced tasks into what a view shows: groups of rows, already
// filtered, ordered and worded. Pure functions, so the rules can be tested.

import { addDays, dayOf, formatDay, formatDayHeading, formatTime, parseDue, type Day, type DueMoment } from "./dates";
import { colorOf, type Project, type Task, type TaskData } from "./todoist";

export type View =
  | { kind: "today" }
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
}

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
  count: number;
  rows: Row[];
}

export interface ViewModel {
  groups: Group[];
  total: number;
  /** What to say when `total` is zero. */
  emptyMessage: string;
}

/** Today plus the six days after it. */
export const UPCOMING_DAYS = 7;

interface Context {
  today: Day;
  now: number;
  projects: Map<string, Project>;
  /** Tasks in a project we know about; tasks of archived projects are left out. */
  visible: Task[];
  visibleIds: Set<string>;
  subtasks: Map<string, number>;
  due: Map<string, DueMoment | null>;
}

function createContext(data: TaskData, now: Date): Context {
  const projects = new Map(data.projects.map((project) => [project.id, project]));
  // With no project list at all, hiding by project would hide everything.
  const visible =
    projects.size === 0
      ? data.tasks
      : data.tasks.filter((task) => task.project_id !== null && projects.has(task.project_id));

  const subtasks = new Map<string, number>();
  for (const task of visible) {
    if (task.parent_id) subtasks.set(task.parent_id, (subtasks.get(task.parent_id) ?? 0) + 1);
  }
  return {
    today: dayOf(now),
    now: now.getTime(),
    projects,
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

function row(context: Context, task: Task, style: "full" | "time" | "none", showProject: boolean): Row {
  return {
    task,
    due: style === "none" ? null : dueChip(context, task, style),
    project: showProject && task.project_id ? (context.projects.get(task.project_id) ?? null) : null,
    subtasks: context.subtasks.get(task.id) ?? 0,
  };
}

function group(id: string, title: string | null, rows: Row[], collapsed: ReadonlySet<string>, options: Partial<Pick<Group, "tone" | "color" | "depth" | "collapsible">> = {}): Group {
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

function todayView(context: Context, collapsed: ReadonlySet<string>): ViewModel {
  const dated = context.visible.filter((task) => dueOf(context, task) !== null).sort(byDue(context));
  const overdue = dated.filter((task) => dueOf(context, task)!.day < context.today);
  const dueToday = dated.filter((task) => dueOf(context, task)!.day === context.today);

  const groups: Group[] = [];
  if (overdue.length > 0) {
    groups.push(group("overdue", "Overdue", overdue.map((task) => row(context, task, "full", true)), collapsed, { tone: "overdue" }));
  }
  if (dueToday.length > 0) {
    // "Today" only needs saying when there is an Overdue list above it.
    groups.push(group("today", overdue.length > 0 ? "Today" : null, dueToday.map((task) => row(context, task, "time", true)), collapsed));
  }
  return model(groups, "Nothing due today");
}

function upcomingView(context: Context, data: TaskData, collapsed: ReadonlySet<string>): ViewModel {
  const dated = context.visible.filter((task) => dueOf(context, task) !== null).sort(byDue(context));
  const groups: Group[] = [];

  const overdue = dated.filter((task) => dueOf(context, task)!.day < context.today);
  if (overdue.length > 0) {
    groups.push(group("overdue", "Overdue", overdue.map((task) => row(context, task, "full", true)), collapsed, { tone: "overdue" }));
  }
  for (let offset = 0; offset < UPCOMING_DAYS; offset++) {
    const day = addDays(context.today, offset);
    const tasks = dated.filter((task) => dueOf(context, task)!.day === day);
    if (tasks.length === 0) continue;
    groups.push(group(`day:${day}`, formatDayHeading(day, context.today), tasks.map((task) => row(context, task, "time", true)), collapsed));
  }

  const projectOrder = new Map(projectTree(data.projects).map(({ project }, index) => [project.id, index]));
  const position = (task: Task) => projectOrder.get(task.project_id ?? "") ?? Number.MAX_SAFE_INTEGER;
  const undated = context.visible
    .filter((task) => dueOf(context, task) === null)
    .sort((a, b) => position(a) - position(b) || a.child_order - b.child_order);
  if (undated.length > 0) {
    groups.push(group("undated", "No date", undated.map((task) => row(context, task, "none", true)), collapsed, { tone: "muted", collapsible: true }));
  }
  return model(groups, "Nothing scheduled, and no undated tasks");
}

function bySectionThenOrder(data: TaskData) {
  const sectionOrder = new Map(data.sections.map((section) => [section.id, section.section_order]));
  // Tasks outside any section come first, as in Todoist.
  const position = (task: Task) => (task.section_id ? (sectionOrder.get(task.section_id) ?? 0) + 1 : 0);
  return (a: Task, b: Task) => position(a) - position(b) || a.child_order - b.child_order;
}

function allProjectsView(context: Context, data: TaskData, collapsed: ReadonlySet<string>): ViewModel {
  const tasks = topLevel(context).sort(bySectionThenOrder(data));
  const groups: Group[] = [];
  for (const { project, depth } of projectTree(data.projects)) {
    const own = tasks.filter((task) => task.project_id === project.id);
    if (own.length === 0) continue;
    groups.push(
      group(`project:${project.id}`, project.name, own.map((task) => row(context, task, "full", false)), collapsed, {
        color: colorOf(project.color),
        depth,
        collapsible: true,
      }),
    );
  }
  return model(groups, "No open tasks");
}

function oneProjectView(context: Context, data: TaskData, projectId: string, collapsed: ReadonlySet<string>): ViewModel {
  if (!context.projects.has(projectId)) return model([], "This project is no longer in Todoist");

  const tasks = topLevel(context).filter((task) => task.project_id === projectId).sort((a, b) => a.child_order - b.child_order);
  const sections = data.sections.filter((section) => section.project_id === projectId).sort((a, b) => a.section_order - b.section_order);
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
  // Keep Todoist's own order for filter results.
  return model(tasks.length > 0 ? [group("results", null, tasks.map((task) => row(context, task, "full", true)), collapsed)] : [], "No tasks match this filter");
}

/**
 * Builds what `view` shows. `filterTasks` is the filter endpoint's answer and is
 * only used by the filter view; `collapsed` holds the ids of folded groups.
 */
export function buildView(view: View, data: TaskData, filterTasks: Task[] | null, collapsed: ReadonlySet<string>, now: Date): ViewModel {
  const context = createContext(data, now);
  switch (view.kind) {
    case "today":
      return todayView(context, collapsed);
    case "upcoming":
      return upcomingView(context, data, collapsed);
    case "projects":
      return allProjectsView(context, data, collapsed);
    case "project":
      return oneProjectView(context, data, view.projectId, collapsed);
    case "filter":
      return filterView(context, filterTasks ?? [], collapsed);
  }
}

export function viewTitle(view: View, data: TaskData): string {
  switch (view.kind) {
    case "today":
      return "Today";
    case "upcoming":
      return "Upcoming";
    case "projects":
      return "All projects";
    case "project":
      return data.projects.find((project) => project.id === view.projectId)?.name ?? "Project";
    case "filter":
      return view.name || view.query;
  }
}
