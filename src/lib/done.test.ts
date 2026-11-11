import { describe, expect, it } from "vitest";
import type { DoneEntry, DoneToday } from "./backend";
import { formatTime } from "./dates";
import { doneLabel, doneNote, doneRows } from "./done";

// Monday 9 November 2026, 9 in the evening, in whatever zone the tests run in.
const NOW = new Date(2026, 10, 9, 21, 0, 0);

function entry(id: string, completedAt: Date, fields: Partial<DoneEntry> = {}): DoneEntry {
  return { key: `${id}@${completedAt.getTime()}`, id, content: `Task ${id}`, projectId: "home", completedAt: completedAt.getTime(), repeats: false, noRestore: null, ...fields };
}

function list(items: DoneEntry[], fields: Partial<DoneToday> = {}): DoneToday {
  return { items, source: "todoist", problem: null, staleSince: null, ready: true, ...fields };
}

describe("done today", () => {
  it("keeps what was completed on the PC's today, newest first", () => {
    const rows = doneRows(
      list([
        entry("morning", new Date(2026, 10, 9, 8, 15)),
        entry("lastNight", new Date(2026, 10, 8, 23, 59)),
        entry("evening", new Date(2026, 10, 9, 20, 30)),
        entry("midnight", new Date(2026, 10, 9, 0, 0)),
      ]),
      NOW,
    );
    expect(rows.map((row) => row.id)).toEqual(["evening", "morning", "midnight"]);
    expect(rows[0].time).toBe(formatTime(new Date(2026, 10, 9, 20, 30).getTime()));
  });

  it("shows names as plain text and says which can be restored", () => {
    const [row] = doneRows(list([entry("a", new Date(2026, 10, 9, 9, 0), { content: "Call **Maria**", repeats: true, noRestore: "Restore it in Todoist." })]), NOW);
    expect(row).toMatchObject({ name: "Call Maria", repeats: true, noRestore: "Restore it in Todoist.", projectId: "home" });
  });

  it("starts again at midnight", () => {
    const done = list([entry("late", new Date(2026, 10, 9, 23, 50))]);
    expect(doneRows(done, new Date(2026, 10, 9, 23, 55))).toHaveLength(1);
    expect(doneRows(done, new Date(2026, 10, 10, 0, 5))).toHaveLength(0);
  });

  it("has nothing before the backend has said anything", () => {
    expect(doneRows(null, NOW)).toEqual([]);
    expect(doneNote(null)).toBeNull();
  });

  it("is counted the way the footer says it", () => {
    expect(doneLabel(1)).toBe("1 done today");
    expect(doneLabel(12)).toBe("12 done today");
  });

  it("says where the list comes from when it is not simply Todoist's", () => {
    expect(doneNote(list([]))).toBeNull();
    const refused = list([], { source: "widget", problem: "Todoist did not give its list of completed tasks (Forbidden, 403)." });
    expect(doneNote(refused)).toBe("Only the tasks completed in this widget are listed. Todoist did not give its list of completed tasks (Forbidden, 403).");
    const stale = list([], { problem: "Todoist could not be reached.", staleSince: 1 });
    expect(doneNote(stale, () => "14:05")).toBe("As of 14:05. Todoist could not be reached.");
  });
});
