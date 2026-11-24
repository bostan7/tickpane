import { describe, expect, it } from "vitest";
import type { Capabilities, SourceInfo, SourceKind } from "./backend";
import { dayOf } from "./dates";
import { mergeData, type Lane } from "./lanes";
import { reminderSchedule } from "./reminders";
import { TODOIST_CAPABILITIES, viewOptionsFor, type SourcesState } from "./source";
import type { Project, Section, Task, TaskData } from "./todoist";
import {
  addedSummary,
  buildView,
  dueCounts,
  noProjectGroupId,
  projectChoices,
  projectOfTask,
  projectsOfSource,
  projectTree,
  searchTasks,
  sourceHeadingId,
  viewTitle,
  whereLabel,
  type Group,
  type ViewOptions,
} from "./views";

// Monday 9 November 2026, noon.
const NOW = new Date(2026, 10, 9, 12, 0, 0);
const TODAY = dayOf(NOW);
const NONE = new Set<string>();

const NOTION_CAPS: Capabilities = {
  projects: false,
  labels: false,
  priorities: false,
  timesOfDay: true,
  repeating: false,
  subtasks: false,
  descriptions: "onDemand",
  naturalLanguageAdd: false,
  completedToday: true,
  filters: false,
  editDescriptions: false,
  chooseProjectOnAdd: false,
  moveTasks: true,
};
const CAPS: Partial<Record<SourceKind, Capabilities>> = {
  todoist: TODOIST_CAPABILITIES,
  notion: NOTION_CAPS,
  googletasks: { ...NOTION_CAPS, projects: true, chooseProjectOnAdd: true, timesOfDay: false },
  markdown: { ...NOTION_CAPS, projects: true, labels: true, moveTasks: false },
};
const NAMES: Partial<Record<SourceKind, string>> = { todoist: "Todoist", notion: "Notion", googletasks: "Google Tasks", markdown: "Markdown notes" };

function state(shown: SourceKind[], fallback: SourceKind = shown[0]): SourcesState {
  const kinds: SourceKind[] = ["todoist", "notion", "googletasks", "markdown"];
  const sources: SourceInfo[] = kinds.map((kind) => ({
    kind,
    name: NAMES[kind]!,
    capabilities: CAPS[kind]!,
    tokenEntry: kind,
    connected: true,
    active: shown.includes(kind),
    isDefault: kind === fallback,
    setup: null,
  }));
  return { source: sources.find((each) => each.kind === fallback)!, sources, shown };
}

let nextId = 1;
function task(fields: Partial<Task> & { on?: string } = {}): Task {
  const { on, ...rest } = fields;
  return {
    id: String(nextId++),
    content: "Task",
    description: "",
    project_id: null,
    section_id: null,
    parent_id: null,
    child_order: 0,
    day_order: 0,
    priority: 1,
    due: on ? { date: on, string: "", is_recurring: false } : null,
    labels: [],
    ...rest,
  };
}

function project(id: string, fields: Partial<Project> = {}): Project {
  return { id, name: id, color: "blue", parent_id: null, child_order: 0, inbox_project: false, ...fields };
}

function data(tasks: Task[], projects: Project[] = [], sections: Section[] = []): TaskData {
  return { tasks, projects, sections, labels: [], filters: [], closing: [] };
}

function lane(source: SourceKind, own: TaskData): Lane {
  return { source, data: own, status: { auth: "ok", phase: "idle", error: null, syncedAt: 0, hasSnapshot: true, setup: null }, filter: null, done: null };
}

/** The data of several sources as the widget merges it, and the view options it goes with. */
function merged(parts: [SourceKind, TaskData][], fallback?: SourceKind): { data: TaskData; options: ViewOptions } {
  const shown = parts.map(([kind]) => kind);
  return { data: mergeData(parts.map(([kind, own]) => lane(kind, own))), options: viewOptionsFor(state(shown, fallback)) };
}

const titles = (groups: Group[]) => groups.map((each) => each.title);
const ids = (groups: Group[]) => groups.map((each) => each.id);
const names = (rows: { task: Task }[]) => rows.map((each) => each.task.content);

describe("one source shown, as before", () => {
  it("gives the same view with the source's tags and its options as without", () => {
    const make = () =>
      data(
        [task({ id: "a", content: "Inbox task", project_id: "inbox", on: TODAY }), task({ id: "b", content: "Work task", project_id: "work" }), task({ id: "c", content: "Archived", project_id: "gone" })],
        [project("inbox", { inbox_project: true }), project("work", { name: "Work" })],
      );
    const plain = make();
    const tagged = mergeData([lane("todoist", make())]);
    const options = viewOptionsFor(state(["todoist"]));
    expect(options.sources).toBeUndefined();
    expect(options.multi).toBeUndefined();
    for (const view of [{ kind: "today" }, { kind: "upcoming" }, { kind: "projects" }, { kind: "project", projectId: "work" }] as const) {
      const before = buildView(view, plain, null, NONE, NOW);
      const after = buildView(view, tagged, null, NONE, NOW, options);
      expect(ids(after.groups), view.kind).toEqual(ids(before.groups));
      expect(after.groups.map((each) => names(each.rows))).toEqual(before.groups.map((each) => names(each.rows)));
      // No source or label on the rows: they render as before.
      for (const each of after.groups.flatMap((one) => one.rows)) {
        expect("source" in each).toBe(false);
        expect("label" in each).toBe(false);
      }
    }
    expect(buildView({ kind: "projects" }, tagged, null, NONE, NOW, options).groups.some((each) => each.heading)).toBe(false);
    expect(viewTitle({ kind: "project", projectId: "work" }, tagged, options)).toBe("Work");
  });

  it("keeps the one source's No project group as project:none", () => {
    const own = mergeData([lane("googletasks", data([task({ content: "Loose", project_id: null })], [project("list", { inbox_project: true })]))]);
    const view = buildView({ kind: "projects" }, own, null, NONE, NOW, viewOptionsFor(state(["googletasks"])));
    expect(ids(view.groups)).toEqual(["project:none"]);
    expect(noProjectGroupId()).toBe("project:none");
  });
});

describe("several sources: rows", () => {
  it("lists tasks of the same names from both sources, each knowing its source and saying where it is", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Buy milk", project_id: "work", on: TODAY })], [project("work", { name: "Work" })])],
      ["notion", data([task({ content: "Buy milk", on: TODAY })])],
    ]);
    const rows = buildView({ kind: "today" }, both, null, NONE, NOW, options).groups[0].rows;
    expect(rows.map((each) => [each.task.content, each.source, each.label])).toEqual([
      ["Buy milk", "todoist", "Todoist · Work"],
      ["Buy milk", "notion", "Notion"],
    ]);
    // `project` is as it was: the project of the row's own source, or none.
    expect(rows.map((each) => each.project?.name ?? null)).toEqual(["Work", null]);
  });

  it("hides a Todoist task of an unlisted project but keeps another source's task in no project", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Archived", project_id: "gone", on: TODAY }), task({ content: "Listed", project_id: "work", on: TODAY })], [project("work")])],
      ["markdown", data([task({ content: "Loose line", project_id: "md-unknown.md", on: TODAY })], [project("md-notes.md")])],
    ]);
    expect(names(buildView({ kind: "today" }, both, null, NONE, NOW, options).groups[0].rows)).toEqual(["Listed", "Loose line"]);
    expect(dueCounts(both, NOW, options)).toEqual({ today: 2, overdue: 0 });
  });

  it("keeps a source's tasks when that source has no projects listed at all", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Listed", project_id: "work", on: TODAY })], [project("work")])],
      ["googletasks", data([task({ content: "Google task", project_id: "list-1", on: TODAY })], [])],
    ]);
    expect(names(buildView({ kind: "today" }, both, null, NONE, NOW, options).groups[0].rows)).toEqual(["Listed", "Google task"]);
  });

  it("never names another source's project, even with the same id", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Todoist one", project_id: "p1", on: TODAY })], [project("p1", { name: "Todoist project" })])],
      ["markdown", data([task({ content: "Notes one", project_id: "p1", on: TODAY })], [project("p1", { name: "notes.md" })])],
    ]);
    const rows = buildView({ kind: "today" }, both, null, NONE, NOW, options).groups[0].rows;
    expect(rows.map((each) => each.label)).toEqual(["Todoist · Todoist project", "Markdown notes · notes.md"]);
  });

  it("labels the rows of Upcoming, a filter and the search, but not those under a project heading", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Call bank", project_id: "home" })], [project("home", { name: "Home" })])],
      ["notion", data([task({ content: "Call Maria" })])],
    ]);
    const undated = buildView({ kind: "upcoming" }, both, null, NONE, NOW, options).groups.find((each) => each.id === "undated")!;
    expect(undated.rows.map((each) => each.label)).toEqual(["Todoist · Home", "Notion"]);
    const filtered = buildView({ kind: "filter", query: "p1" }, both, [both.tasks[0]], NONE, NOW, options).groups[0];
    expect(filtered.rows[0].label).toBe("Todoist · Home");
    const found = searchTasks(both, "call", NOW, options, { descriptions: false, projects: true, labels: true });
    expect(found.rows.map((each) => [each.task.content, each.source, each.label])).toEqual([
      ["Call bank", "todoist", "Todoist · Home"],
      ["Call Maria", "notion", "Notion"],
    ]);
    const home = buildView({ kind: "project", projectId: "home" }, both, null, NONE, NOW, options).groups[0];
    expect(home.rows.map((each) => [each.source, each.label])).toEqual([["todoist", null]]);
  });

  it("searches a project's name only where the task's own source has projects", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Pay", project_id: "home" })], [project("home", { name: "Home" })])],
      ["notion", data([task({ content: "Pay too", project_id: "home" })])],
    ]);
    const found = searchTasks(both, "home", NOW, options, { descriptions: false, projects: true, labels: false });
    expect(names(found.rows)).toEqual(["Pay"]);
  });

  it("lists the undated tasks by source, then by each source's projects", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Todoist B", project_id: "b" }), task({ content: "Todoist A", project_id: "a" })], [project("a", { child_order: 1 }), project("b", { child_order: 2 })])],
      ["markdown", data([task({ content: "Notes loose", project_id: null }), task({ content: "Notes X", project_id: "md-x.md" })], [project("md-x.md")])],
    ]);
    const undated = buildView({ kind: "upcoming" }, both, null, NONE, NOW, options).groups.find((each) => each.id === "undated")!;
    expect(names(undated.rows)).toEqual(["Todoist A", "Todoist B", "Notes X", "Notes loose"]);
  });

  it("reminds of each source's timed tasks, saying their source", () => {
    const { data: both, options } = merged([
      ["todoist", data([task({ content: "Call", due: { date: "2026-11-09T15:00:00", datetime: "2026-11-09T15:00:00", string: "", is_recurring: false } })])],
      ["notion", data([task({ content: "Meet", due: { date: "2026-11-09T16:00:00", datetime: "2026-11-09T16:00:00", string: "", is_recurring: false } })])],
    ]);
    expect(reminderSchedule(both, NOW, options).map((each) => [each.title, each.source])).toEqual([
      ["Call", "todoist"],
      ["Meet", "notion"],
    ]);
  });
});

describe("several sources: All projects", () => {
  const sources = (): [SourceKind, TaskData][] => [
    [
      "todoist",
      data(
        [task({ content: "Inbox task", project_id: "inbox" }), task({ content: "Work task", project_id: "work" }), task({ content: "Sub-project task", project_id: "sub" })],
        [project("inbox", { name: "Inbox", inbox_project: true }), project("work", { name: "Work", child_order: 1 }), project("sub", { name: "Sub", parent_id: "work" })],
      ),
    ],
    ["notion", data([task({ content: "Notion task" }), task({ content: "Second Notion task" })])],
    ["markdown", data([task({ content: "Note line", project_id: "md-a.md" }), task({ content: "Loose line", project_id: null })], [project("md-a.md", { name: "a.md" })])],
  ];

  it("puts each source's projects under a heading naming it, then its No project group", () => {
    const { data: all, options } = merged(sources());
    const view = buildView({ kind: "projects" }, all, null, NONE, NOW, options);
    expect(ids(view.groups)).toEqual([
      "source:todoist",
      "project:inbox",
      "project:work",
      "project:sub",
      "source:notion",
      "project:none:notion",
      "source:markdown",
      "project:md-a.md",
      "project:none:markdown",
    ]);
    expect(titles(view.groups)).toEqual(["Todoist", "Inbox", "Work", "Sub", "Notion", null, "Markdown notes", "a.md", "No project"]);
    expect(view.groups.map((each) => each.depth)).toEqual([0, 0, 0, 1, 0, 0, 0, 0, 0]);
    expect(sourceHeadingId("notion")).toBe("source:notion");
    expect(noProjectGroupId("markdown")).toBe("project:none:markdown");
  });

  it("makes a heading an empty group that is not folded and not counted", () => {
    const { data: all, options } = merged(sources());
    const view = buildView({ kind: "projects" }, all, null, new Set(["source:todoist", "project:none:markdown"]), NOW, options);
    const heading = view.groups[0];
    expect(heading).toMatchObject({ heading: "todoist", title: "Todoist", rows: [], events: [], count: 0, collapsible: false, collapsed: false, dropDay: null });
    expect(view.groups.filter((each) => each.heading).map((each) => each.heading)).toEqual(["todoist", "notion", "markdown"]);
    expect(view.total).toBe(7);
    // A source's No project group folds as before.
    expect(view.groups.find((each) => each.id === "project:none:markdown")?.collapsed).toBe(true);
    // Rows under a project heading say no project; they keep their source.
    expect(view.groups[1].rows.map((each) => [each.source, each.label])).toEqual([["todoist", null]]);
  });

  it("leaves out a source with no open tasks", () => {
    const { data: all, options } = merged([...sources().slice(0, 1), ["notion", data([])]]);
    expect(buildView({ kind: "projects" }, all, null, NONE, NOW, options).groups.filter((each) => each.heading).map((each) => each.heading)).toEqual(["todoist"]);
  });

  it("lists every task in one list, each naming its source, when no shown source has projects", () => {
    const all = mergeData([lane("notion", data([task({ content: "A", on: TODAY })])), lane("microsofttodo", data([task({ content: "B" })]))]);
    const options: ViewOptions = {
      projects: false,
      unfiled: true,
      sourceName: "Notion or Microsoft To Do",
      sources: { notion: { projects: false, unfiled: true, name: "Notion" }, microsofttodo: { projects: false, unfiled: true, name: "Microsoft To Do" } },
      multi: true,
    };
    const view = buildView({ kind: "projects" }, all, null, NONE, NOW, options);
    expect(ids(view.groups)).toEqual(["all"]);
    expect(view.groups[0].rows.map((each) => [each.task.content, each.label])).toEqual([
      ["A", "Notion"],
      ["B", "Microsoft To Do"],
    ]);
    expect(viewTitle({ kind: "projects" }, all, options)).toBe("All tasks");
  });
});

describe("several sources: a project's view and title", () => {
  const parts = (): [SourceKind, TaskData][] => [
    [
      "todoist",
      data(
        [task({ content: "Loose", project_id: "work" }), task({ content: "In section", project_id: "work", section_id: "s1" })],
        [project("work", { name: "Work" })],
        [{ id: "s1", project_id: "work", name: "Later", section_order: 1 }],
      ),
    ],
    ["notion", data([task({ content: "Notion task" })])],
  ];

  it("shows the project's tasks and sections, and says whose it is", () => {
    const { data: both, options } = merged(parts());
    const view = buildView({ kind: "project", projectId: "work" }, both, null, NONE, NOW, options);
    expect(titles(view.groups)).toEqual([null, "Later"]);
    expect(viewTitle({ kind: "project", projectId: "work" }, both, options)).toBe("Todoist · Work");
    expect(viewTitle({ kind: "projects" }, both, options)).toBe("All projects");
  });

  it("names every shown source when the project is gone from all of them", () => {
    const { data: both, options } = merged(parts());
    expect(buildView({ kind: "project", projectId: "gone" }, both, null, NONE, NOW, options).emptyMessage).toBe("This project is no longer in Todoist or Notion");
  });
});

describe("several sources: the pickers", () => {
  const { data: all, options } = merged([
    ["todoist", data([], [project("inbox", { name: "Inbox", inbox_project: true }), project("work", { name: "Work", child_order: 1 })])],
    ["notion", data([])],
    ["googletasks", data([], [project("list-1", { name: "My Tasks" })])],
  ]);

  it("groups the projects by source, naming each, and leaves out a source without projects", () => {
    expect(projectChoices(all.projects, options).map((each) => [each.source, each.name, each.projects.map((one) => one.project.name)])).toEqual([
      ["todoist", "Todoist", ["Inbox", "Work"]],
      ["googletasks", "Google Tasks", ["My Tasks"]],
    ]);
  });

  it("gives one source's tree in one unnamed list, as before", () => {
    const projects = [project("inbox", { inbox_project: true }), project("work")];
    expect(projectChoices(projects)).toEqual([{ source: null, name: null, projects: projectTree(projects) }]);
    expect(projectChoices([])).toEqual([]);
  });

  it("offers the task editor only the task's own source's projects", () => {
    const googleTask = { project_id: "list-1", source: "googletasks" as const };
    expect(projectsOfSource(all.projects, googleTask.source).map((each) => each.name)).toEqual(["My Tasks"]);
    expect(projectsOfSource(all.projects, null)).toBe(all.projects);
    expect(projectOfTask(all.projects, googleTask)?.name).toBe("My Tasks");
    expect(projectOfTask(all.projects, { project_id: "list-1", source: "todoist" })).toBeNull();
    expect(projectOfTask(all.projects, { project_id: null, source: "todoist" })).toBeNull();
  });

  it("says which project a task was added to, of the source it was added to", () => {
    const both = mergeData([lane("todoist", data([], [project("p", { name: "Todoist's" })])), lane("markdown", data([], [project("p", { name: "notes.md" })]))]);
    expect(addedSummary(task({ project_id: "p" }), both, NOW, "markdown")).toBe("Added to notes.md");
    expect(addedSummary(task({ project_id: "p" }), both, NOW, "todoist")).toBe("Added to Todoist's");
    expect(addedSummary(task({ project_id: "p" }), both, NOW, "notion")).toBe("Added");
    expect(addedSummary(task({ project_id: "p" }), both, NOW)).toBe("Added to Todoist's");
  });

  it("says where a task is outside the lists: the project with one source, the source too with several", () => {
    const work = all.projects.find((each) => each.id === "work")!;
    expect(whereLabel(work, "todoist", options)).toBe("Todoist · Work");
    expect(whereLabel(null, "notion", options)).toBe("Notion");
    expect(whereLabel(work, "todoist", {})).toBe("Work");
    expect(whereLabel(null, "todoist", {})).toBeNull();
  });
});
