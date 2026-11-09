import { describe, expect, it } from "vitest";
import { addDays, dayOf, daysBetween, formatDay, parseDue } from "./dates";
import { plainText, priorityLevel, type Project, type Section, type Task, type TaskData } from "./todoist";
import { buildView, projectTree, viewTitle } from "./views";

// Monday 9 November 2026, noon, in whatever zone the tests run in.
const NOW = new Date(2026, 10, 9, 12, 0, 0);
const TODAY = dayOf(NOW);
const NONE = new Set<string>();

let nextId = 1;

function task(fields: Partial<Task> & { on?: string } = {}): Task {
  const { on, ...rest } = fields;
  return {
    id: String(nextId++),
    content: "Task",
    description: "",
    project_id: "inbox",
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

function dataset(tasks: Task[], projects: Project[] = [project("inbox", { inbox_project: true })], sections: Section[] = []): TaskData {
  return { tasks, projects, sections, labels: [], filters: [] };
}

const titles = (groups: { title: string | null }[]) => groups.map((each) => each.title);
const names = (rows: { task: Task }[]) => rows.map((each) => each.task.content);

describe("due dates", () => {
  it("reads an all-day date without a time", () => {
    expect(parseDue({ date: "2026-11-09", string: "", is_recurring: false })).toEqual({ day: "2026-11-09", at: null });
  });

  it("reads a floating time as local wall-clock time", () => {
    const due = parseDue({ date: "2026-11-09T09:30:00", string: "", is_recurring: false });
    expect(due).toEqual({ day: "2026-11-09", at: new Date(2026, 10, 9, 9, 30).getTime() });
  });

  it("converts a fixed UTC time to the local day and time", () => {
    const instant = new Date("2026-11-09T23:30:00Z");
    const due = parseDue({ date: "2026-11-09T23:30:00Z", timezone: "Europe/Madrid", string: "", is_recurring: false });
    expect(due).toEqual({ day: dayOf(instant), at: instant.getTime() });
  });

  it("prefers the datetime field and ignores text it cannot read", () => {
    expect(parseDue({ date: "2026-11-09", datetime: "2026-11-09T07:00:00", string: "", is_recurring: false })?.at).toBe(new Date(2026, 10, 9, 7).getTime());
    expect(parseDue({ date: "someday", string: "", is_recurring: false })).toBeNull();
    expect(parseDue(null)).toBeNull();
  });

  it("does day arithmetic across month and year ends", () => {
    expect(addDays("2026-11-30", 1)).toBe("2026-12-01");
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
    expect(daysBetween("2026-11-09", "2026-11-16")).toBe(7);
    expect(daysBetween("2026-11-09", "2026-11-08")).toBe(-1);
  });

  it("words nearby days", () => {
    expect(formatDay(TODAY, TODAY)).toBe("Today");
    expect(formatDay(addDays(TODAY, 1), TODAY)).toBe("Tomorrow");
    expect(formatDay(addDays(TODAY, -1), TODAY)).toBe("Yesterday");
  });
});

describe("today view", () => {
  it("puts overdue tasks first and marks them", () => {
    const data = dataset([
      task({ content: "today", on: TODAY }),
      task({ content: "old", on: addDays(TODAY, -3) }),
      task({ content: "later", on: addDays(TODAY, 1) }),
      task({ content: "undated" }),
    ]);
    const view = buildView({ kind: "today" }, data, null, NONE, NOW);
    expect(titles(view.groups)).toEqual(["Overdue", "Today"]);
    expect(view.groups[0].tone).toBe("overdue");
    expect(names(view.groups[0].rows)).toEqual(["old"]);
    expect(view.groups[0].rows[0].due?.overdue).toBe(true);
    expect(names(view.groups[1].rows)).toEqual(["today"]);
    expect(view.total).toBe(2);
  });

  it("needs no heading when nothing is overdue", () => {
    const view = buildView({ kind: "today" }, dataset([task({ on: TODAY })]), null, NONE, NOW);
    expect(titles(view.groups)).toEqual([null]);
  });

  it("orders timed tasks by time, then untimed ones by priority", () => {
    const data = dataset([
      task({ content: "untimed normal", on: TODAY }),
      task({ content: "untimed urgent", on: TODAY, priority: 4 }),
      task({ content: "at 15", on: `${TODAY}T15:00:00` }),
      task({ content: "at 9", on: `${TODAY}T09:00:00` }),
    ]);
    const view = buildView({ kind: "today" }, data, null, NONE, NOW);
    expect(names(view.groups[0].rows)).toEqual(["at 9", "at 15", "untimed urgent", "untimed normal"]);
    // 9:00 has passed (it is noon) but the task still belongs to today.
    expect(view.groups[0].rows[0].due?.overdue).toBe(true);
    expect(view.groups[0].rows[1].due?.overdue).toBe(false);
  });

  it("says so when there is nothing due", () => {
    const view = buildView({ kind: "today" }, dataset([task({ content: "undated" })]), null, NONE, NOW);
    expect(view.total).toBe(0);
    expect(view.emptyMessage).toBe("Nothing due today");
  });

  it("leaves out tasks whose project is archived", () => {
    const data = dataset([task({ content: "kept", on: TODAY }), task({ content: "archived", on: TODAY, project_id: "gone" })]);
    expect(names(buildView({ kind: "today" }, data, null, NONE, NOW).groups[0].rows)).toEqual(["kept"]);
  });
});

describe("upcoming view", () => {
  it("groups seven days by day and puts undated tasks last", () => {
    const data = dataset([
      task({ content: "undated" }),
      task({ content: "day 6", on: addDays(TODAY, 6) }),
      task({ content: "day 7", on: addDays(TODAY, 7) }),
      task({ content: "tomorrow", on: addDays(TODAY, 1) }),
      task({ content: "today", on: TODAY }),
      task({ content: "overdue", on: addDays(TODAY, -1) }),
    ]);
    const view = buildView({ kind: "upcoming" }, data, null, NONE, NOW);
    expect(view.groups.map((each) => each.id)).toEqual(["overdue", `day:${TODAY}`, `day:${addDays(TODAY, 1)}`, `day:${addDays(TODAY, 6)}`, "undated"]);
    expect(view.groups.at(-1)?.title).toBe("No date");
    expect(names(view.groups.flatMap((each) => each.rows))).not.toContain("day 7");
  });

  it("remembers that the undated list is folded", () => {
    const view = buildView({ kind: "upcoming" }, dataset([task()]), null, new Set(["undated"]), NOW);
    expect(view.groups[0].collapsed).toBe(true);
    expect(view.groups[0].count).toBe(1);
  });
});

describe("project views", () => {
  const projects = [
    project("work", { child_order: 2 }),
    project("inbox", { inbox_project: true, child_order: 5 }),
    project("work-sub", { parent_id: "work", child_order: 1 }),
    project("home", { child_order: 1 }),
  ];

  it("lists projects as Todoist does: Inbox first, children under parents", () => {
    expect(projectTree(projects).map(({ project: each, depth }) => `${each.id}:${depth}`)).toEqual(["inbox:0", "home:0", "work:0", "work-sub:1"]);
  });

  it("groups top-level tasks by project and counts subtasks", () => {
    const parent = task({ content: "parent", project_id: "work", child_order: 1 });
    const data = dataset(
      [
        parent,
        task({ content: "child a", project_id: "work", parent_id: parent.id }),
        task({ content: "child b", project_id: "work", parent_id: parent.id }),
        task({ content: "second", project_id: "work", child_order: 2 }),
        task({ content: "inbox task" }),
      ],
      projects,
    );
    const view = buildView({ kind: "projects" }, data, null, NONE, NOW);
    expect(titles(view.groups)).toEqual(["inbox", "work"]);
    expect(names(view.groups[1].rows)).toEqual(["parent", "second"]);
    expect(view.groups[1].rows[0].subtasks).toBe(2);
    expect(view.groups[1].collapsible).toBe(true);
    // The heading already names the project.
    expect(view.groups[1].rows[0].project).toBeNull();
  });

  it("splits one project by section, unsectioned tasks first", () => {
    const sections: Section[] = [
      { id: "s2", project_id: "work", name: "Later", section_order: 2 },
      { id: "s1", project_id: "work", name: "Now", section_order: 1 },
    ];
    const data = dataset(
      [
        task({ content: "later", project_id: "work", section_id: "s2" }),
        task({ content: "loose", project_id: "work" }),
        task({ content: "now", project_id: "work", section_id: "s1" }),
        task({ content: "elsewhere", project_id: "home" }),
      ],
      projects,
      sections,
    );
    const view = buildView({ kind: "project", projectId: "work" }, data, null, NONE, NOW);
    expect(titles(view.groups)).toEqual([null, "Now", "Later"]);
    expect(view.total).toBe(3);
    expect(viewTitle({ kind: "project", projectId: "work" }, data)).toBe("work");
  });

  it("explains a project that no longer exists", () => {
    const view = buildView({ kind: "project", projectId: "deleted" }, dataset([task()], projects), null, NONE, NOW);
    expect(view.total).toBe(0);
    expect(view.emptyMessage).toBe("This project is no longer in Todoist");
  });
});

describe("filter view", () => {
  it("shows the filter's tasks in the order given, with their projects", () => {
    const a = task({ content: "a" });
    const b = task({ content: "b" });
    const view = buildView({ kind: "filter", query: "p1" }, dataset([a, b]), [b, a], NONE, NOW);
    expect(names(view.groups[0].rows)).toEqual(["b", "a"]);
    expect(view.groups[0].rows[0].project?.id).toBe("inbox");
    expect(viewTitle({ kind: "filter", query: "p1", name: "Urgent" }, dataset([]))).toBe("Urgent");
    expect(viewTitle({ kind: "filter", query: "p1" }, dataset([]))).toBe("p1");
  });
});

describe("task text and priority", () => {
  it("numbers priorities the way the Todoist apps do", () => {
    expect(priorityLevel({ priority: 4 })).toBe(1);
    expect(priorityLevel({ priority: 1 })).toBe(4);
  });

  it("shows Markdown as plain text without mangling ordinary names", () => {
    expect(plainText("Read [the docs](https://example.com/a) today")).toBe("Read the docs today");
    expect(plainText("**Urgent**: call _now_")).toBe("Urgent: call now");
    expect(plainText("rename my_var_name in `main.rs`")).toBe("rename my_var_name in main.rs");
    expect(plainText("5 * 3 * 2")).toBe("5 * 3 * 2");
  });
});
