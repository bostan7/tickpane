import { describe, expect, it } from "vitest";
import type { Capabilities, SourceInfo } from "./backend";
import {
  addBoxDue,
  addPlaceholder,
  addProjectId,
  addTitle,
  openTargetName,
  readsAddText,
  capabilitiesOf,
  chosenAddProject,
  effectiveView,
  quickAddHint,
  repeatRule,
  shownLevel,
  showsDescription,
  sourceNameOf,
  startProjectId,
  switchOptions,
  TODOIST_CAPABILITIES,
  viewedProjectId,
  viewOptions,
} from "./source";
import { EMPTY_DATA, type Project, type Task, type TaskData } from "./todoist";
import { buildView, dueCounts, subtaskRows, timedTasks, viewTitle } from "./views";

const NOTION: Capabilities = {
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

const notion =(caps: Partial<Capabilities> = {}): SourceInfo => ({
  kind: "notion",
  name: "Notion",
  capabilities: { ...NOTION, ...caps },
  tokenEntry: "Tickpane: Notion integration token",
  connected: true,
  active: true,
  setup: null,
});

// Monday 9 November 2026, 10 in the morning.
const NOW = new Date(2026, 10, 9, 10, 0, 0);

let counter = 0;
function task(fields: Partial<Task> = {}): Task {
  counter += 1;
  return {
    id: `t${counter}`,
    content: `Task ${counter}`,
    description: "",
    project_id: null,
    section_id: null,
    parent_id: null,
    child_order: counter,
    day_order: 0,
    priority: 1,
    due: null,
    labels: [],
    ...fields,
  };
}
const day = (date: string) => ({ date, string: "", is_recurring: false });
const project = (id: string, name: string, order: number): Project => ({ id, name, color: "blue", parent_id: null, child_order: order, inbox_project: false });
const data = (tasks: Task[], projects: Project[] = []): TaskData => ({ ...EMPTY_DATA, tasks, projects });

describe("capabilities of the source", () => {
  it("are Todoist's until the backend says otherwise", () => {
    expect(capabilitiesOf(null)).toBe(TODOIST_CAPABILITIES);
    expect(sourceNameOf(undefined)).toBe("Todoist");
    expect(viewOptions(null)).toEqual({ projects: true, unfiled: false, sourceName: "Todoist" });
  });

  it("come from the source in use", () => {
    expect(capabilitiesOf(notion()).projects).toBe(false);
    expect(sourceNameOf(notion())).toBe("Notion");
    expect(viewOptions(notion())).toEqual({ projects: false, unfiled: true, sourceName: "Notion" });
    expect(viewOptions(notion({ projects: true })).projects).toBe(true);
  });
});

describe("the view to show", () => {
  it("keeps every view Todoist has", () => {
    for (const view of [{ kind: "today" }, { kind: "day" }, { kind: "project", projectId: "p" }, { kind: "filter", query: "p1" }, { kind: "projects" }] as const) {
      expect(effectiveView(view, TODOIST_CAPABILITIES)).toBe(view);
    }
  });

  it("keeps the Timeline for every source, with times of day or without", () => {
    const day = { kind: "day" } as const;
    expect(effectiveView(day, NOTION)).toBe(day);
    expect(effectiveView(day, { ...NOTION, timesOfDay: false })).toBe(day);
  });

  it("turns a saved filter into Today where there are no filters", () => {
    expect(effectiveView({ kind: "filter", query: "p1", name: "Urgent" }, NOTION)).toEqual({ kind: "today" });
  });

  it("turns a project into the list of all tasks where there are no projects", () => {
    expect(effectiveView({ kind: "project", projectId: "p" }, NOTION)).toEqual({ kind: "projects" });
    expect(effectiveView({ kind: "project", projectId: "p" }, { ...NOTION, projects: true })).toEqual({ kind: "project", projectId: "p" });
  });
});

describe("views for a source without projects", () => {
  const tasks = [
    task({ id: "later", content: "Later", due: day("2026-11-12") }),
    task({ id: "none", content: "No date" }),
    task({ id: "soon", content: "Soon", due: day("2026-11-10") }),
    task({ id: "urgent", content: "Urgent", due: day("2026-11-10"), priority: 4 }),
  ];
  const options = viewOptions(notion());

  it("lists every open task in one group, sorted as the views sort", () => {
    const model = buildView({ kind: "projects" }, data(tasks), null, new Set(), NOW, options);
    expect(model.groups).toHaveLength(1);
    expect(model.groups[0].title).toBeNull();
    expect(model.groups[0].rows.map((row) => row.task.id)).toEqual(["urgent", "soon", "later", "none"]);
    expect(model.total).toBe(4);
  });

  it("is called All tasks", () => {
    expect(viewTitle({ kind: "projects" }, EMPTY_DATA, options)).toBe("All tasks");
    expect(viewTitle({ kind: "projects" }, EMPTY_DATA)).toBe("All projects");
  });

  it("shows no project on rows, even if the tasks carry one", () => {
    const withProject = [task({ project_id: "p", due: day("2026-11-09") })];
    const model = buildView({ kind: "today" }, data(withProject, [project("p", "Home", 1)]), null, new Set(), NOW, options);
    expect(model.groups[0].rows[0].project).toBeNull();
  });
});

describe("tasks that are in no listed project", () => {
  const projects = [project("p", "Home", 1)];
  const tasks = [task({ id: "in", project_id: "p", due: day("2026-11-09") }), task({ id: "out", project_id: null, due: day("2026-11-09") })];

  it("are hidden for Todoist, as they always were", () => {
    const model = buildView({ kind: "today" }, data(tasks, projects), null, new Set(), NOW);
    expect(model.groups[0].rows.map((row) => row.task.id)).toEqual(["in"]);
  });

  it("stay in the lists for another source, in a group of their own under projects", () => {
    const options = viewOptions(notion({ projects: true }));
    const today = buildView({ kind: "today" }, data(tasks, projects), null, new Set(), NOW, options);
    expect(today.total).toBe(2);
    const all = buildView({ kind: "projects" }, data(tasks, projects), null, new Set(), NOW, options);
    expect(all.groups.map((group) => group.title)).toEqual(["Home", "No project"]);
    expect(all.groups[1].rows.map((row) => row.task.id)).toEqual(["out"]);
    expect(dueCounts(data(tasks, projects), NOW, options).today).toBe(2);
    expect(timedTasks(data(tasks, projects), NOW, options)).toEqual([]);
    expect(subtaskRows(data(tasks, projects), "in", NOW, options)).toEqual([]);
  });

  it("name the service when a project is gone", () => {
    const model = buildView({ kind: "project", projectId: "x" }, data(tasks, projects), null, new Set(), NOW, viewOptions(notion({ projects: true })));
    expect(model.emptyMessage).toBe("This project is no longer in Notion");
    expect(buildView({ kind: "project", projectId: "x" }, data(tasks, projects), null, new Set(), NOW).emptyMessage).toBe("This project is no longer in Todoist");
  });
});

describe("what rows and details show", () => {
  it("shows a description only where it comes with the task", () => {
    const described = { description: "Some text" };
    expect(showsDescription(described, TODOIST_CAPABILITIES)).toBe(true);
    expect(showsDescription({ description: "  " }, TODOIST_CAPABILITIES)).toBe(false);
    expect(showsDescription(described, NOTION)).toBe(false);
    expect(showsDescription(described, { ...NOTION, descriptions: "none" })).toBe(false);
  });

  it("shows the repeat rule only where tasks repeat", () => {
    const repeating = { due: { date: "2026-11-09", string: " every monday ", is_recurring: true } };
    expect(repeatRule(repeating, TODOIST_CAPABILITIES)).toBe("every monday");
    expect(repeatRule(repeating, NOTION)).toBeNull();
    expect(repeatRule({ due: null }, TODOIST_CAPABILITIES)).toBeNull();
  });

  it("shows every task as normal priority where there are no priorities", () => {
    expect(shownLevel(1, TODOIST_CAPABILITIES)).toBe(1);
    expect(shownLevel(1, NOTION)).toBe(4);
    expect(shownLevel(2, { ...NOTION, priorities: true })).toBe(2);
  });
});

describe("the add box with the page reading the text", () => {
  it("reads the text only for a source that does not, and only while the setting is on", () => {
    expect(readsAddText(TODOIST_CAPABILITIES, true)).toBe(false);
    expect(readsAddText(NOTION, true)).toBe(true);
    expect(readsAddText(NOTION, false)).toBe(false);
  });

  it("words the field for that mode, with no time where the source has none", () => {
    expect(addPlaceholder(NOTION, true)).toBe("Add a task, e.g. Dentist tomorrow 9am p1");
    expect(addPlaceholder({ ...NOTION, timesOfDay: false }, true)).toBe("Add a task, e.g. Dentist tomorrow p1");
    expect(addTitle({ ...NOTION, timesOfDay: false }, "Notion", true)).toContain("quotes");
    expect(addTitle({ ...NOTION, timesOfDay: false }, "Notion", true)).not.toContain("time");
    expect(quickAddHint(NOTION, "Notion", true)).toBe("Enter adds it · Esc closes");
  });

  it("leaves the parser-off wording as it was", () => {
    expect(addPlaceholder(NOTION, false)).toBe("Add a task");
    expect(addTitle(NOTION, "Notion", false)).toBe("Choose a day, and a time if you like, under the text.");
  });

  it("names Obsidian for the open button of Markdown notes", () => {
    expect(openTargetName("Markdown notes")).toBe("Obsidian");
    expect(openTargetName("Todoist")).toBe("Todoist");
  });

  it("lets Todoist move tasks", () => {
    expect(TODOIST_CAPABILITIES.moveTasks).toBe(true);
  });
});

describe("the add box", () => {
  it("says what Todoist reads, as it always did", () => {
    expect(addTitle(TODOIST_CAPABILITIES, "Todoist")).toBe("Todoist reads dates, #project, @label and p1 to p4 from the text.");
    expect(quickAddHint(TODOIST_CAPABILITIES, "Todoist")).toBe("Enter adds it · Esc closes · Todoist reads dates, #project, @label and p1 to p4");
    expect(addPlaceholder(TODOIST_CAPABILITIES)).toBe("Add a task, e.g. Dentist tomorrow 9am p1");
  });

  it("gives a plain hint for a source that does not read the text", () => {
    expect(addTitle(NOTION, "Notion")).toBe("Choose a day, and a time if you like, under the text.");
    expect(addTitle({ ...NOTION, timesOfDay: false }, "Notion")).toBe("Choose a day under the text.");
    expect(quickAddHint(NOTION, "Notion")).toBe("Enter adds it · Esc closes");
    expect(addPlaceholder(NOTION)).toBe("Add a task");
  });

  it("sends the project being viewed only for a source that does not read the text", () => {
    const inProject = { kind: "project", projectId: "p" } as const;
    expect(addProjectId(inProject, TODOIST_CAPABILITIES)).toBeNull();
    expect(addProjectId(inProject, { ...NOTION, projects: true })).toBe("p");
    expect(addProjectId(inProject, NOTION)).toBeNull();
    expect(addProjectId({ kind: "today" }, { ...NOTION, projects: true })).toBeNull();
  });
});

describe("the due date of a task added from the date field", () => {
  const today = "2026-11-09";

  it("has none when nothing is chosen", () => {
    expect(addBoxDue(null, "", today, true)).toEqual({ due: null, problem: null });
  });

  it("is a whole day for a day alone", () => {
    expect(addBoxDue("2026-11-12", "", today, true)).toEqual({ due: { date: "2026-11-12" }, problem: null });
  });

  it("is a floating wall time for a day and a time", () => {
    expect(addBoxDue("2026-11-12", "9:30", today, true).due).toEqual({ date: "2026-11-12T09:30:00" });
    expect(addBoxDue("2026-11-12", "2pm", today, true).due).toEqual({ date: "2026-11-12T14:00:00" });
  });

  it("takes a time with no day to be today", () => {
    expect(addBoxDue(null, "08:15", today, true).due).toEqual({ date: "2026-11-09T08:15:00" });
  });

  it("says when the time is not clear, and sends no date", () => {
    expect(addBoxDue("2026-11-12", "soonish", today, true)).toEqual({ due: null, problem: "That time is not clear. Try 14:30 or 2pm." });
  });

  it("ignores the time where the source has no times of day", () => {
    expect(addBoxDue("2026-11-12", "9:30", today, false).due).toEqual({ date: "2026-11-12" });
    expect(addBoxDue(null, "9:30", today, false).due).toBeNull();
    expect(addBoxDue(null, "soonish", today, false).problem).toBeNull();
  });
});

describe("choosing the list when adding (Google Tasks)", () => {
  const lists = [
    { id: "a", inbox_project: false },
    { id: "b", inbox_project: true },
    { id: "c", inbox_project: false },
  ];
  const GOOGLE: Capabilities = { ...NOTION, projects: true, chooseProjectOnAdd: true, timesOfDay: false, editDescriptions: true };

  it("starts on the list being viewed, else the default one, else the first", () => {
    expect(startProjectId(lists, "c")).toBe("c");
    expect(startProjectId(lists, null)).toBe("b");
    expect(startProjectId(lists, "gone")).toBe("b");
    expect(
      startProjectId(
        [
          { id: "x", inbox_project: false },
          { id: "y", inbox_project: false },
        ],
        null,
      ),
    ).toBe("x");
    expect(startProjectId([], "c")).toBeNull();
  });

  it("reads the viewed project from the view", () => {
    expect(viewedProjectId({ kind: "project", projectId: "c" })).toBe("c");
    expect(viewedProjectId({ kind: "today" })).toBeNull();
  });

  it("keeps a choice that is still there, else starts again", () => {
    expect(chosenAddProject(GOOGLE, lists, "a", "c")).toBe("a");
    expect(chosenAddProject(GOOGLE, lists, "deleted", "c")).toBe("c");
    expect(chosenAddProject(GOOGLE, lists, null, null)).toBe("b");
  });

  it("offers no list for Todoist or Notion, so their add requests stay as they are", () => {
    expect(chosenAddProject(TODOIST_CAPABILITIES, lists, "a", "c")).toBeNull();
    expect(chosenAddProject(NOTION, lists, "a", "c")).toBeNull();
  });
});

describe("the sources the connect screen switches to", () => {
  const info = (kind: SourceInfo["kind"], fields: Partial<SourceInfo> = {}): SourceInfo => ({
    kind,
    name: kind,
    capabilities: TODOIST_CAPABILITIES,
    tokenEntry: "",
    connected: false,
    active: false,
    setup: null,
    ...fields,
  });

  it("offers the other sources, not the one in use or the one being connected", () => {
    const all = [info("todoist", { active: true }), info("notion"), info("googletasks", { connected: true })];
    expect(switchOptions(all, "todoist").map((each) => each.kind)).toEqual(["notion", "googletasks"]);
    expect(switchOptions(all, "notion").map((each) => each.kind)).toEqual(["googletasks"]);
  });

  it("offers Markdown notes like Notion", () => {
    const all = [info("todoist", { active: true }), info("notion"), info("googletasks"), info("markdown")];
    expect(switchOptions(all, "todoist").map((each) => each.kind)).toEqual(["notion", "markdown"]);
    expect(switchOptions(all, "markdown").map((each) => each.kind)).toEqual(["notion"]);
  });

  it("leaves Google Tasks out until it is signed in and needs no setup", () => {
    const base = [info("todoist", { active: true }), info("notion", { connected: true })];
    expect(switchOptions([...base, info("googletasks")], "todoist").map((each) => each.kind)).toEqual(["notion"]);
    expect(switchOptions([...base, info("googletasks", { connected: true, setup: "Turn the API on." })], "todoist").map((each) => each.kind)).toEqual(["notion"]);
  });
});
