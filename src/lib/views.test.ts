import { describe, expect, it } from "vitest";
import { addDays, dayOf, daysBetween, formatDay, formatTime, parseDue } from "./dates";
import type { CalendarEvent } from "./backend";
import { EMPTY_DATA, isCompletable, isNewerData, plainText, priorityLevel, storedPriority, type Project, type Section, type Task, type TaskData } from "./todoist";

describe("readings of the tasks that arrive out of order", () => {
  it("keeps the newer one on show, and takes any when one has no number", () => {
    const at = (seq?: number): TaskData => ({ ...EMPTY_DATA, seq });
    // The old folder's large reading arrives after the new folder's small one.
    expect(isNewerData(at(8), at(7))).toBe(false);
    expect(isNewerData(at(7), at(8))).toBe(true);
    expect(isNewerData(at(8), at(8))).toBe(true);
    // An older program, or the empty start, has no number.
    expect(isNewerData(EMPTY_DATA, at(1))).toBe(true);
    expect(isNewerData(at(5), at())).toBe(true);
  });
});
import {
  addedSummary,
  buildView,
  closeFailure,
  countLabel,
  dueCounts,
  hasDescription,
  hiddenIds,
  moveFailure,
  overdueCount,
  placeTask,
  projectTree,
  SEARCH_LIMIT,
  searchTasks,
  showsToday,
  subtaskRows,
  timedTasks,
  undoSummary,
  viewTitle,
  type SearchFields,
} from "./views";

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
  return { tasks, projects, sections, labels: [], filters: [], closing: [] };
}

/** The same data with some tasks ticked off; `sent` ones are past their Undo window. */
function ticking(data: TaskData, waiting: Task[], sent: Task[] = []): TaskData {
  const closing = [...waiting.map((each) => ({ id: each.id, undoable: true })), ...sent.map((each) => ({ id: each.id, undoable: false }))];
  return { ...data, closing };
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

describe("tasks being completed", () => {
  it("leave every view at once, whether or not Todoist has been told", () => {
    const waiting = task({ content: "ticked", on: TODAY });
    const sent = task({ content: "sent", on: TODAY });
    const data = dataset([waiting, sent, task({ content: "kept", on: TODAY })]);
    const ticked = ticking(data, [waiting], [sent]);
    for (const view of [{ kind: "today" }, { kind: "upcoming" }, { kind: "projects" }, { kind: "project", projectId: "inbox" }] as const) {
      expect(names(buildView(view, ticked, null, NONE, NOW).groups.flatMap((each) => each.rows)), view.kind).toEqual(["kept"]);
    }
    // Undo puts the task back in the list.
    expect(buildView({ kind: "today" }, data, null, NONE, NOW).total).toBe(3);
  });

  it("take their subtasks along, at any depth", () => {
    const parent = task({ content: "parent", on: TODAY });
    const child = task({ content: "child", on: TODAY, parent_id: parent.id });
    const grandchild = task({ content: "grandchild", on: TODAY, parent_id: child.id });
    const data = ticking(dataset([grandchild, child, parent, task({ content: "other", on: TODAY })]), [parent]);
    expect([...hiddenIds(data)].sort()).toEqual([parent.id, child.id, grandchild.id].sort());
    expect(names(buildView({ kind: "today" }, data, null, NONE, NOW).groups[0].rows)).toEqual(["other"]);
  });

  it("leave the subtasks of a repeating task, which only moves to its next date", () => {
    const parent = task({ content: "weekly review", due: { date: TODAY, string: "every week", is_recurring: true } });
    const child = task({ content: "step", on: TODAY, parent_id: parent.id });
    const data = ticking(dataset([parent, child]), [parent]);
    expect(names(buildView({ kind: "today" }, data, null, NONE, NOW).groups[0].rows)).toEqual(["step"]);
  });

  it("stop counting as open subtasks", () => {
    const parent = task({ content: "parent" });
    const done = task({ content: "done", parent_id: parent.id });
    const data = dataset([parent, done, task({ content: "open", parent_id: parent.id })]);
    expect(buildView({ kind: "projects" }, data, null, NONE, NOW).groups[0].rows[0].subtasks).toBe(2);
    expect(buildView({ kind: "projects" }, ticking(data, [done]), null, NONE, NOW).groups[0].rows[0].subtasks).toBe(1);
  });

  it("leave a filter's results too", () => {
    const a = task({ content: "a" });
    const b = task({ content: "b" });
    const view = buildView({ kind: "filter", query: "p1" }, ticking(dataset([a, b]), [a]), [a, b], NONE, NOW);
    expect(names(view.groups[0].rows)).toEqual(["b"]);
  });

  it("word the Undo bar", () => {
    const one = task({ content: "Call **Maria**" });
    const two = task({ content: "Buy milk" });
    const data = dataset([one, two]);
    expect(undoSummary(data)).toBeNull();
    expect(undoSummary(ticking(data, [one]))).toBe("Completed “Call Maria”");
    expect(undoSummary(ticking(data, [one, two]))).toBe("2 tasks completed");
    // Nothing to undo once Todoist has been told.
    expect(undoSummary(ticking(data, [], [one]))).toBeNull();
    expect(undoSummary(ticking(data, [two], [one]))).toBe("Completed “Buy milk”");
  });

  it("say why a task came back", () => {
    expect(closeFailure(["Call **Maria**"], "Todoist could not be reached.")).toBe("Could not complete “Call Maria”. Todoist could not be reached.");
    expect(closeFailure(["a", "b"], "Item not found.")).toBe("Could not complete 2 tasks. Item not found.");
    expect(closeFailure([""], "Item not found.")).toBe("Could not complete the task. Item not found.");
  });
});

describe("filter view after a change made here", () => {
  it("shows each task as the snapshot has it, in the filter's order", () => {
    const stale = task({ content: "old name", priority: 1 });
    const renamed = { ...stale, content: "new name", priority: 4 };
    const other = task({ content: "other" });
    const view = buildView({ kind: "filter", query: "p1" }, dataset([other, renamed]), [stale, other], NONE, NOW);
    expect(names(view.groups[0].rows)).toEqual(["new name", "other"]);
    expect(view.groups[0].rows[0].task.priority).toBe(4);
  });

  it("still shows a task the filter knows and the snapshot does not yet", () => {
    const fresh = task({ content: "just added elsewhere" });
    const view = buildView({ kind: "filter", query: "p1" }, dataset([]), [fresh], NONE, NOW);
    expect(names(view.groups[0].rows)).toEqual(["just added elsewhere"]);
  });
});

describe("quick add confirmation", () => {
  const projects = [project("inbox", { inbox_project: true, name: "Inbox" }), project("personal", { name: "Personal" })];

  it("says what Todoist made of the text", () => {
    const tomorrow = addDays(TODAY, 1);
    const added = task({ content: "Call dentist", project_id: "personal", priority: 4, labels: ["phone"], on: `${tomorrow}T09:00:00` });
    const time = formatTime(new Date(2026, 10, 10, 9, 0).getTime());
    expect(addedSummary(added, dataset([added], projects), NOW)).toBe(`Added to Personal · Tomorrow ${time} · P1 · @phone`);
  });

  it("stays short for a plain task, and when Todoist does not describe it", () => {
    expect(addedSummary(task({ content: "Buy milk" }), dataset([], projects), NOW)).toBe("Added to Inbox");
    expect(addedSummary(task({ project_id: "unknown" }), dataset([], projects), NOW)).toBe("Added");
    expect(addedSummary(null, dataset([], projects), NOW)).toBe("Added");
  });
});

describe("task text and priority", () => {
  it("numbers priorities the way the Todoist apps do", () => {
    expect(priorityLevel({ priority: 4 })).toBe(1);
    expect(priorityLevel({ priority: 1 })).toBe(4);
    expect(storedPriority(1)).toBe(4);
    expect(storedPriority(4)).toBe(1);
  });

  it("knows the tasks Todoist does not let you complete", () => {
    expect(isCompletable({ content: "Buy milk" })).toBe(true);
    expect(isCompletable({ content: "* Groceries" })).toBe(false);
    // An asterisk that is Markdown, not the marker.
    expect(isCompletable({ content: "*urgent* call" })).toBe(true);
  });

  it("shows Markdown as plain text without mangling ordinary names", () => {
    expect(plainText("Read [the docs](https://example.com/a) today")).toBe("Read the docs today");
    expect(plainText("**Urgent**: call _now_")).toBe("Urgent: call now");
    expect(plainText("rename my_var_name in `main.rs`")).toBe("rename my_var_name in main.rs");
    expect(plainText("5 * 3 * 2")).toBe("5 * 3 * 2");
  });
});

describe("what is due, for the tray tooltip and the folded widget", () => {
  const data = dataset([
    task({ content: "today", on: TODAY }),
    task({ content: "today, time passed", on: `${TODAY}T09:00:00` }),
    task({ content: "old", on: addDays(TODAY, -3) }),
    task({ content: "yesterday late", on: `${addDays(TODAY, -1)}T23:00:00` }),
    task({ content: "tomorrow", on: addDays(TODAY, 1) }),
    task({ content: "undated" }),
    task({ content: "in an archived project", on: TODAY, project_id: "gone" }),
  ]);

  it("counts exactly what the Today view lists", () => {
    const counts = dueCounts(data, NOW);
    expect(counts).toEqual({ today: 2, overdue: 2 });
    const view = buildView({ kind: "today" }, data, null, NONE, NOW);
    expect(view.groups.map((each) => each.count)).toEqual([counts.overdue, counts.today]);
    expect(overdueCount(view)).toBe(2);
  });

  it("leaves out a task that has just been ticked off", () => {
    const [first, , old] = data.tasks;
    expect(dueCounts(ticking(data, [first], [old]), NOW)).toEqual({ today: 1, overdue: 1 });
  });

  it("moves on with the clock", () => {
    // The next morning, yesterday's tasks have become overdue.
    const nextDay = new Date(2026, 10, 10, 8, 0, 0);
    expect(dueCounts(data, nextDay)).toEqual({ today: 1, overdue: 4 });
    expect(dueCounts(dataset([]), NOW)).toEqual({ today: 0, overdue: 0 });
  });

  it("knows which views list overdue tasks apart", () => {
    expect(overdueCount(buildView({ kind: "upcoming" }, data, null, NONE, NOW))).toBe(2);
    // A project view marks them in place; it has no overdue list.
    expect(overdueCount(buildView({ kind: "projects" }, data, null, NONE, NOW))).toBe(0);
    expect(overdueCount(buildView({ kind: "today" }, dataset([task({ on: TODAY })]), null, NONE, NOW))).toBe(0);
  });

  it("words a number of tasks", () => {
    expect(countLabel(0)).toBe("No tasks");
    expect(countLabel(1)).toBe("1 task");
    expect(countLabel(12)).toBe("12 tasks");
  });
});

describe("moving several tasks at once", () => {
  const refused = (name: string) => ({ name, reason: "Item not found." });

  it("says nothing when all of them moved", () => {
    expect(moveFailure([], 5)).toBe("");
  });

  it("names the tasks that were not moved", () => {
    expect(moveFailure([refused("Renew passport")], 5)).toBe("Could not move “Renew passport”. Item not found.");
    expect(moveFailure([refused("Renew passport"), refused("Reply to **Maria**")], 5)).toBe(
      "Could not move “Renew passport” and “Reply to Maria”. Item not found.",
    );
    expect(moveFailure([refused("A"), refused("B"), refused("C")], 5)).toBe("Could not move “A”, “B” and “C”. Item not found.");
  });

  it("stops listing after three and counts the rest", () => {
    const five = ["A", "B", "C", "D", "E"].map(refused);
    expect(moveFailure(five, 9)).toBe("Could not move “A”, “B”, “C” and 2 more. Item not found.");
  });

  it("says so plainly when none of them moved", () => {
    const offline = [{ name: "A", reason: "Todoist could not be reached." }, { name: "B", reason: "Todoist could not be reached." }];
    expect(moveFailure(offline, 2)).toBe("No tasks were moved. Todoist could not be reached.");
  });

  it("counts the tasks it cannot name", () => {
    const gone = [{ name: "", reason: "It is no longer in Todoist." }];
    expect(moveFailure(gone, 4)).toBe("Could not move 1 task. It is no longer in Todoist.");
    expect(moveFailure([...gone, ...gone], 4)).toBe("Could not move 2 tasks. It is no longer in Todoist.");
  });
});

describe("an opened task's subtasks", () => {
  const depths = (rows: { task: Task; depth: number }[]) => rows.map((each) => `${each.depth}:${each.task.content}`);

  it("lists every level, each subtask right after its parent, in Todoist's order", () => {
    const parent = task({ content: "Launch" });
    const second = task({ content: "Book photographer", parent_id: parent.id, child_order: 2 });
    const first = task({ content: "Draft announcement", parent_id: parent.id, child_order: 1 });
    const deeper = task({ content: "Ask for a quote", parent_id: second.id, child_order: 1 });
    const elsewhere = task({ content: "Someone else's" });
    const data = dataset([deeper, second, parent, first, elsewhere]);
    expect(depths(subtaskRows(data, parent.id, NOW))).toEqual(["0:Draft announcement", "0:Book photographer", "1:Ask for a quote"]);
    expect(subtaskRows(data, elsewhere.id, NOW)).toEqual([]);
  });

  it("says when each is due, the way the lists do", () => {
    const parent = task({ content: "Launch" });
    const soon = task({ content: "Draft", parent_id: parent.id, on: addDays(TODAY, 1) });
    const rows = subtaskRows(dataset([parent, soon]), parent.id, NOW);
    expect(rows[0].due?.text).toBe("Tomorrow");
    expect(rows[0].due?.overdue).toBe(false);
  });

  it("leaves out a ticked subtask and, under a one-off one, what goes with it", () => {
    const parent = task({ content: "Launch" });
    const ticked = task({ content: "Ticked", parent_id: parent.id, child_order: 1 });
    const under = task({ content: "Under the ticked one", parent_id: ticked.id });
    const kept = task({ content: "Kept", parent_id: parent.id, child_order: 2 });
    const data = ticking(dataset([parent, ticked, under, kept]), [ticked]);
    expect(depths(subtaskRows(data, parent.id, NOW))).toEqual(["0:Kept"]);
  });

  it("does not go round in circles over bad data", () => {
    const a = task({ id: "loop-a", content: "A", parent_id: "loop-b" });
    const b = task({ id: "loop-b", content: "B", parent_id: "loop-a" });
    expect(depths(subtaskRows(dataset([a, b]), "loop-a", NOW))).toEqual(["0:B"]);
  });

  it("tells a task with something to read from one without", () => {
    expect(hasDescription(task({ description: "Bring two photos." }))).toBe(true);
    expect(hasDescription(task({ description: "  \n " }))).toBe(false);
    expect(hasDescription(task())).toBe(false);
  });
});

describe("calendar events in the views", () => {
  let eventId = 1;
  const none = { date: null, dateTime: null, timeZone: null };

  /** A timed event on a local day, given as an instant so that the PC's zone does not matter. */
  function timed(title: string, day: string, hour: number, hours = 1): CalendarEvent {
    const [y, m, d] = day.split("-").map(Number);
    return {
      key: `c|${eventId++}`,
      provider: "google",
      editable: false,
      calendarId: "c",
      calendarName: "Personal",
      color: null,
      title,
      start: { ...none, dateTime: new Date(y, m - 1, d, hour).toISOString() },
      end: { ...none, dateTime: new Date(y, m - 1, d, hour + hours).toISOString() },
      allDay: false,
      location: null,
      description: null,
      recurring: false,
      tentative: false,
      hasLink: false,
    };
  }

  function allDay(title: string, from: string, to: string): CalendarEvent {
    return { ...timed(title, from, 0), start: { ...none, date: from }, end: { ...none, date: to }, allDay: true };
  }

  const eventTitles = (group: { events: { title: string }[] }) => group.events.map((each) => each.title);

  it("every group has an events list, empty unless events are given", () => {
    const view = buildView({ kind: "today" }, dataset([task({ on: TODAY })]), null, NONE, NOW);
    expect(view.groups[0].events).toEqual([]);
    expect(buildView({ kind: "upcoming" }, dataset([task({ on: TODAY }), task()]), null, NONE, NOW).groups.every((each) => each.events.length === 0)).toBe(true);
  });

  it("the today group holds today's events, and exists with no task due today", () => {
    const events = [timed("Lunch", TODAY, 13), allDay("Holiday", TODAY, addDays(TODAY, 1)), timed("Tomorrow", addDays(TODAY, 1), 9)];
    const view = buildView({ kind: "today" }, dataset([]), null, NONE, NOW, {}, events);
    expect(view.groups).toHaveLength(1);
    expect(view.groups[0].id).toBe("today");
    expect(view.groups[0].title).toBeNull();
    expect(eventTitles(view.groups[0])).toEqual(["Holiday", "Lunch"]);
    expect(view.groups[0].rows).toEqual([]);
  });

  it("the today group keeps its heading rule: a title only when overdue tasks come above it", () => {
    const events = [timed("Lunch", TODAY, 13)];
    const plain = buildView({ kind: "today" }, dataset([task({ on: TODAY })]), null, NONE, NOW, {}, events);
    expect(titles(plain.groups)).toEqual([null]);
    expect(eventTitles(plain.groups[0])).toEqual(["Lunch"]);
    const overdue = buildView({ kind: "today" }, dataset([task({ on: addDays(TODAY, -1) })]), null, NONE, NOW, {}, events);
    expect(titles(overdue.groups)).toEqual(["Overdue", "Today"]);
    expect(overdue.groups[0].events).toEqual([]);
    expect(eventTitles(overdue.groups[1])).toEqual(["Lunch"]);
  });

  it("upcoming gives each of the 7 days its events, and a day with only events gets a group", () => {
    const events = [
      timed("Today thing", TODAY, 15),
      timed("Wednesday", addDays(TODAY, 2), 9),
      allDay("Trip", addDays(TODAY, 3), addDays(TODAY, 5)),
      timed("Too far", addDays(TODAY, 7), 9),
      timed("Yesterday", addDays(TODAY, -1), 9),
    ];
    const data = dataset([task({ content: "on day 2", on: addDays(TODAY, 2) })]);
    const view = buildView({ kind: "upcoming" }, data, null, NONE, NOW, {}, events);
    expect(view.groups.map((each) => each.id)).toEqual([
      "day:" + TODAY,
      "day:" + addDays(TODAY, 2),
      "day:" + addDays(TODAY, 3),
      "day:" + addDays(TODAY, 4),
    ]);
    expect(view.groups.map(eventTitles)).toEqual([["Today thing"], ["Wednesday"], ["Trip"], ["Trip"]]);
    expect(view.groups[1].count).toBe(1);
    expect(view.groups[0].count).toBe(0);
  });

  it("no events in Overdue, No date, projects, a project or a filter", () => {
    const events = [timed("Lunch", TODAY, 13), allDay("Holiday", TODAY, addDays(TODAY, 1))];
    const data = dataset([task({ content: "old", on: addDays(TODAY, -2) }), task({ content: "undated" })]);
    const upcoming = buildView({ kind: "upcoming" }, data, null, NONE, NOW, {}, events);
    for (const id of ["overdue", "undated"]) expect(upcoming.groups.find((each) => each.id === id)?.events).toEqual([]);
    const filter = Array.from(data.tasks);
    for (const view of [{ kind: "projects" }, { kind: "project", projectId: "inbox" }, { kind: "filter", query: "x" }] as const) {
      const built = buildView(view, data, filter, NONE, NOW, {}, events);
      expect(built.groups.length).toBeGreaterThan(0);
      for (const each of built.groups) expect(each.events).toEqual([]);
    }
    expect(buildView({ kind: "projects" }, data, null, NONE, NOW, { projects: false }, events).groups.every((each) => each.events.length === 0)).toBe(true);
  });

  it("events are never counted: not in totals, counts, overdue, labels or reminders", () => {
    const events = [timed("Lunch", TODAY, 13), timed("Call", TODAY, 16), allDay("Holiday", TODAY, addDays(TODAY, 1))];
    const data = dataset([task({ content: "old", on: addDays(TODAY, -1) }), task({ content: "due", on: TODAY })]);
    const without = buildView({ kind: "today" }, data, null, NONE, NOW);
    const withEvents = buildView({ kind: "today" }, data, null, NONE, NOW, {}, events);
    expect(withEvents.total).toBe(without.total);
    expect(withEvents.total).toBe(2);
    expect(withEvents.groups.map((each) => each.count)).toEqual(without.groups.map((each) => each.count));
    expect(overdueCount(withEvents)).toBe(overdueCount(without));
    expect(countLabel(withEvents.total)).toBe("2 tasks");
    expect(dueCounts(data, NOW)).toEqual({ today: 1, overdue: 1 });
    expect(timedTasks(data, NOW)).toEqual([]);

    // With no tasks at all the total is still zero while the events show.
    const empty = buildView({ kind: "today" }, dataset([]), null, NONE, NOW, {}, events);
    expect(empty.total).toBe(0);
    expect(countLabel(empty.total)).toBe("No tasks");
    expect(empty.groups[0].events).toHaveLength(3);
    expect(buildView({ kind: "upcoming" }, dataset([]), null, NONE, NOW, {}, events).total).toBe(0);
  });
});

describe("the Timeline", () => {
  const day = { kind: "day" } as const;
  const today = { kind: "today" } as const;

  it("gets exactly the Today model: groups, counts, drop days, empty message", () => {
    const cases: TaskData[] = [
      dataset([]),
      dataset([task({ content: "due", on: TODAY })]),
      dataset([task({ content: "old", on: addDays(TODAY, -2) }), task({ content: "due", on: TODAY }), task({ content: "later", on: addDays(TODAY, 3) }), task({ content: "undated" })]),
    ];
    for (const data of cases) {
      expect(buildView(day, data, null, NONE, NOW)).toEqual(buildView(today, data, null, NONE, NOW));
    }
    expect(buildView(day, dataset([]), null, NONE, NOW).emptyMessage).toBe("Nothing due today");
  });

  it("gets Today's events too", () => {
    const [y, m, d] = TODAY.split("-").map(Number);
    const none = { date: null, dateTime: null, timeZone: null };
    const lunch: CalendarEvent = {
      key: "c|lunch",
      provider: "google",
      editable: false,
      calendarId: "c",
      calendarName: "Personal",
      color: null,
      title: "Lunch",
      start: { ...none, dateTime: new Date(y, m - 1, d, 13).toISOString() },
      end: { ...none, dateTime: new Date(y, m - 1, d, 14).toISOString() },
      allDay: false,
      location: null,
      description: null,
      recurring: false,
      tentative: false,
      hasLink: false,
    };
    const data = dataset([task({ on: TODAY })]);
    const built = buildView(day, data, null, NONE, NOW, {}, [lunch]);
    expect(built).toEqual(buildView(today, data, null, NONE, NOW, {}, [lunch]));
    expect(built.groups[0].events.map((each) => each.title)).toEqual(["Lunch"]);
  });

  it("is called Timeline, and counts as a view of today", () => {
    expect(viewTitle(day, dataset([]))).toBe("Timeline");
    expect(viewTitle(day, dataset([]), { projects: false })).toBe("Timeline");
    expect(showsToday(day)).toBe(true);
    expect(showsToday(today)).toBe(true);
    for (const other of [{ kind: "upcoming" }, { kind: "projects" }, { kind: "project", projectId: "inbox" }, { kind: "filter", query: "x" }] as const) {
      expect(showsToday(other)).toBe(false);
    }
  });

  it("places a task as Today does, and keeps it on the Timeline", () => {
    const due = task({ content: "Due", on: TODAY });
    const old = task({ content: "Old", on: addDays(TODAY, -1) });
    const data = dataset([due, old]);
    expect(placeTask(due.id, data, [day, { kind: "upcoming" }], NONE, NOW)).toEqual({ view: day, rowId: due.id, expand: null });
    expect(placeTask(old.id, data, [day], NONE, NOW)).toEqual({ view: day, rowId: old.id, expand: null });
  });
});

describe("drop days and allDays", () => {
  const tomorrow = addDays(TODAY, 1);

  it("gives the Today group today and every other group no drop day", () => {
    const data = dataset([task({ on: "2026-11-01" }), task({ on: TODAY })]);
    const groups = buildView({ kind: "today" }, data, null, NONE, NOW).groups;
    expect(groups.map((each) => [each.id, each.dropDay])).toEqual([
      ["overdue", null],
      ["today", TODAY],
    ]);
    for (const view of [{ kind: "projects" }, { kind: "project", projectId: "inbox" }] as const) {
      for (const each of buildView(view, data, null, NONE, NOW).groups) expect(each.dropDay).toBeNull();
    }
    for (const each of buildView({ kind: "filter", query: "x" }, data, [data.tasks[0]], NONE, NOW).groups) expect(each.dropDay).toBeNull();
  });

  it("gives each Upcoming day its day and No date none", () => {
    const data = dataset([task({ on: "2026-11-01" }), task({ on: tomorrow }), task()]);
    const groups = buildView({ kind: "upcoming" }, data, null, NONE, NOW).groups;
    expect(groups.map((each) => [each.id, each.dropDay])).toEqual([
      ["overdue", null],
      [`day:${tomorrow}`, tomorrow],
      ["undated", "none"],
    ]);
  });

  it("lists all seven days and an empty No date group with allDays, as targets", () => {
    const data = dataset([task({ on: tomorrow })]);
    const view = buildView({ kind: "upcoming" }, data, null, NONE, NOW, { allDays: true });
    expect(view.groups.map((each) => each.id)).toEqual([...Array.from({ length: 7 }, (_, offset) => `day:${addDays(TODAY, offset)}`), "undated"]);
    const empty = view.groups.find((each) => each.id === `day:${TODAY}`)!;
    expect(empty.count).toBe(0);
    expect(empty.rows).toEqual([]);
    expect(empty.dropDay).toBe(TODAY);
    const undated = view.groups.at(-1)!;
    expect([undated.count, undated.dropDay]).toEqual([0, "none"]);
    expect(view.total).toBe(1);
    // Without allDays only the day with a task is listed.
    expect(buildView({ kind: "upcoming" }, data, null, NONE, NOW).groups.map((each) => each.id)).toEqual([`day:${tomorrow}`]);
  });
});

describe("searchTasks", () => {
  const all: SearchFields = { descriptions: true, projects: true, labels: true };
  const search = (data: TaskData, query: string, fields: SearchFields = all, options = {}) => searchTasks(data, query, NOW, options, fields);
  const names = (data: TaskData, query: string, fields: SearchFields = all) => search(data, query, fields).rows.map((each) => each.task.content);

  it("finds nothing for an empty query", () => {
    expect(search(dataset([task({ content: "Anything" })]), "   ")).toEqual({ rows: [], total: 0 });
  });

  it("ignores case and accents and marks the original letters", () => {
    const data = dataset([task({ content: "Mergi la școală" }), task({ content: "ŞCOALĂ nouă" }), task({ content: "Alt lucru" })]);
    const found = search(data, "scoala");
    expect(found.total).toBe(2);
    const first = found.rows.find((each) => each.task.content === "Mergi la școală")!;
    expect(first.match.name).toEqual([{ start: 9, end: 15 }]);
    expect(names(data, "ȘCOALA NOUA")).toEqual(["ŞCOALĂ nouă"]);
  });

  it("needs every word, found in any field", () => {
    const data = dataset(
      [task({ content: "Pay rent", description: "for the flat", labels: ["home"] }), task({ content: "Pay bills", description: "electricity" })],
      [project("inbox", { name: "Personal", inbox_project: true })],
    );
    expect(names(data, "pay flat home personal")).toEqual(["Pay rent"]);
    expect(names(data, "pay nowhere")).toEqual([]);
    expect(names(data, "pay").sort()).toEqual(["Pay bills", "Pay rent"]);
  });

  it("leaves out tasks being completed and tasks of archived projects", () => {
    const done = task({ content: "Report done" });
    const archived = task({ content: "Report archived", project_id: "gone" });
    const open = task({ content: "Report open" });
    const data = ticking(dataset([done, archived, open]), [done]);
    expect(names(data, "report")).toEqual(["Report open"]);
  });

  it("finds subtasks, with the plain name of the task they are under", () => {
    const parent = task({ content: "**Trip** to Brașov" });
    const child = task({ content: "Book hotel", parent_id: parent.id });
    const found = search(dataset([parent, child]), "hotel");
    expect(found.rows).toHaveLength(1);
    expect(found.rows[0].task).toBe(child);
    expect(found.rows[0].parent).toBe("Trip to Brașov");
    expect(search(dataset([parent, child]), "trip").rows[0].parent).toBeNull();
  });

  it("matches the plain name of a task written in Markdown", () => {
    const data = dataset([task({ content: "[Docs](https://example.com/hidden) review" })]);
    expect(names(data, "docs")).toHaveLength(1);
    expect(names(data, "hidden")).toHaveLength(0);
    expect(search(data, "docs").rows[0].match.name).toEqual([{ start: 0, end: 4 }]);
  });

  it("gives a snippet only for a description match, with shifted marks", () => {
    const long = `${"intro ".repeat(40)}the tax form is due\n\n  soon ${"outro ".repeat(40)}`;
    const data = dataset([task({ content: "Taxes", description: long }), task({ content: "Form", description: "short" })]);
    const found = search(data, "tax form");
    expect(found.rows).toHaveLength(1);
    const piece = found.rows[0].snippet!;
    expect(piece.text.startsWith("…")).toBe(true);
    expect(piece.text).toContain("the tax form is due soon");
    expect(piece.marks.map((mark) => piece.text.slice(mark.start, mark.end))).toEqual(["tax", "form"]);
    // A match in the name only has no snippet.
    expect(search(data, "taxes").rows[0].snippet).toBeNull();
  });

  it("reads a description written in Markdown as the opened task shows it", () => {
    const data = dataset([task({ content: "Launch", description: "Send the **press kit**, see [the brief](https://example.com/secret-plan).\n- call the printer" })]);
    const piece = search(data, "press kit").rows[0].snippet!;
    expect(piece.text).toBe("Send the press kit, see the brief. • call the printer");
    expect(piece.marks.map((mark) => piece.text.slice(mark.start, mark.end))).toEqual(["press", "kit"]);
    // A Markdown link is searched by its text, not by where it leads.
    expect(names(data, "brief")).toEqual(["Launch"]);
    expect(names(data, "secret")).toEqual([]);
  });

  it("does not search descriptions unless asked to", () => {
    const data = dataset([task({ content: "Taxes", description: "the secret word" })]);
    expect(names(data, "secret")).toEqual(["Taxes"]);
    expect(names(data, "secret", { ...all, descriptions: false })).toEqual([]);
    expect(search(data, "taxes secret", { ...all, descriptions: false }).total).toBe(0);
    expect(search(data, "taxes", { ...all, descriptions: false }).rows[0].snippet).toBeNull();
  });

  it("searches project names and labels only where the source has them", () => {
    const data = dataset([task({ content: "Plain", labels: ["urgent"] })], [project("inbox", { name: "Casa", inbox_project: true })]);
    expect(names(data, "casa")).toEqual(["Plain"]);
    expect(names(data, "casa", { ...all, projects: false })).toEqual([]);
    expect(names(data, "urgent")).toEqual(["Plain"]);
    expect(names(data, "urgent", { ...all, labels: false })).toEqual([]);
  });

  it("builds rows as the lists do, with the due chip and project", () => {
    const data = dataset([task({ content: "Pay", on: TODAY })], [project("inbox", { name: "Home", inbox_project: true })]);
    const row = search(data, "pay").rows[0];
    expect(row.due?.text).toBe("Today");
    expect(row.project?.name).toBe("Home");
    expect(row.subtasks).toBe(0);
    expect(search(data, "pay", all, { projects: false }).rows[0].project).toBeNull();
  });

  it("orders by score, then due date, then list order", () => {
    const data = dataset([
      task({ content: "xreport", on: "2026-11-10" }),
      task({ content: "Report late", on: "2026-11-20" }),
      task({ content: "Report soon", on: "2026-11-11" }),
      task({ content: "Report undated", child_order: 5 }),
      task({ content: "Report undated first", child_order: 2 }),
      task({ content: "Other", description: "report" }),
    ]);
    expect(names(data, "report")).toEqual(["Report soon", "Report late", "Report undated first", "Report undated", "xreport", "Other"]);
  });

  it("lists at most SEARCH_LIMIT and counts them all", () => {
    expect(SEARCH_LIMIT).toBe(50);
    const many = Array.from({ length: 70 }, (_, index) => task({ content: `Item ${index}`, child_order: index }));
    const found = search(dataset(many), "item");
    expect(found.rows).toHaveLength(50);
    expect(found.total).toBe(70);
    expect(found.rows[0].task.content).toBe("Item 0");
  });
});

describe("placeTask", () => {
  const today = { kind: "today" } as const;
  const upcoming = { kind: "upcoming" } as const;
  const projects = { kind: "projects" } as const;
  const filter = { kind: "filter", query: "x" } as const;
  const place = (id: string, data: TaskData, candidates: Parameters<typeof placeTask>[2], collapsed: ReadonlySet<string> = NONE, tasks: Task[] | null = null) =>
    placeTask(id, data, candidates, collapsed, NOW, {}, tasks);

  it("keeps the current view when it lists the task, else takes the next that does", () => {
    const here = task({ content: "Due today", on: TODAY });
    const there = task({ content: "Other" });
    const data = dataset([here, there]);
    expect(place(here.id, data, [today, upcoming, projects])).toEqual({ view: today, rowId: here.id, expand: null });
    // Upcoming lists an undated task in No date, which is folded by default only when the page folds it.
    expect(place(there.id, data, [today, upcoming, projects])).toEqual({ view: upcoming, rowId: there.id, expand: null });
  });

  it("prefers a view that lists the task in a group that is not folded", () => {
    const undated = task({ content: "Undated" });
    const data = dataset([undated]);
    expect(place(undated.id, data, [upcoming, projects], new Set(["undated"]))).toEqual({ view: projects, rowId: undated.id, expand: null });
  });

  it("names the folded group to unfold when only a folded group lists the task", () => {
    const undated = task({ content: "Undated" });
    const data = dataset([undated]);
    expect(place(undated.id, data, [upcoming], new Set(["undated"]))).toEqual({ view: upcoming, rowId: undated.id, expand: "undated" });
    expect(place(undated.id, data, [upcoming])).toEqual({ view: upcoming, rowId: undated.id, expand: null });
  });

  it("takes a view that lists the task itself over an earlier one that lists only its parent", () => {
    const parent = task({ content: "Parent", on: TODAY });
    const child = task({ content: "Child" });
    child.parent_id = parent.id;
    const data = dataset([parent, child]);
    // Today lists only the parent, so the child is listed nowhere there but is under a listed task.
    expect(place(child.id, data, [today])).toEqual({ view: today, rowId: parent.id, expand: null });
    // Upcoming lists the undated child itself, which beats Today's listing of its parent.
    expect(place(child.id, data, [today, upcoming])).toEqual({ view: upcoming, rowId: child.id, expand: null });
    // The filter view lists the child itself.
    expect(place(child.id, data, [today, filter], NONE, [child])).toEqual({ view: filter, rowId: child.id, expand: null });
  });

  it("falls back to the nearest listed task above a subtask that no view lists", () => {
    const top = task({ content: "Top", on: TODAY });
    const middle = task({ content: "Middle", parent_id: top.id });
    const leaf = task({ content: "Leaf", parent_id: middle.id });
    const data = dataset([top, middle, leaf]);
    expect(place(leaf.id, data, [today])).toEqual({ view: today, rowId: top.id, expand: null });
    // The filter view lists the middle task but not the top one: that is nearer.
    expect(place(leaf.id, data, [filter], NONE, [middle])?.rowId).toBe(middle.id);
  });

  it("is null when no view lists the task or anything above it", () => {
    const closing = task({ content: "Being completed" });
    const data = ticking(dataset([closing, task({ on: TODAY })]), [closing]);
    expect(place(closing.id, data, [today, upcoming, projects])).toBeNull();
    expect(place("missing", data, [today])).toBeNull();
    const dated = task({ on: TODAY });
    expect(place(dated.id, dataset([dated]), [{ kind: "project", projectId: "other" }])).toBeNull();
  });

  it("is not fooled by a loop in the parents", () => {
    const a = task({ content: "A" });
    const b = task({ content: "B", parent_id: a.id });
    a.parent_id = b.id;
    expect(place(a.id, dataset([a, b]), [filter])).toBeNull();
  });
});
