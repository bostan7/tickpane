// With several sources shown, every row, item and change names its own
// source, so that each action reaches the right one; with one source shown,
// the calls and the objects are those there always were.

import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn(async (..._args: unknown[]): Promise<unknown> => undefined));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import {
  addTask,
  completeTask,
  discardPending,
  getDoneLists,
  getLabels,
  getLanes,
  getProjects,
  openTask,
  restoreTask,
  setShownSources,
  taskDescription,
  updateTask,
  type DoneEntry,
  type DoneHistory,
  type DoneToday,
  type FocusState,
  type PendingItem,
  type SourceKind,
} from "./backend";
import { doneRows } from "./done";
import { draftOf, editFor, moveAllTo, rescheduleEdit } from "./edits";
import { focusFromTask, focusTaskOf } from "./focus";
import { historyRows } from "./history";
import { undoMoveEdit } from "./moves";
import { markFor, pendingRows } from "./pending";
import type { Task, TaskData } from "./todoist";

const NOW = new Date(2026, 10, 9, 21, 0, 0);
const TODAY = "2026-11-09";

function task(id: string, fields: Partial<Task> = {}): Task {
  return { id, content: `Task ${id}`, description: "", project_id: null, section_id: null, parent_id: null, child_order: 0, day_order: 0, priority: 1, due: null, labels: [], ...fields };
}

const data = (tasks: Task[], closing: TaskData["closing"] = []): TaskData => ({ tasks, projects: [], sections: [], labels: [], filters: [], closing });

describe("the commands send `source` only when given", () => {
  beforeEach(() => invoke.mockClear());

  it("are the calls there always were without a source", async () => {
    await completeTask("1");
    await taskDescription("2");
    await openTask("3");
    await restoreTask("k");
    await discardPending("q");
    await addTask("Buy milk", null, null);
    await getProjects();
    await getLabels();
    expect(invoke.mock.calls).toEqual([
      ["complete_task", { id: "1" }],
      ["task_description", { id: "2" }],
      ["open_task", { id: "3" }],
      ["restore_task", { key: "k" }],
      ["discard_pending", { id: "q" }],
      ["add_task", { text: "Buy milk", due: null, projectId: null }],
      ["get_projects"],
      ["get_labels"],
    ]);
  });

  it("route to the source given", async () => {
    await completeTask("1", "notion");
    await taskDescription("2", "notion");
    await openTask("3", "markdown");
    await restoreTask("k", "todoist");
    await discardPending("q", "googletasks");
    await addTask("Buy milk", null, "list-1", { priority: 4 }, "googletasks");
    await getProjects("googletasks");
    await getLabels("notion");
    await updateTask({ id: "9", source: "microsofttodo", content: "New" });
    expect(invoke.mock.calls).toEqual([
      ["complete_task", { id: "1", source: "notion" }],
      ["task_description", { id: "2", source: "notion" }],
      ["open_task", { id: "3", source: "markdown" }],
      ["restore_task", { key: "k", source: "todoist" }],
      ["discard_pending", { id: "q", source: "googletasks" }],
      ["add_task", { text: "Buy milk", due: null, projectId: "list-1", priority: 4, source: "googletasks" }],
      ["get_projects", { source: "googletasks" }],
      ["get_labels", { source: "notion" }],
      ["update_task", { edit: { id: "9", source: "microsofttodo", content: "New" } }],
    ]);
  });

  it("read the lanes, the done lists and change the shown sources", async () => {
    invoke.mockResolvedValueOnce([]);
    await getLanes();
    await setShownSources(["todoist", "notion"], "notion");
    expect(invoke.mock.calls).toEqual([["get_lanes"], ["set_shown_sources", { kinds: ["todoist", "notion"], defaultSource: "notion" }]]);
    const lists: DoneToday[] = [{ items: [], source: "source", problem: null, staleSince: null, ready: true, sourceKind: "notion" }];
    invoke.mockResolvedValueOnce(lists);
    expect(await getDoneLists()).toBe(lists);
  });
});

describe("every change names the task's source", () => {
  it("carries it in a reschedule, a move of many, the editor's change and the Undo of a move", () => {
    const notion = task("n1", { source: "notion", due: { date: "2026-11-08", string: "", is_recurring: false } });
    expect(rescheduleEdit(notion, TODAY)).toEqual({ id: "n1", source: "notion", due: { date: TODAY } });
    expect(rescheduleEdit(notion, null)).toEqual({ id: "n1", source: "notion", due: null });
    expect(moveAllTo([notion, task("t1", { source: "todoist", due: { date: "2026-11-01", string: "", is_recurring: false } })], TODAY).map((each) => each.source)).toEqual(["notion", "todoist"]);
    expect(undoMoveEdit(notion)).toEqual({ id: "n1", source: "notion", due: { date: "2026-11-08" } });
    expect(undoMoveEdit(task("x", { source: "markdown" }))).toEqual({ id: "x", source: "markdown", due: null });
    const draft = { ...draftOf(notion), content: "Renamed" };
    expect(editFor(notion, draft, TODAY)).toEqual({ id: "n1", source: "notion", content: "Renamed" });
  });

  it("sends nothing when only the id and the source would go", () => {
    const notion = task("n1", { source: "notion" });
    expect(editFor(notion, draftOf(notion), TODAY)).toBeNull();
    expect(rescheduleEdit(notion, null)).toBeNull();
  });

  it("leaves the source out for a task that does not say, as before", () => {
    expect(rescheduleEdit(task("1"), TODAY)).toEqual({ id: "1", due: { date: TODAY } });
    expect(undoMoveEdit(task("1"))).toEqual({ id: "1", due: null });
  });
});

describe("the focus task is the same id in the same source", () => {
  const state = (source: SourceKind, id: string): FocusState => ({
    task: { source, id, title: "Pinned" },
    timer: null,
    workMinutes: 25,
    breakMinutes: 5,
  });

  it("finds the pinned task among the shown sources' tasks only in its own source", () => {
    const tasks = data([task("same", { source: "todoist", content: "Todoist's" }), task("same", { source: "notion", content: "Notion's" })]);
    expect(focusTaskOf(state("notion", "same"), tasks, ["todoist", "notion"])?.content).toBe("Notion's");
    expect(focusTaskOf(state("todoist", "same"), tasks, ["todoist", "notion"])?.content).toBe("Todoist's");
    // Its source is not shown: no focus task.
    expect(focusTaskOf(state("markdown", "same"), tasks, ["todoist", "notion"])).toBeNull();
    // As before, with the source in use.
    expect(focusTaskOf(state("notion", "same"), tasks, "notion")?.content).toBe("Notion's");
    expect(focusTaskOf(state("notion", "same"), tasks, "todoist")).toBeNull();
  });

  it("pins a task in its own source", () => {
    expect(focusFromTask(task("n1", { source: "notion" }), "todoist")).toEqual({ source: "notion", id: "n1", title: "Task n1" });
    expect(focusFromTask(task("n1", { source: "notion" }))).toEqual({ source: "notion", id: "n1", title: "Task n1" });
  });
});

describe("rows and items name their own source", () => {
  it("gives each completion its source, for Restore and its mark", () => {
    const entry = (id: string, source?: DoneEntry["source"]): DoneEntry => ({ key: id, id, content: id, projectId: null, completedAt: NOW.getTime() - 1000, repeats: false, noRestore: null, source });
    const list: DoneToday = { items: [entry("a", "notion"), entry("b")], source: "source", problem: null, staleSince: null, ready: true, sourceKind: "todoist" };
    expect(doneRows(list, NOW).map((each) => each.source)).toEqual(["notion", "todoist"]);
    expect(doneRows({ ...list, sourceKind: undefined, items: [entry("c")] }, NOW)[0].source).toBeNull();
  });

  it("names each waiting change's own source in its row", () => {
    const item = (id: string, source: PendingItem["source"], over: Partial<PendingItem> = {}): PendingItem => ({
      id,
      kind: "add",
      label: `Add “${id}”`,
      taskId: null,
      madeAt: 10,
      attempts: 1,
      lastError: "offline",
      uncertain: true,
      source,
      ...over,
    });
    const names = (source: PendingItem["source"] | null) => (source === "notion" ? "Notion" : source === "todoist" ? "Todoist" : "Tickpane");
    const rows = pendingRows([item("b", "notion", { madeAt: 20 }), item("a", "todoist")], names, (at) => `t${at}`);
    expect(rows.map((each) => [each.id, each.source, each.sourceName, each.when])).toEqual([
      ["a", "todoist", "Todoist", "Waiting since t10 · could not reach Todoist"],
      ["b", "notion", "Notion", "Waiting since t20 · could not reach Notion"],
    ]);
    expect(rows[1].question).toBe("It may have reached Notion already. Discard it here anyway?");
    // One name for one source, as before.
    expect(pendingRows([item("a", undefined)], "Todoist", (at) => `t${at}`)[0]).toMatchObject({ sourceName: "Todoist", source: null });
  });

  it("finds a task's waiting mark in its own source", () => {
    const marks = [
      { id: "same", kind: "edit" as const, queueId: "q1", source: "todoist" as const },
      { id: "same", kind: "close" as const, queueId: "q2", source: "notion" as const },
    ];
    expect(markFor(marks, "same", "notion")?.queueId).toBe("q2");
    expect(markFor(marks, "same")?.queueId).toBe("q1");
    expect(markFor(marks, "same", "markdown")).toBeNull();
  });

  it("names an earlier day's completion's project when its source is shown", () => {
    const history: DoneHistory = {
      entries: [
        { source: "todoist", key: "a", id: "a", content: "A", projectId: "work", completedAt: new Date(2026, 10, 8, 10).getTime() },
        { source: "notion", key: "b", id: "b", content: "B", projectId: "home", completedAt: new Date(2026, 10, 8, 9).getTime() },
        { source: "markdown", key: "c", id: "c", content: "C", projectId: "md-x.md", completedAt: new Date(2026, 10, 8, 8).getTime() },
      ],
      counts: [],
    };
    const rows = historyRows(history, "2026-11-08", ["todoist", "notion"]);
    expect(rows.map((each) => [each.source, each.projectId])).toEqual([
      ["todoist", "work"],
      ["notion", "home"],
      ["markdown", null],
    ]);
    expect(historyRows(history, "2026-11-08", "notion").map((each) => each.projectId)).toEqual([null, "home", null]);
  });
});
