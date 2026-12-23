import { describe, expect, it } from "vitest";
import { addDays, dayOf, formatDay } from "./dates";
import { dueInput, clockOf, rescheduleEdit } from "./edits";
import {
  DRAG_THRESHOLD,
  MOVE_UNDO_MS,
  autoScrollStep,
  dragBegins,
  dropDayOf,
  isDropHover,
  moveSummary,
  nudgeDay,
  stripDays,
  undoMoveEdit,
} from "./moves";
import type { Due } from "./todoist";

const TODAY = "2026-11-09";

describe("dragBegins", () => {
  it("starts at 6 px of movement in any direction", () => {
    expect(DRAG_THRESHOLD).toBe(6);
    expect(dragBegins(0, 0)).toBe(false);
    expect(dragBegins(5, 0)).toBe(false);
    expect(dragBegins(0, -5)).toBe(false);
    expect(dragBegins(6, 0)).toBe(true);
    expect(dragBegins(0, -6)).toBe(true);
    expect(dragBegins(4, 4)).toBe(false);
    expect(dragBegins(4.3, 4.3)).toBe(true);
  });

  it("keeps the undo window at five seconds", () => {
    expect(MOVE_UNDO_MS).toBe(5000);
  });
});

describe("autoScrollStep", () => {
  it("is 0 away from the edges, and at the edge of a band", () => {
    expect(autoScrollStep(300, 100, 500)).toBe(0);
    expect(autoScrollStep(140, 100, 500)).toBe(0);
    expect(autoScrollStep(460, 100, 500)).toBe(0);
  });

  it("scrolls up near the top and down near the bottom, faster nearer the edge", () => {
    expect(autoScrollStep(139, 100, 500)).toBe(-1);
    expect(autoScrollStep(120, 100, 500)).toBe(-7);
    expect(autoScrollStep(100, 100, 500)).toBe(-14);
    expect(autoScrollStep(461, 100, 500)).toBe(1);
    expect(autoScrollStep(480, 100, 500)).toBe(7);
    expect(autoScrollStep(500, 100, 500)).toBe(14);
  });

  it("scrolls at the top speed beyond the edge", () => {
    expect(autoScrollStep(20, 100, 500)).toBe(-14);
    expect(autoScrollStep(900, 100, 500)).toBe(14);
  });

  it("lets the nearer edge win in a list shorter than two bands", () => {
    expect(autoScrollStep(110, 100, 150)).toBe(-11);
    expect(autoScrollStep(140, 100, 150)).toBe(11);
  });
});

describe("dropDayOf", () => {
  it("reads none as no date and a real day as that day", () => {
    expect(dropDayOf("none")).toBeNull();
    expect(dropDayOf("2026-11-09")).toBe("2026-11-09");
    expect(dropDayOf("2028-02-29")).toBe("2028-02-29");
  });

  it("refuses everything else, dates that do not exist included", () => {
    for (const bad of [null, undefined, "", "today", "2026-1-9", "2026-13-01", "2026-00-10", "2026-02-29", "2026-04-31", "2026-11-00", "2026-11-31", "2100-02-29", "2026-11-09T10:00", " 2026-11-09"]) {
      expect(dropDayOf(bad)).toBeUndefined();
    }
    expect(dropDayOf("2000-02-29")).toBe("2000-02-29");
  });
});

describe("stripDays", () => {
  it("offers Today and Tomorrow", () => {
    expect(stripDays(TODAY)).toEqual([
      { day: "2026-11-09", label: "Today" },
      { day: "2026-11-10", label: "Tomorrow" },
    ]);
    expect(stripDays("2026-12-31")[1].day).toBe("2027-01-01");
  });
});

describe("nudgeDay", () => {
  it("moves a task one day later with Alt+Down", () => {
    expect(nudgeDay(TODAY, TODAY, 1)).toBe("2026-11-10");
    expect(nudgeDay("2026-11-10", TODAY, 1)).toBe("2026-11-11");
    expect(nudgeDay("2026-11-30", TODAY, 1)).toBe("2026-12-01");
  });

  it("moves an overdue or undated task to today with Alt+Down", () => {
    expect(nudgeDay(null, TODAY, 1)).toBe(TODAY);
    expect(nudgeDay("2026-11-01", TODAY, 1)).toBe(TODAY);
    expect(nudgeDay("2026-11-08", TODAY, 1)).toBe(TODAY);
  });

  it("moves a task one day earlier with Alt+Up, never before today", () => {
    expect(nudgeDay("2026-11-11", TODAY, -1)).toBe("2026-11-10");
    expect(nudgeDay("2026-11-10", TODAY, -1)).toBe(TODAY);
    expect(nudgeDay(TODAY, TODAY, -1)).toBeNull();
    expect(nudgeDay("2026-11-01", TODAY, -1)).toBeNull();
    expect(nudgeDay(null, TODAY, -1)).toBeNull();
  });
});

const due = (part: Partial<Due> & { date: string }): Due => ({ string: "", is_recurring: false, ...part });

describe("undoMoveEdit", () => {
  it("removes the date of a task that had none", () => {
    expect(undoMoveEdit({ id: "1", due: null })).toEqual({ id: "1", due: null });
  });

  it("puts back a whole day", () => {
    expect(undoMoveEdit({ id: "1", due: due({ date: "2026-11-12" }) })).toEqual({ id: "1", due: { date: "2026-11-12" } });
  });

  it("puts back a floating time as the same wall-clock time", () => {
    const before = due({ date: "2026-11-12T09:30:00", datetime: "2026-11-12T09:30:00" });
    expect(undoMoveEdit({ id: "1", due: before })).toEqual({ id: "1", due: { date: "2026-11-12T09:30:00" } });
  });

  it("puts back a time fixed to a zone, as the editor sends it", () => {
    const before = due({ date: "2026-11-12", datetime: "2026-11-12T08:00:00Z", timezone: "Europe/Bucharest" });
    const edit = undoMoveEdit({ id: "1", due: before });
    expect(edit.due).toEqual(dueInput(dayOf(new Date("2026-11-12T08:00:00Z")), clockOf(before), before));
    expect(edit.due?.timezone).toBe("Europe/Bucharest");
    // The same instant goes back, whatever zone the PC is in.
    expect(new Date(edit.due!.date).getTime()).toBe(new Date("2026-11-12T08:00:00Z").getTime());
  });

  it("puts back a repeating task with its rule", () => {
    const before = due({ date: "2026-11-12T18:00:00", datetime: "2026-11-12T18:00:00", string: "every friday at 18:00", lang: "en", is_recurring: true });
    expect(undoMoveEdit({ id: "7", due: before })).toEqual({
      id: "7",
      due: { date: "2026-11-12T18:00:00", string: "every friday at 18:00", lang: "en", is_recurring: true },
    });
    const wholeDay = due({ date: "2026-11-13", string: "every day", is_recurring: true });
    expect(undoMoveEdit({ id: "7", due: wholeDay }).due).toEqual({ date: "2026-11-13", string: "every day", is_recurring: true });
  });

  it("undoes what a reschedule sent", () => {
    const before = due({ date: "2026-11-12T09:30:00", datetime: "2026-11-12T09:30:00", string: "every day", is_recurring: true });
    const moved = rescheduleEdit({ id: "1", due: before }, addDays("2026-11-12", 1))!;
    expect(moved.due?.date).toBe("2026-11-13T09:30:00");
    expect(undoMoveEdit({ id: "1", due: before }).due?.date).toBe("2026-11-12T09:30:00");
  });
});

describe("moveSummary", () => {
  it("names the task and the day", () => {
    expect(moveSummary({ content: "Write report" }, "2026-11-10", TODAY)).toBe("Moved “Write report” to Tomorrow");
    expect(moveSummary({ content: "Write report" }, TODAY, TODAY)).toBe("Moved “Write report” to Today");
    expect(moveSummary({ content: "Write report" }, "2026-11-14", TODAY)).toBe(`Moved “Write report” to ${formatDay("2026-11-14", TODAY)}`);
    expect(moveSummary({ content: "Write report" }, "2026-12-24", TODAY)).toBe(`Moved “Write report” to ${formatDay("2026-12-24", TODAY)}`);
  });

  it("says when the date was removed, and words the name as plain text", () => {
    expect(moveSummary({ content: "**Pay** [rent](https://example.com)" }, null, TODAY)).toBe("Removed the date of “Pay rent”");
  });
});

describe("isDropHover", () => {
  const TOMORROW = "2026-11-10";

  it("lights a day in the strip or in the list, one at a time", () => {
    expect(isDropHover({ day: TOMORROW, strip: true }, TOMORROW, true)).toBe(true);
    expect(isDropHover({ day: TOMORROW, strip: true }, TOMORROW, false)).toBe(false);
    expect(isDropHover({ day: TOMORROW, strip: false }, TOMORROW, false)).toBe(true);
    expect(isDropHover({ day: TOMORROW, strip: false }, TOMORROW, true)).toBe(false);
    expect(isDropHover({ day: TOMORROW, strip: false }, TODAY, false)).toBe(false);
  });

  it("lights nothing over no target, and nothing that is not one", () => {
    expect(isDropHover(null, TOMORROW, true)).toBe(false);
    expect(isDropHover(null, TOMORROW, false)).toBe(false);
    expect(isDropHover(null, null, false)).toBe(false);
    expect(isDropHover({ day: TOMORROW, strip: false }, null, false)).toBe(false);
  });

  it("takes the No date heading like a day", () => {
    expect(isDropHover({ day: "none", strip: false }, "none", false)).toBe(true);
    expect(isDropHover({ day: "none", strip: false }, TOMORROW, false)).toBe(false);
  });
});
