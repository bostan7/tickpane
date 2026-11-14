import { describe, expect, it } from "vitest";
import type { FocusState, FocusTimer } from "./backend";
import {
  FOCUS_PRESETS,
  clock,
  focusFromTask,
  focusTaskOf,
  lengthProblem,
  parseMinutes,
  presetsFor,
  progress,
  remainingMs,
  timerLabel,
} from "./focus";
import type { Task, TaskData } from "./todoist";

const MIN = 60_000;

function task(id: string, fields: Partial<Task> = {}): Task {
  return { id, content: "Task", description: "", project_id: "inbox", section_id: null, parent_id: null, child_order: 0, day_order: 0, priority: 1, due: null, labels: [], ...fields };
}

const data = (tasks: Task[], closing: TaskData["closing"] = []): TaskData => ({
  tasks,
  projects: [{ id: "inbox", name: "Inbox", color: "blue", parent_id: null, child_order: 0, inbox_project: true }],
  sections: [],
  labels: [],
  filters: [],
  closing,
});

const state = (part: Partial<FocusState> = {}): FocusState => ({ task: null, timer: null, workMinutes: 25, breakMinutes: 5, ...part });

const running = (endsAt: number, part: Partial<FocusTimer> = {}): FocusTimer => ({ phase: "work", endsAt, remaining: null, length: 25 * MIN, workMinutes: 25, breakMinutes: 5, ...part });
const paused = (remaining: number, part: Partial<FocusTimer> = {}): FocusTimer => ({ phase: "work", endsAt: null, remaining, length: 25 * MIN, workMinutes: 25, breakMinutes: 5, ...part });

describe("focusTaskOf", () => {
  const pinned = (source: "todoist" | "notion" | "googletasks" = "todoist") => state({ task: { source, id: "a", title: "A" } });

  it("finds the focus task in the snapshot of its own source", () => {
    const list = data([task("a", { content: "Alpha" }), task("b")]);
    expect(focusTaskOf(pinned(), list, "todoist")?.content).toBe("Alpha");
  });

  it("is null for no focus task, another source, or a task not in the snapshot", () => {
    const list = data([task("a")]);
    expect(focusTaskOf(null, list, "todoist")).toBeNull();
    expect(focusTaskOf(state(), list, "todoist")).toBeNull();
    expect(focusTaskOf(pinned("notion"), list, "todoist")).toBeNull();
    expect(focusTaskOf(pinned(), data([task("b")]), "todoist")).toBeNull();
  });

  it("is null while the task is being completed, or under a one-off task that is", () => {
    expect(focusTaskOf(pinned(), data([task("a")], [{ id: "a", undoable: true }]), "todoist")).toBeNull();
    expect(focusTaskOf(pinned(), data([task("p"), task("a", { parent_id: "p" })], [{ id: "p", undoable: true }]), "todoist")).toBeNull();
    // A repeating parent only moves on, so its subtask stays.
    const repeating = task("p", { due: { date: "2026-11-09", string: "every day", is_recurring: true } });
    expect(focusTaskOf(pinned(), data([repeating, task("a", { parent_id: "p" })], [{ id: "p", undoable: true }]), "todoist")?.id).toBe("a");
  });
});

describe("remainingMs and progress", () => {
  it("counts down from the end while running, never below zero", () => {
    expect(remainingMs(running(10_000), 4_000)).toBe(6_000);
    expect(remainingMs(running(10_000), 10_000)).toBe(0);
    expect(remainingMs(running(10_000), 99_000)).toBe(0);
  });

  it("holds the time left while paused, whatever the clock says", () => {
    expect(remainingMs(paused(7 * MIN), 0)).toBe(7 * MIN);
    expect(remainingMs(paused(7 * MIN), 10 ** 12)).toBe(7 * MIN);
    expect(remainingMs(paused(-5), 0)).toBe(0);
  });

  it("measures how much of the phase has gone", () => {
    const timer = running(25 * MIN);
    expect(progress(timer, 0)).toBe(0);
    expect(progress(timer, 5 * MIN)).toBeCloseTo(0.2);
    expect(progress(timer, 25 * MIN)).toBe(1);
    expect(progress(timer, 40 * MIN)).toBe(1);
    expect(progress(timer, -10 * MIN)).toBe(0);
    expect(progress(paused(5 * MIN), 0)).toBeCloseTo(0.8);
    expect(progress(running(10, { length: 0 }), 0)).toBe(1);
  });
});

describe("clock", () => {
  it("shows minutes and seconds, and hours from sixty minutes", () => {
    expect(clock(25 * MIN)).toBe("25:00");
    expect(clock(4 * MIN + 5_000)).toBe("4:05");
    expect(clock(62 * MIN)).toBe("1:02:00");
    expect(clock(180 * MIN)).toBe("3:00:00");
    expect(clock(59 * MIN + 59_000)).toBe("59:59");
    expect(clock(60 * MIN)).toBe("1:00:00");
    expect(clock(0)).toBe("0:00");
    expect(clock(-500)).toBe("0:00");
  });

  it("rounds a started second up", () => {
    expect(clock(1)).toBe("0:01");
    expect(clock(1_000)).toBe("0:01");
    expect(clock(1_001)).toBe("0:02");
    expect(clock(25 * MIN - 1)).toBe("25:00");
    expect(clock(59_001)).toBe("1:00");
  });
});

describe("timerLabel", () => {
  it("says the phase and the time left", () => {
    expect(timerLabel(running(18 * MIN + 42_000), 0)).toBe("Focus 18:42");
    expect(timerLabel(running(4 * MIN + 12_000, { phase: "break" }), 0)).toBe("Break 4:12");
  });

  it("says paused, for either phase", () => {
    expect(timerLabel(paused(18 * MIN + 42_000), 0)).toBe("Paused 18:42");
    expect(timerLabel(paused(3 * MIN, { phase: "break" }), 0)).toBe("Paused 3:00");
  });
});

describe("parseMinutes", () => {
  it("reads whole minutes, empty as null, and the rest as unclear", () => {
    expect(parseMinutes("")).toBeNull();
    expect(parseMinutes("   ")).toBeNull();
    expect(parseMinutes("25")).toBe(25);
    expect(parseMinutes(" 0 ")).toBe(0);
    expect(parseMinutes("25 min")).toBe(25);
    expect(parseMinutes("45m")).toBe(45);
    for (const bad of ["abc", "2.5", "-5", "1:30", "25 hours", "12345"]) expect(parseMinutes(bad)).toBeUndefined();
  });
});

describe("lengthProblem", () => {
  it("accepts focus 1 to 180 and break 0 to 60", () => {
    expect(lengthProblem(25, 5)).toBeNull();
    expect(lengthProblem(1, 0)).toBeNull();
    expect(lengthProblem(180, 60)).toBeNull();
  });

  it("gives the backend's sentence for anything else", () => {
    const sentence = "A focus time is 1 to 180 minutes and a break 0 to 60.";
    expect(lengthProblem(0, 5)).toBe(sentence);
    expect(lengthProblem(181, 5)).toBe(sentence);
    expect(lengthProblem(25, 61)).toBe(sentence);
    expect(lengthProblem(25, -1)).toBe(sentence);
    expect(lengthProblem(2.5, 5)).toBe(sentence);
    expect(lengthProblem(25, Number.NaN)).toBe(sentence);
  });
});

describe("presetsFor", () => {
  it("lists the lengths last used first, then the presets", () => {
    expect(FOCUS_PRESETS).toEqual([
      { work: 25, break: 5 },
      { work: 50, break: 10 },
    ]);
    expect(presetsFor(state({ workMinutes: 90, breakMinutes: 15 }))).toEqual([
      { work: 90, break: 15 },
      { work: 25, break: 5 },
      { work: 50, break: 10 },
    ]);
  });

  it("does not repeat a length, and puts a preset last used first", () => {
    expect(presetsFor(state())).toEqual(FOCUS_PRESETS);
    expect(presetsFor(state({ workMinutes: 50, breakMinutes: 10 }))).toEqual([
      { work: 50, break: 10 },
      { work: 25, break: 5 },
    ]);
    // Same focus time with another break is a different choice.
    expect(presetsFor(state({ workMinutes: 25, breakMinutes: 0 })).map((each) => each.break)).toEqual([0, 5, 10]);
  });
});

describe("focusFromTask", () => {
  it("pins the task with its source and its name as plain text", () => {
    expect(focusFromTask(task("9", { content: "**Write** [report](https://example.com)" }), "notion")).toEqual({ source: "notion", id: "9", title: "Write report" });
  });
});
