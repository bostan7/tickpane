import { describe, expect, it } from "vitest";
import type { Capabilities, DataBundle, DoneEntry, DoneToday, FilterResult, SourceInfo, SourceKind, SyncStatus } from "./backend";
import { doneNote } from "./done";
import {
  addTarget,
  addTargets,
  combinedStatus,
  contributes,
  doneNoteOf,
  emptyLane,
  foldLane,
  laneNotices,
  laneSet,
  laneStatus,
  leadSource,
  mergeData,
  mergeDone,
  mergeFilter,
  scheduleSyncedAt,
  startTarget,
  withBundles,
  withDoneLists,
  type Lane,
} from "./lanes";
import { TODOIST_CAPABILITIES, type SourcesState } from "./source";
import { EMPTY_DATA, type Project, type Task, type TaskData } from "./todoist";

// Monday 9 November 2026, 10:42 in the morning.
const NOW = new Date(2026, 10, 9, 10, 42, 0);
const AT = NOW.getTime();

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
const GOOGLE_CAPS: Capabilities = { ...NOTION_CAPS, projects: true, chooseProjectOnAdd: true, timesOfDay: false, editDescriptions: true, completedToday: false };

const NAMES: Record<SourceKind, string> = {
  todoist: "Todoist",
  notion: "Notion",
  googletasks: "Google Tasks",
  markdown: "Markdown notes",
  microsofttodo: "Microsoft To Do",
};
const CAPS: Record<SourceKind, Capabilities> = {
  todoist: TODOIST_CAPABILITIES,
  notion: NOTION_CAPS,
  googletasks: GOOGLE_CAPS,
  markdown: { ...NOTION_CAPS, projects: true, labels: true, moveTasks: false },
  microsofttodo: { ...GOOGLE_CAPS, completedToday: true },
};
const ALL: SourceKind[] = ["todoist", "notion", "googletasks", "markdown", "microsofttodo"];

function info(kind: SourceKind, shown: SourceKind[], fallback: SourceKind): SourceInfo {
  return {
    kind,
    name: NAMES[kind],
    capabilities: CAPS[kind],
    tokenEntry: `Tickpane: ${NAMES[kind]}`,
    connected: true,
    active: shown.includes(kind),
    isDefault: kind === fallback,
    setup: null,
  };
}

/** The UI state with `shown` shown and `fallback` the default. */
function ui(shown: SourceKind[], fallback: SourceKind = shown[0]): SourcesState {
  const sources = ALL.map((kind) => info(kind, shown, fallback));
  return { source: sources.find((each) => each.kind === fallback)!, sources, shown };
}

let nextId = 1;
function task(fields: Partial<Task> = {}): Task {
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
    due: null,
    labels: [],
    ...fields,
  };
}

function project(id: string, fields: Partial<Project> = {}): Project {
  return { id, name: id, color: "blue", parent_id: null, child_order: 0, inbox_project: false, ...fields };
}

function data(tasks: Task[], projects: Project[] = [], seq?: number): TaskData {
  return { tasks, projects, sections: [], labels: [], filters: [], closing: [], pending: [], seq };
}

function status(fields: Partial<SyncStatus> = {}): SyncStatus {
  return { auth: "ok", phase: "idle", error: null, syncedAt: AT, hasSnapshot: true, setup: null, pending: 0, pendingError: null, ...fields };
}

function lane(source: SourceKind, fields: Partial<Lane> = {}): Lane {
  return { source, data: data([task({ content: `${source} task` })]), status: status({ source }), filter: null, done: null, ...fields };
}

function entry(content: string, completedAt: number, fields: Partial<DoneEntry> = {}): DoneEntry {
  return { key: `${content}@${completedAt}`, id: content, content, projectId: null, completedAt, repeats: false, noRestore: null, ...fields };
}

function doneList(sourceKind: SourceKind, items: DoneEntry[], fields: Partial<DoneToday> = {}): DoneToday {
  return { items, source: "source", problem: null, staleSince: null, ready: true, sourceKind, ...fields };
}

/** Everything in `value` without the `source` tags, to compare with what it was. */
function untagged(value: unknown): unknown {
  return JSON.parse(JSON.stringify(value, (key, each) => (key === "source" ? undefined : each)));
}

describe("one lane is that lane's own, as one source was before", () => {
  it("merges to the lane's data itself, its arrays and objects, only tagged", () => {
    const own = data([task({ content: "Buy milk" }), task({ content: "Call Maria" })], [project("home")], 4);
    const before = untagged(own);
    const tasks = own.tasks;
    const first = own.tasks[0];

    const merged = mergeData([lane("notion", { data: own })]);

    expect(merged).toBe(own);
    expect(merged.tasks).toBe(tasks);
    expect(merged.tasks[0]).toBe(first);
    expect(merged.projects[0].source).toBe("notion");
    expect(merged.tasks.every((each) => each.source === "notion")).toBe(true);
    expect(merged.seq).toBe(4);
    expect(untagged(merged)).toEqual(before);
  });

  it("merges to the lane's data whatever its status, as the one source's data was", () => {
    for (const each of [null, status({ auth: "missing" }), status({ auth: "invalid" }), status({ setup: "Choose a Notion database in Settings." })]) {
      const own = data([task()]);
      expect(mergeData([lane("notion", { data: own, status: each })])).toBe(own);
    }
  });

  it("gives the lane's status, filter answer and done list themselves, and says nothing more", () => {
    const filter: FilterResult = { query: "today", tasks: [task()], error: null };
    const done = doneList("todoist", [entry("Paid rent", AT)], { problem: "Todoist could not be reached.", staleSince: AT - 60_000 });
    for (const each of [status(), status({ phase: "offline" }), status({ auth: "invalid" }), null]) {
      const only = lane("todoist", { status: each, filter, done });
      expect(combinedStatus([only], "todoist")).toBe(each);
      expect(mergeFilter([only])).toBe(filter);
      expect(mergeDone([only])).toBe(done);
      expect(laneNotices([only], ui(["todoist"]).sources, NOW)).toEqual([]);
      expect(doneNoteOf([only], ui(["todoist"]).sources)).toBe(doneNote(done));
      expect(scheduleSyncedAt([only])).toBe(each?.syncedAt ?? null);
    }
    expect(done.items[0].source).toBe("todoist");
    expect(filter.tasks![0].source).toBe("todoist");
  });

  it("has no status, data, done list or targets before anything is known", () => {
    expect(combinedStatus([])).toBeNull();
    expect(mergeData([])).toBe(EMPTY_DATA);
    expect(mergeDone([])).toBeNull();
    expect(mergeFilter([])).toBeNull();
    expect(doneNoteOf([])).toBeNull();
    expect(scheduleSyncedAt([])).toBeNull();
    expect(leadSource([])).toBeNull();
  });
});

describe("folding the events into the lanes", () => {
  const shown: SourceKind[] = ["todoist", "notion"];
  const start = () => laneSet([], shown);

  it("starts one empty lane per shown source, in the shown order", () => {
    const lanes = start();
    expect(lanes.map((each) => each.source)).toEqual(shown);
    expect(lanes.every((each) => each.status === null && each.done === null && each.data.tasks.length === 0)).toBe(true);
    // Each its own empty data, never the shared one, which is never tagged.
    expect(lanes[0].data).not.toBe(EMPTY_DATA);
    expect(lanes[0].data).not.toBe(lanes[1].data);
  });

  it("replaces only the part of the source the event names, and tags it", () => {
    const notion = data([task({ content: "Write report" })], [], 1);
    notion.source = "notion";
    const lanes = foldLane(start(), { event: "tasks-data", payload: notion }, shown);
    expect(lanes[1].data).toBe(notion);
    expect(lanes[1].data.tasks[0].source).toBe("notion");
    expect(lanes[0].data.tasks).toEqual([]);

    const synced = foldLane(lanes, { event: "sync-status", payload: status({ source: "todoist", phase: "syncing" }) }, shown);
    expect(synced[0].status?.phase).toBe("syncing");
    expect(synced[1]).toBe(lanes[1]);
  });

  it("keeps the newer reading in each lane on its own", () => {
    const at = (kind: SourceKind, seq: number) => ({ ...data([task({ content: `${kind} ${seq}` })], [], seq), source: kind });
    let lanes = foldLane(start(), { event: "tasks-data", payload: at("todoist", 8) }, shown);
    // An older large reading of Todoist arrives late: dropped, and nothing changes.
    const late = foldLane(lanes, { event: "tasks-data", payload: at("todoist", 7) }, shown);
    expect(late).toBe(lanes);
    // Notion counts its own readings.
    lanes = foldLane(lanes, { event: "tasks-data", payload: at("notion", 2) }, shown);
    expect(lanes.map((each) => each.data.tasks[0]?.content)).toEqual(["todoist 8", "notion 2"]);
  });

  it("ignores the events of a source that is not shown", () => {
    const lanes = start();
    const other = { ...data([task()]), source: "markdown" as const };
    expect(foldLane(lanes, { event: "tasks-data", payload: other }, shown)).toBe(lanes);
    expect(foldLane(lanes, { event: "sync-status", payload: status({ source: "googletasks" }) }, shown)).toBe(lanes);
    expect(foldLane(lanes, { event: "done-today", payload: doneList("markdown", []) }, shown)).toBe(lanes);
  });

  it("gives an event that names no source to the one source shown, and to none of several", () => {
    const one = laneSet([], ["notion"]);
    const plain = foldLane(one, { event: "sync-status", payload: status({ phase: "offline" }) }, ["notion"]);
    expect(plain[0].status?.phase).toBe("offline");
    const several = start();
    expect(foldLane(several, { event: "sync-status", payload: status() }, shown)).toBe(several);
  });

  it("files a filter answer under its source, and a null one clears every lane's", () => {
    const filter: FilterResult = { query: "p1", tasks: [task()], error: null, source: "todoist" };
    const lanes = foldLane(start(), { event: "filter-result", payload: filter }, shown);
    expect(lanes[0].filter).toBe(filter);
    expect(mergeFilter(lanes)).toBe(filter);
    const cleared = foldLane(lanes, { event: "filter-result", payload: null }, shown);
    expect(cleared.map((each) => each.filter)).toEqual([null, null]);
    expect(mergeFilter(cleared)).toBeNull();
  });

  it("brings the filter answer back from getLanes after a null sent as another source was shown", () => {
    const filter: FilterResult = { query: "p1", tasks: [task()], error: null, source: "todoist" };
    let lanes = foldLane(start(), { event: "filter-result", payload: filter }, shown);
    // Showing Notion makes its lane send a null, which names no source.
    lanes = foldLane(lanes, { event: "filter-result", payload: null }, shown);
    expect(mergeFilter(lanes)).toBeNull();
    // The page then reads the lanes again, and Todoist's lane still has its answer.
    const bundles: DataBundle[] = [
      { source: "todoist", status: status({ source: "todoist" }), data: lanes[0].data, filter },
      { source: "notion", status: status({ source: "notion" }), data: lanes[1].data, filter: null },
    ];
    expect(mergeFilter(withBundles(lanes, bundles, shown))).toBe(filter);
  });

  it("files a done list by the source it was read for, tagging its entries", () => {
    const list = doneList("notion", [entry("Sent invoice", AT)]);
    const lanes = foldLane(start(), { event: "done-today", payload: list }, shown);
    expect(lanes[1].done).toBe(list);
    expect(list.items[0].source).toBe("notion");
  });

  it("keeps what arrives before the shown sources are known, and sorts it out once they are", () => {
    let lanes: readonly Lane[] = [];
    lanes = foldLane(lanes, { event: "sync-status", payload: status({ source: "notion" }) }, []);
    lanes = foldLane(lanes, { event: "sync-status", payload: status({ source: "markdown" }) }, []);
    expect(lanes.map((each) => each.source)).toEqual(["notion", "markdown"]);
    const known = laneSet(lanes, shown);
    expect(known.map((each) => each.source)).toEqual(["todoist", "notion"]);
    expect(known[1]).toBe(lanes[0]);
    expect(laneSet(known, shown)).toBe(known);
  });

  it("reads each source's status for Settings", () => {
    const lanes = foldLane(start(), { event: "sync-status", payload: status({ source: "notion", auth: "invalid" }) }, shown);
    expect(laneStatus(lanes, "notion")?.auth).toBe("invalid");
    expect(laneStatus(lanes, "todoist")).toBeNull();
    expect(laneStatus(lanes, "markdown")).toBeNull();
  });
});

describe("the readings of getLanes and getDoneLists", () => {
  const shown: SourceKind[] = ["todoist", "notion"];
  const bundle = (source: SourceKind, seq: number, fields: Partial<DataBundle> = {}): DataBundle => ({
    source,
    status: status({ source }),
    data: { ...data([task({ content: `${source} ${seq}` })], [], seq), source },
    filter: null,
    ...fields,
  });

  it("fills the lanes in the shown order", () => {
    const lanes = withBundles([], [bundle("notion", 1), bundle("todoist", 1)], shown);
    expect(lanes.map((each) => each.source)).toEqual(shown);
    expect(lanes.map((each) => each.data.tasks[0].content)).toEqual(["todoist 1", "notion 1"]);
    expect(lanes[0].data.tasks[0].source).toBe("todoist");
  });

  it("never puts the reading over what an event brought meanwhile", () => {
    let lanes = foldLane(laneSet([], shown), { event: "sync-status", payload: status({ source: "todoist", phase: "offline" }) }, shown);
    lanes = foldLane(lanes, { event: "tasks-data", payload: { ...data([task({ content: "newer" })], [], 9), source: "notion" } }, shown);
    const read = withBundles(lanes, [bundle("todoist", 3), bundle("notion", 8, { status: status({ source: "notion", phase: "syncing" }) })], shown);
    // Todoist's status came by event; its tasks from the reading. Notion's tasks came by event (newer); its status from the reading.
    expect(read[0].status?.phase).toBe("offline");
    expect(read[0].data.tasks[0].content).toBe("todoist 3");
    expect(read[1].data.tasks[0].content).toBe("newer");
    expect(read[1].status?.phase).toBe("syncing");
  });

  it("reads again after the shown sources change: a new source is added, a hidden one goes", () => {
    const before = withBundles([], [bundle("todoist", 1), bundle("notion", 1)], shown);
    const after = withBundles(before, [bundle("todoist", 1), bundle("markdown", 1)], ["todoist", "markdown"]);
    expect(after.map((each) => each.source)).toEqual(["todoist", "markdown"]);
    expect(after[1].data.tasks[0].content).toBe("markdown 1");
  });

  it("ignores a reading of a source that is not shown", () => {
    const lanes = withBundles([], [bundle("googletasks", 1)], shown);
    expect(lanes.map((each) => each.status)).toEqual([null, null]);
  });

  it("files the done lists, keeping one an event brought meanwhile", () => {
    const heard = doneList("notion", [entry("By event", AT)]);
    const lanes = foldLane(laneSet([], shown), { event: "done-today", payload: heard }, shown);
    const read = withDoneLists(lanes, [doneList("todoist", [entry("Read", AT)]), doneList("notion", [])], shown);
    expect(read[0].done?.items[0].content).toBe("Read");
    expect(read[0].done?.items[0].source).toBe("todoist");
    expect(read[1].done).toBe(heard);
  });
});

describe("merging several sources' tasks", () => {
  it("lists both sources' tasks of the same names, each tagged with its own source, in the shown order", () => {
    const todoist = lane("todoist", { data: data([task({ content: "Buy milk", project_id: "work" })], [project("work", { name: "Work" })]) });
    const notion = lane("notion", { data: data([task({ content: "Buy milk" })]) });
    const merged = mergeData([todoist, notion]);
    expect(merged.tasks.map((each) => [each.content, each.source])).toEqual([
      ["Buy milk", "todoist"],
      ["Buy milk", "notion"],
    ]);
    expect(merged.projects.map((each) => each.source)).toEqual(["todoist"]);
    // The objects themselves, not copies.
    expect(merged.tasks[0]).toBe(todoist.data.tasks[0]);
    expect(merged.source).toBeUndefined();
    expect(merged.seq).toBeUndefined();
  });

  it("takes the tasks of a lane that is offline, and none of one signed out, refused or needing setup", () => {
    const offline = lane("todoist", { status: status({ phase: "offline" }) });
    const lanes = [
      offline,
      lane("notion", { status: status({ auth: "invalid" }) }),
      lane("googletasks", { status: status({ setup: "Sign in to Google in Settings." }) }),
      lane("markdown", { status: status({ auth: "missing" }) }),
      lane("microsofttodo", { status: null }),
    ];
    expect(lanes.map(contributes)).toEqual([true, false, false, false, false]);
    // One lane gives its tasks: its data itself.
    expect(mergeData(lanes)).toBe(offline.data);
  });

  it("is empty when no lane gives its tasks, without tagging the shared empty data", () => {
    const merged = mergeData([lane("todoist", { status: status({ auth: "invalid" }) }), lane("notion", { status: null })]);
    expect(merged).toBe(EMPTY_DATA);
    expect(EMPTY_DATA.source).toBeUndefined();
  });

  it("gives the same merged data while the sources' tasks are the same, so a status alone lays nothing out again", () => {
    const todoist = lane("todoist");
    const notion = lane("notion");
    const first = mergeData([todoist, notion]);
    const again = mergeData([{ ...todoist, status: status({ phase: "syncing" }) }, notion]);
    expect(again).toBe(first);
    const changed = mergeData([todoist, { ...notion, data: data([task()]) }]);
    expect(changed).not.toBe(first);
  });

  it("merges the ticked tasks and the waiting changes of each source", () => {
    const todoist = lane("todoist", { data: { ...data([task({ id: "a" })]), closing: [{ id: "a", undoable: true }] } });
    const notion = lane("notion", { data: { ...data([task({ id: "b" })]), pending: [{ id: "b", kind: "edit", queueId: "q1" }] } });
    const merged = mergeData([todoist, notion]);
    expect(merged.closing).toEqual([{ id: "a", undoable: true, source: "todoist" }]);
    expect(merged.pending).toEqual([{ id: "b", kind: "edit", queueId: "q1", source: "notion" }]);
  });

  it("merges the completions that went through, each with its source, also where two have the same id", () => {
    const todoist = lane("todoist", { data: { ...data([task({ id: "a" })]), closed: [{ id: "a", at: 1 }, { id: "a", at: 2 }] } });
    const notion = lane("notion", { data: { ...data([task({ id: "a" })]), closed: [{ id: "a", at: 3 }] } });
    // A payload without the list, as an older one, adds none.
    const google = lane("googletasks", { data: data([task({ id: "b" })]) });
    expect(mergeData([todoist, notion, google]).closed).toEqual([
      { id: "a", at: 1, source: "todoist" },
      { id: "a", at: 2, source: "todoist" },
      { id: "a", at: 3, source: "notion" },
    ]);
    // One lane: its own, tagged as well.
    expect(mergeData([todoist]).closed?.map((each) => each.source)).toEqual(["todoist", "todoist"]);
  });

  it("keeps to the shown sources when told them", () => {
    const merged = mergeData([lane("todoist"), lane("notion"), lane("markdown")], ["notion", "markdown"]);
    expect(merged.tasks.map((each) => each.source)).toEqual(["notion", "markdown"]);
  });

  it("merges 20,000 tasks fast", () => {
    const many = (source: SourceKind, count: number) =>
      data(Array.from({ length: count }, (_, at) => task({ id: `${source}-${at}`, content: `Task ${at}`, project_id: "p" })), [project("p")]);
    // The best of five, each with data of its own: a busy PC can hold up any one of them.
    const timed = (lanes: () => Lane[]): [TaskData, number] => {
      let merged = EMPTY_DATA;
      let best = Infinity;
      for (let run = 0; run < 5; run++) {
        const fresh = lanes();
        const started = performance.now();
        merged = mergeData(fresh);
        best = Math.min(best, performance.now() - started);
      }
      return [merged, best];
    };
    // One source with 20,000: tagged in place.
    const [one, oneMs] = timed(() => [lane("todoist", { data: many("todoist", 20_000) })]);
    // Two sources with 10,000 each: tagged and joined.
    const [two, twoMs] = timed(() => [lane("todoist", { data: many("todoist", 10_000) }), lane("notion", { data: many("notion", 10_000) })]);
    console.info(`mergeData: 20,000 tasks in one lane ${oneMs.toFixed(2)} ms, in two lanes ${twoMs.toFixed(2)} ms`);
    expect(one.tasks).toHaveLength(20_000);
    expect(two.tasks).toHaveLength(20_000);
    expect(two.tasks[19_999].source).toBe("notion");
    expect(oneMs).toBeLessThan(50);
    expect(twoMs).toBeLessThan(50);
  });
});

describe("one status for several sources", () => {
  it("shows tasks while any source gives them", () => {
    const combined = combinedStatus([lane("todoist", { status: status({ auth: "invalid" }) }), lane("notion")], "todoist")!;
    expect(combined.auth).toBe("ok");
    expect(combined.setup).toBeNull();
    expect(combined.hasSnapshot).toBe(true);
    // The widget as a whole speaks for Notion now, the one that gives tasks.
    expect(combined.source).toBe("notion");
  });

  it("is the default source's status itself when no source is connected and set up: its connect screen", () => {
    const todoist = status({ auth: "invalid", source: "todoist" });
    expect(combinedStatus([lane("todoist", { status: todoist }), lane("notion", { status: status({ auth: "missing" }) })], "todoist")).toBe(todoist);
    expect(leadSource([lane("todoist", { status: todoist }), lane("notion", { status: status({ auth: "missing" }) })], "notion")).toBe("notion");
    // Before the default source has said anything, the widget is still starting.
    expect(combinedStatus([lane("todoist", { status: null }), lane("notion", { status: status({ auth: "missing" }) })], "todoist")).toBeNull();
  });

  it("needs setting up only when every connected source does: the default's, else the first one's", () => {
    const notionSetup = status({ setup: "Choose a Notion database in Settings." });
    const googleSetup = status({ setup: "Sign in to Google in Settings." });
    const lanes = [lane("todoist", { status: status({ auth: "missing" }) }), lane("notion", { status: notionSetup }), lane("googletasks", { status: googleSetup })];
    expect(combinedStatus(lanes, "googletasks")).toBe(googleSetup);
    expect(combinedStatus(lanes, "todoist")).toBe(notionSetup);
    // One set up is enough to show tasks.
    expect(combinedStatus([lane("todoist"), lane("notion", { status: notionSetup })], "notion")?.setup).toBeNull();
  });

  it("syncs while any source syncs, and is offline or in trouble only when every source giving tasks is", () => {
    const of = (...phases: SyncStatus["phase"][]) =>
      combinedStatus(phases.map((phase, at) => lane(ALL[at], { status: status({ phase, error: phase === "idle" ? null : `${NAMES[ALL[at]]} ${phase}` }) })), "todoist");
    expect(of("idle", "syncing")?.phase).toBe("syncing");
    expect(of("offline", "syncing")?.phase).toBe("syncing");
    expect(of("idle", "offline")?.phase).toBe("idle");
    expect(of("idle", "offline")?.error).toBeNull();
    expect(of("offline", "offline")?.phase).toBe("offline");
    expect(of("error", "offline")).toMatchObject({ phase: "offline", error: "Notion offline" });
    expect(of("error", "error")).toMatchObject({ phase: "error", error: "Todoist error" });
    // A signed-out lane does not count: the one giving tasks is offline.
    const lanes = [lane("todoist", { status: status({ auth: "invalid", phase: "idle" }) }), lane("notion", { status: status({ phase: "offline" }) })];
    expect(combinedStatus(lanes, "todoist")?.phase).toBe("offline");
  });

  it("was synced when the oldest source giving tasks was, and has tasks when any of them has", () => {
    const lanes = [lane("todoist", { status: status({ syncedAt: AT - 5000 }) }), lane("notion", { status: status({ syncedAt: AT - 9000 }) })];
    expect(combinedStatus(lanes)?.syncedAt).toBe(AT - 9000);
    // A source still loading for the first time has no tasks yet and no say in it.
    const loading = [lane("todoist", { status: status({ syncedAt: AT - 5000 }) }), lane("notion", { status: status({ syncedAt: null, hasSnapshot: false, phase: "syncing" }) })];
    expect(combinedStatus(loading)).toMatchObject({ syncedAt: AT - 5000, hasSnapshot: true, phase: "syncing" });
    // None has tasks yet.
    const none = [lane("todoist", { status: status({ syncedAt: null, hasSnapshot: false }) }), lane("notion", { status: status({ syncedAt: null, hasSnapshot: false, phase: "offline" }) })];
    expect(combinedStatus(none)).toMatchObject({ syncedAt: null, hasSnapshot: false });
  });

  it("counts every source's waiting changes, and says why the latest one failed", () => {
    const lanes: Lane[] = [
      lane("todoist", { status: status({ pending: 2, pendingError: "Could not reach Todoist." }), heard: { status: 5 } }),
      lane("notion", { status: status({ auth: "invalid", pending: 1, pendingError: "Notion turned it down." }), heard: { status: 3 } }),
      lane("markdown", { status: status({ pending: 0 }), heard: { status: 7 } }),
    ];
    expect(combinedStatus(lanes)).toMatchObject({ pending: 3, pendingError: "Could not reach Todoist." });
    // From an older payload without counts.
    expect(combinedStatus([lane("todoist", { status: status({ pending: undefined }) }), lane("notion", { status: status({ pending: undefined }) })])?.pending).toBeUndefined();
  });
});

describe("a line for each source in trouble", () => {
  const sources = ui(["todoist", "notion", "googletasks", "markdown", "microsofttodo"], "todoist").sources;
  const time = () => "10:42";
  const notices = (lanes: Lane[]) => laneNotices(lanes, sources, NOW, time);
  const healthy = lane("todoist");

  it("says nothing while every source is well, or has not said how it is", () => {
    expect(notices([healthy, lane("notion"), lane("markdown", { status: null })])).toEqual([]);
  });

  it("names an offline source and when it was last updated", () => {
    expect(notices([healthy, lane("notion", { status: status({ phase: "offline", error: "Could not reach Notion: no connection." }) })])).toEqual([
      { source: "notion", text: "Notion is offline · last updated 10:42", settings: false, detail: "Could not reach Notion: no connection." },
    ]);
    const yesterday = AT - 24 * 60 * 60 * 1000;
    expect(notices([healthy, lane("notion", { status: status({ phase: "offline", syncedAt: yesterday }) })])[0].text).toBe("Notion is offline · last updated yesterday 10:42");
    expect(notices([healthy, lane("notion", { status: status({ phase: "offline", syncedAt: null, hasSnapshot: false }) })])[0].text).toBe("Notion could not be reached yet");
  });

  it("gives a sync problem in its own sentence, with the source's name when the sentence lacks it", () => {
    const own = notices([healthy, lane("notion", { status: status({ phase: "error", error: "Notion refused the request." }) })])[0];
    expect(own).toMatchObject({ text: "Notion refused the request.", settings: false });
    expect(notices([healthy, lane("notion", { status: status({ phase: "error", error: "Invalid request." }) })])[0].text).toBe("Notion: Invalid request.");
    expect(notices([healthy, lane("notion", { status: status({ phase: "error", error: null }) })])[0].text).toBe("Notion has a sync problem");
  });

  it("sends a source that needs setting up, signing in or a new token to Settings", () => {
    const lines = notices([
      healthy,
      lane("notion", { status: status({ setup: "Choose a Notion database in Settings." }) }),
      lane("googletasks", { status: status({ auth: "invalid" }) }),
      lane("markdown", { status: status({ auth: "invalid" }) }),
      lane("microsofttodo", { status: status({ auth: "invalid" }) }),
    ]);
    expect(lines.map((each) => [each.text, each.settings])).toEqual([
      ["Notion needs setting up in Settings.", true],
      ["Google signed Tickpane out of Google Tasks. Sign in again in Settings.", true],
      ["Tickpane cannot read the folder of Markdown notes. Choose it again in Settings.", true],
      ["Microsoft signed Tickpane out of Microsoft To Do. Sign in again in Settings.", true],
    ]);
    expect(lines[0].detail).toBe("Choose a Notion database in Settings.");
    expect(notices([lane("todoist", { status: status({ auth: "invalid" }) }), lane("notion")])[0]).toMatchObject({
      text: "Todoist turned down the saved token. Reconnect it in Settings.",
      settings: true,
    });
    expect(notices([healthy, lane("notion", { status: status({ auth: "missing" }) })])[0].text).toBe("Notion is not connected. Connect it in Settings.");
  });

  it("leaves out the source whose screen the widget shows when no source gives tasks", () => {
    const lines = notices([lane("todoist", { status: status({ auth: "invalid" }) }), lane("notion", { status: status({ setup: "Choose a Notion database in Settings." }) })]);
    // The setup screen is Notion's (the one connected source); Todoist's line stays.
    expect(lines.map((each) => each.source)).toEqual(["todoist"]);
  });
});

describe("what was done today, from several sources", () => {
  const sources = ui(["todoist", "notion", "googletasks"]).sources;

  it("lists every source's completions newest first, each tagged", () => {
    const merged = mergeDone(
      [
        lane("todoist", { done: doneList("todoist", [entry("Paid rent", AT - 1000), entry("Called Maria", AT - 9000)]) }),
        lane("notion", { done: doneList("notion", [entry("Sent invoice", AT - 5000)]) }),
      ],
      sources,
    )!;
    expect(merged.items.map((each) => [each.content, each.source])).toEqual([
      ["Paid rent", "todoist"],
      ["Sent invoice", "notion"],
      ["Called Maria", "todoist"],
    ]);
    expect(merged).toMatchObject({ source: "source", problem: null, staleSince: null, ready: true });
    expect(merged.sourceKind).toBeUndefined();
  });

  it("is ready only once every source that has such a list has its own ready", () => {
    const waiting = [lane("todoist", { done: doneList("todoist", []) }), lane("notion", { done: doneList("notion", [], { ready: false }) })];
    expect(mergeDone(waiting, sources)?.ready).toBe(false);
    expect(mergeDone([lane("todoist", { done: doneList("todoist", []) }), lane("notion")], sources)?.ready).toBe(false);
    // Google Tasks has no list of its own here, and is not waited for.
    expect(mergeDone([lane("todoist", { done: doneList("todoist", []) }), lane("googletasks")], sources)?.ready).toBe(true);
    // Nor is a source that is signed out, whose completions are left out.
    const signedOut = lane("notion", { status: status({ auth: "invalid" }), done: doneList("notion", [entry("Old", AT)], { ready: false }) });
    const merged = mergeDone([lane("todoist", { done: doneList("todoist", []) }), signedOut], sources)!;
    expect(merged.ready).toBe(true);
    expect(merged.items).toEqual([]);
    // Nothing to show while no source has sent its list.
    expect(mergeDone([lane("todoist"), lane("notion")], sources)).toBeNull();
  });

  it("is the service's own list only when every one is, and names each source's problem", () => {
    const merged = mergeDone(
      [
        lane("todoist", { done: doneList("todoist", [], { problem: "Todoist could not be reached.", staleSince: AT - 60_000 }) }),
        lane("notion", { done: doneList("notion", [], { source: "widget", problem: "Notion did not answer.", staleSince: AT - 30_000 }) }),
      ],
      sources,
    )!;
    expect(merged).toMatchObject({
      source: "widget",
      problem: "Todoist: Todoist could not be reached. Notion: Notion did not answer.",
      staleSince: AT - 60_000,
    });
  });

  it("says each source's note after its name", () => {
    const lanes = [
      lane("todoist", { done: doneList("todoist", []) }),
      lane("notion", { done: doneList("notion", [], { source: "widget", problem: "Notion did not answer." }) }),
      lane("markdown", { done: doneList("markdown", [], { problem: null, staleSince: AT - 60_000 }) }),
    ];
    expect(doneNoteOf(lanes, ui(["todoist", "notion", "markdown"]).sources, () => "10:41")).toBe(
      "Notion: Only the tasks completed in this widget are listed. Notion did not answer. Markdown notes: As of 10:41.",
    );
    expect(doneNoteOf([lane("todoist", { done: doneList("todoist", []) }), lane("notion", { done: doneList("notion", []) })], sources)).toBeNull();
  });
});

describe("where a new task goes", () => {
  const shown: SourceKind[] = ["todoist", "notion", "googletasks", "markdown"];
  const state = ui(shown, "notion");
  const lanes = [
    lane("todoist", { data: data([], [project("work", { name: "Work" })]) }),
    lane("notion"),
    lane("googletasks", { status: status({ setup: "Sign in to Google in Settings." }) }),
    lane("markdown", { status: status({ auth: "invalid" }), data: data([], [project("md-notes.md")]) }),
  ];

  it("offers the shown sources that are connected and set up, in the usual order", () => {
    expect(addTargets(state, lanes).map((each) => each.kind)).toEqual(["todoist", "notion"]);
    expect(addTargets(state, lanes)[0].name).toBe("Todoist");
  });

  it("starts with the viewed project's source, else the default, else the first that can take it", () => {
    expect(startTarget(state, lanes, { kind: "project", projectId: "work" })).toBe("todoist");
    expect(startTarget(state, lanes, { kind: "today" })).toBe("notion");
    // A project of a source that cannot take a task now: the default.
    expect(startTarget(state, lanes, { kind: "project", projectId: "md-notes.md" })).toBe("notion");
    expect(startTarget(ui(shown, "googletasks"), lanes, { kind: "today" })).toBe("todoist");
    expect(startTarget(state, [lane("todoist", { status: status({ auth: "invalid" }) })], { kind: "today" })).toBeNull();
  });

  it("keeps the source picked while a task can go there", () => {
    expect(addTarget(state, lanes, { kind: "today" }, "todoist")).toBe("todoist");
    expect(addTarget(state, lanes, { kind: "today" }, "googletasks")).toBe("notion");
    expect(addTarget(state, lanes, { kind: "today" }, null)).toBe("notion");
  });

  it("has one target with one source, as there always was", () => {
    const one = ui(["todoist"]);
    expect(addTargets(one, [lane("todoist")]).map((each) => each.kind)).toEqual(["todoist"]);
    expect(addTarget(one, [lane("todoist")], { kind: "today" }, null)).toBe("todoist");
  });
});

describe("the sync time the reminders are sent with", () => {
  it("is the oldest of the sources the tasks were taken from", () => {
    const lanes = [lane("todoist", { status: status({ syncedAt: AT - 1000 }) }), lane("notion", { status: status({ syncedAt: AT - 4000 }) })];
    expect(scheduleSyncedAt(lanes)).toBe(AT - 4000);
  });

  it("leaves out the sources that give no tasks, and is null while one that does has not synced", () => {
    const signedOut = lane("notion", { status: status({ auth: "invalid", syncedAt: AT - 99_000 }) });
    const loading = lane("markdown", { status: status({ hasSnapshot: false, syncedAt: null }) });
    expect(scheduleSyncedAt([lane("todoist"), signedOut, loading])).toBe(AT);
    expect(scheduleSyncedAt([lane("todoist"), lane("notion", { status: status({ syncedAt: null }) })])).toBeNull();
    expect(scheduleSyncedAt([signedOut, emptyLane("todoist")])).toBeNull();
  });
});
