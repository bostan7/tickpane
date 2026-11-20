import { describe, expect, it, vi } from "vitest";

// The PC's zone for these tests: Romania. Hoisted, so that it is set before dates.ts builds its time formats.
vi.hoisted(() => {
  (globalThis as unknown as { process: { env: Record<string, string> } }).process.env.TZ = "Europe/Bucharest";
});

import type { DoneHistory, HistoryEntry } from "./backend";
import { formatTime } from "./dates";
import {
  barShare,
  dayCounts,
  doneHeading,
  doneStreak,
  doneWeek,
  historyRows,
  nothingDone,
  showsWeekButton,
  streakLabel,
  weekDayTitle,
  weekHasDone,
  weekTop,
} from "./history";

// Thursday 12 November 2026.
const TODAY = "2026-11-12";
const at = (d: number, h: number, min = 0, m = 11) => new Date(2026, m - 1, d, h, min).getTime();

let nextId = 1;
function entry(completedAt: number, fields: Partial<HistoryEntry> = {}): HistoryEntry {
  const id = String(nextId++);
  return { source: "todoist", key: `${id}@${completedAt}`, id, content: `Task ${id}`, projectId: "home", completedAt, ...fields };
}

/** A history with the entries in the order the backend keeps them, newest first. */
function history(entries: HistoryEntry[], counts: DoneHistory["counts"] = []): DoneHistory {
  return { entries: [...entries].sort((a, b) => b.completedAt - a.completedAt), counts };
}

describe("counts by day", () => {
  it("counts each entry on the PC's day it was completed on, and adds the older days' counts", () => {
    const counts = dayCounts(history([entry(at(12, 0, 5)), entry(at(11, 23, 59)), entry(at(11, 8)), entry(at(10, 12))], [{ day: "2026-10-01", count: 4 }, { day: "2026-10-02", count: 0 }]));
    expect(Object.fromEntries(counts)).toEqual({ "2026-11-12": 1, "2026-11-11": 2, "2026-11-10": 1, "2026-10-01": 4 });
  });

  it("is empty with no history", () => {
    expect(dayCounts(null).size).toBe(0);
  });
});

describe("the week strip", () => {
  const past = history([entry(at(11, 9)), entry(at(11, 18)), entry(at(9, 10)), entry(at(6, 10)), entry(at(5, 10)), entry(at(12, 8))]);

  it("is the seven days ending today, oldest first, today marked", () => {
    const week = doneWeek(past, 3, TODAY);
    expect(week.map((each) => each.day)).toEqual(["2026-11-06", "2026-11-07", "2026-11-08", "2026-11-09", "2026-11-10", "2026-11-11", "2026-11-12"]);
    expect(week.map((each) => each.isToday)).toEqual([false, false, false, false, false, false, true]);
    // Thursday 5 November is outside the week.
    expect(week.map((each) => each.count)).toEqual([1, 0, 0, 1, 0, 2, 3]);
  });

  it("takes today's count from the live list, and from the history only while that is not known", () => {
    expect(doneWeek(past, 0, TODAY).at(-1)?.count).toBe(0);
    expect(doneWeek(past, null, TODAY).at(-1)?.count).toBe(1);
  });

  it("names each day by its short weekday and its first letter", () => {
    const short = new Intl.DateTimeFormat(undefined, { weekday: "short" });
    const week = doneWeek(null, null, TODAY);
    expect(week.at(-1)?.label).toBe(short.format(new Date(2026, 10, 12)));
    for (const each of week) expect(each.letter).toBe(Array.from(each.label)[0]);
    expect(week.every((each) => each.count === 0)).toBe(true);
  });

  it("runs over a month end and across a change of clocks", () => {
    expect(doneWeek(null, 0, "2026-11-03").map((each) => each.day)).toEqual(["2026-10-28", "2026-10-29", "2026-10-30", "2026-10-31", "2026-11-01", "2026-11-02", "2026-11-03"]);
    // 25 October 2026: the clocks go back in Bucharest; a completion late that evening is still on the 25th.
    const week = doneWeek(history([entry(at(25, 23, 30, 10))]), 0, "2026-10-27");
    expect(week.find((each) => each.day === "2026-10-25")?.count).toBe(1);
  });

  it("scales the bars to the week's highest count", () => {
    const week = doneWeek(past, 4, TODAY);
    expect(weekTop(week)).toBe(4);
    expect(barShare(2, 4)).toBe(0.5);
    expect(barShare(0, 4)).toBe(0);
    expect(weekTop(doneWeek(null, 0, TODAY))).toBe(1);
    expect(barShare(9, 4)).toBe(1);
  });

  it("titles each day for a screen reader", () => {
    expect(weekDayTitle({ day: TODAY, count: 3, isToday: true })).toBe("Today: 3 done");
    const long = new Intl.DateTimeFormat(undefined, { weekday: "long", day: "numeric", month: "long" }).format(new Date(2026, 10, 9));
    expect(weekDayTitle({ day: "2026-11-09", count: 0, isToday: false })).toBe(`${long}: nothing done`);
  });
});

describe("the footer's week button", () => {
  const week = (counts: number[]) => counts.map((count, index) => ({ day: `2026-11-0${index + 1}`, count, label: "", letter: "", isToday: index === counts.length - 1 }));

  it("shows when today has none, or none known, but the week has some", () => {
    expect(showsWeekButton(0, week([0, 2, 0, 0, 0, 0, 0]))).toBe(true);
    expect(showsWeekButton(null, week([0, 0, 0, 0, 0, 1, 0]))).toBe(true);
  });

  it("does not show when today has some (the footer counts them), or the week has none", () => {
    expect(showsWeekButton(2, week([0, 2, 0, 0, 0, 0, 2]))).toBe(false);
    expect(showsWeekButton(0, week([0, 0, 0, 0, 0, 0, 0]))).toBe(false);
    expect(weekHasDone(week([0, 0, 0, 0, 0, 0, 0]))).toBe(false);
  });
});

describe("the streak", () => {
  it("counts the days in a row with a completion, ending today", () => {
    const done = history([entry(at(12, 8)), entry(at(11, 8)), entry(at(10, 8)), entry(at(8, 8))]);
    expect(doneStreak(done, 1, TODAY)).toBe(3);
  });

  it("ends yesterday while today has none yet", () => {
    const done = history([entry(at(11, 8)), entry(at(10, 8))]);
    expect(doneStreak(done, 0, TODAY)).toBe(2);
    expect(doneStreak(done, null, TODAY)).toBe(2);
  });

  it("takes today from the live list: one restored today is not counted", () => {
    const done = history([entry(at(12, 8)), entry(at(11, 8))]);
    expect(doneStreak(done, 0, TODAY)).toBe(1);
    expect(doneStreak(done, 2, TODAY)).toBe(2);
  });

  it("is 0 when neither today nor yesterday has a completion", () => {
    expect(doneStreak(history([entry(at(10, 8))]), 0, TODAY)).toBe(0);
    expect(doneStreak(null, 0, TODAY)).toBe(0);
    expect(doneStreak(null, 3, TODAY)).toBe(1);
  });

  it("goes back past the fourteen days of entries into the older counts", () => {
    const entries = Array.from({ length: 14 }, (_, back) => entry(new Date(2026, 10, 12 - back, 9).getTime()));
    // The entries run from 30 October to today; the counts carry on before them, until a day with none.
    const counts = [{ day: "2026-10-27", count: 0 }, { day: "2026-10-28", count: 1 }, { day: "2026-10-29", count: 2 }, { day: "2026-10-26", count: 5 }];
    expect(doneStreak(history(entries, counts), 1, TODAY)).toBe(16);
  });

  it("is said from two days on", () => {
    expect(streakLabel(0)).toBeNull();
    expect(streakLabel(1)).toBeNull();
    expect(streakLabel(2)).toBe("2 days in a row");
    expect(streakLabel(14)).toBe("14 days in a row");
  });
});

describe("an earlier day's list", () => {
  it("holds that day's completions, newest first, names as plain text", () => {
    const morning = entry(at(11, 8, 15), { content: "Call **Maria**" });
    const evening = entry(at(11, 20, 30), { content: "" });
    const rows = historyRows(history([morning, entry(at(12, 9)), evening, entry(at(10, 23, 59))]), "2026-11-11", "todoist");
    expect(rows.map((row) => row.name)).toEqual(["A task", "Call Maria"]);
    expect(rows[1].time).toBe(formatTime(at(11, 8, 15)));
  });

  it("names a project only for a completion in the source in use", () => {
    const here = entry(at(11, 8), { source: "todoist", projectId: "home" });
    const there = entry(at(11, 9), { source: "notion", projectId: "abc" });
    const rows = historyRows(history([here, there]), "2026-11-11", "todoist");
    expect(rows.map((row) => row.projectId)).toEqual([null, "home"]);
    expect(historyRows(history([here]), "2026-11-11", null)[0].projectId).toBeNull();
  });

  it("files Microsoft To Do's completions under their own source, with their list as the project", () => {
    const list = "AQMkADAwATM0MDAAMS0yMDkyLWVjMzYtMDACLTAwCgAuAAAD";
    const id = `${list}|AQMkADAwATM0MDAAMS0yMDkyLWVjMzYtMDACLTAwCgBGAAAD`;
    const todo = entry(at(11, 8), { source: "microsofttodo", id, key: `${id}@${at(11, 8)}`, projectId: list });
    const todoist = entry(at(11, 9), { source: "todoist", id, key: `${id}@${at(11, 8)}` });
    expect(historyRows(history([todo, todoist]), "2026-11-11", "microsofttodo").map((row) => [row.key.startsWith("microsofttodo|"), row.projectId])).toEqual([
      [false, null],
      [true, list],
    ]);
    // Counted in the week like any other source's.
    expect(doneWeek(history([todo, todoist]), null, TODAY).find((day) => day.day === "2026-11-11")?.count).toBe(2);
  });

  it("has keys that do not clash across sources", () => {
    const a = entry(at(11, 8), { source: "todoist", key: "same" });
    const b = entry(at(11, 9), { source: "notion", key: "same" });
    const keys = historyRows(history([a, b]), "2026-11-11", "todoist").map((row) => row.key);
    expect(new Set(keys).size).toBe(2);
  });

  it("is empty with no history", () => {
    expect(historyRows(null, TODAY, "todoist")).toEqual([]);
  });

  it("is headed by its day", () => {
    expect(doneHeading(TODAY, TODAY)).toBe("Done today");
    expect(doneHeading("2026-11-11", TODAY)).toBe("Done yesterday");
    const weekday = new Intl.DateTimeFormat(undefined, { weekday: "long" }).format(new Date(2026, 10, 9));
    expect(doneHeading("2026-11-09", TODAY)).toBe(`Done on ${weekday}`);
    expect(nothingDone(TODAY, TODAY)).toBe("Nothing completed yet today.");
    expect(nothingDone("2026-11-09", TODAY)).toBe("Nothing completed that day.");
  });
});
