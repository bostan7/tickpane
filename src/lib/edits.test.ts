import { describe, expect, it } from "vitest";
import { addMonths, clockOf, draftOf, draftProblem, dueInput, editFor, monthOf, monthWeeks, moveAllTo, noteLength, parseTime, quickDay, rescheduleEdit, rescheduled } from "./edits";
import type { Due, Task } from "./todoist";

// Monday 9 November 2026.
const TODAY = "2026-11-09";

function task(fields: Partial<Task> = {}): Task {
  return {
    id: "t1",
    content: "Call dentist",
    description: "",
    project_id: "home",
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

function due(date: string, fields: Partial<Due> = {}): Due {
  return { date, string: "", is_recurring: false, ...fields };
}

describe("quick reschedule days", () => {
  it("knows today and tomorrow", () => {
    expect(quickDay("today", TODAY)).toBe("2026-11-09");
    expect(quickDay("tomorrow", TODAY)).toBe("2026-11-10");
    expect(quickDay("tomorrow", "2026-12-31")).toBe("2027-01-01");
  });

  it("takes next week to be the coming Monday", () => {
    // From a Monday that is a full week away, not today.
    expect(quickDay("nextWeek", TODAY)).toBe("2026-11-16");
    expect(quickDay("nextWeek", "2026-11-11")).toBe("2026-11-16");
    expect(quickDay("nextWeek", "2026-11-14")).toBe("2026-11-16");
    expect(quickDay("nextWeek", "2026-11-15")).toBe("2026-11-16");
  });
});

describe("typed times", () => {
  it("reads the ways people write a time", () => {
    expect(parseTime("9")).toEqual({ hour: 9, minute: 0 });
    expect(parseTime("09:30")).toEqual({ hour: 9, minute: 30 });
    expect(parseTime("930")).toEqual({ hour: 9, minute: 30 });
    expect(parseTime("1430")).toEqual({ hour: 14, minute: 30 });
    expect(parseTime("14.30")).toEqual({ hour: 14, minute: 30 });
    expect(parseTime(" 9am ")).toEqual({ hour: 9, minute: 0 });
    expect(parseTime("2:30 PM")).toEqual({ hour: 14, minute: 30 });
    expect(parseTime("9 a.m.")).toEqual({ hour: 9, minute: 0 });
    expect(parseTime("12am")).toEqual({ hour: 0, minute: 0 });
    expect(parseTime("12pm")).toEqual({ hour: 12, minute: 0 });
  });

  it("tells an empty field from one that is not a time", () => {
    expect(parseTime("   ")).toBeNull();
    for (const text of ["soon", "25", "9:60", "13pm", "0am", "9:3", "-3"]) expect(parseTime(text), text).toBeUndefined();
  });

  it("finds the time a due date has", () => {
    expect(clockOf(due("2026-11-09"))).toBeNull();
    expect(clockOf(null)).toBeNull();
    expect(clockOf(due("2026-11-09T09:05:00"))).toEqual({ hour: 9, minute: 5 });
    // A fixed instant shows in the PC's own zone.
    const instant = new Date("2026-11-09T14:00:00Z");
    expect(clockOf(due("2026-11-09T14:00:00Z", { timezone: "Europe/Madrid" }))).toEqual({ hour: instant.getHours(), minute: instant.getMinutes() });
  });
});

describe("the due date that is sent", () => {
  it("is just the day for a whole-day date", () => {
    expect(dueInput("2026-11-12", null, null)).toEqual({ date: "2026-11-12" });
    // Taking the time away from a timed, zoned task leaves a plain day.
    expect(dueInput("2026-11-12", null, due("2026-11-09T14:00:00Z", { timezone: "Europe/Madrid" }))).toEqual({ date: "2026-11-12" });
  });

  it("is a wall-clock time unless the task's time is fixed to a zone", () => {
    expect(dueInput("2026-11-12", { hour: 9, minute: 0 }, null)).toEqual({ date: "2026-11-12T09:00:00" });
    const fixed = dueInput("2026-11-12", { hour: 9, minute: 0 }, due("2026-11-09T14:00:00Z", { timezone: "Europe/Madrid" }));
    expect(fixed).toEqual({ date: `${new Date(2026, 10, 12, 9, 0).toISOString().slice(0, 19)}Z`, timezone: "Europe/Madrid" });
    expect(fixed.date).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:00Z$/);
  });

  it("keeps a repeating task repeating", () => {
    const daily = due("2026-11-09", { string: "every day", lang: "en", is_recurring: true });
    expect(dueInput("2026-11-12", null, daily)).toEqual({ date: "2026-11-12", string: "every day", lang: "en", is_recurring: true });
    // The language is only sent when Todoist gave one.
    expect(dueInput("2026-11-12", null, due("2026-11-09", { string: "every day", is_recurring: true }))).toEqual({
      date: "2026-11-12",
      string: "every day",
      is_recurring: true,
    });
  });

  it("keeps the time of day when only the day moves", () => {
    expect(rescheduled(task({ due: due("2026-11-09T09:30:00") }), "2026-11-10")).toEqual({ date: "2026-11-10T09:30:00" });
    expect(rescheduled(task({ due: due("2026-11-09") }), "2026-11-10")).toEqual({ date: "2026-11-10" });
    expect(rescheduled(task(), "2026-11-10")).toEqual({ date: "2026-11-10" });
    const standup = task({ due: due("2026-11-09T09:30:00", { string: "every weekday 9:30", lang: "en", is_recurring: true }) });
    expect(rescheduled(standup, "2026-11-10")).toEqual({ date: "2026-11-10T09:30:00", string: "every weekday 9:30", lang: "en", is_recurring: true });
  });

  it("is not sent at all when a quick reschedule changes nothing", () => {
    const dated = task({ due: due("2026-11-09T09:30:00") });
    expect(rescheduleEdit(dated, "2026-11-09")).toBeNull();
    expect(rescheduleEdit(dated, "2026-11-10")).toEqual({ id: "t1", due: { date: "2026-11-10T09:30:00" } });
    expect(rescheduleEdit(dated, null)).toEqual({ id: "t1", due: null });
    expect(rescheduleEdit(task(), null)).toBeNull();
    expect(rescheduleEdit(task(), "2026-11-09")).toEqual({ id: "t1", due: { date: "2026-11-09" } });
  });
});

describe("moving every overdue task to today", () => {
  const overdue = [
    task({ id: "plain", due: due("2026-11-06") }),
    task({ id: "timed", due: due("2026-11-08T09:30:00") }),
    task({ id: "repeating", due: due("2026-11-07", { string: "every day", lang: "en", is_recurring: true }) }),
    task({ id: "standup", due: due("2026-11-06T09:30:00", { string: "every weekday 9:30", lang: "en", is_recurring: true }) }),
  ];

  it("gives each task today's date and keeps its time and its repeat rule", () => {
    expect(moveAllTo(overdue, TODAY)).toEqual([
      { id: "plain", due: { date: "2026-11-09" } },
      { id: "timed", due: { date: "2026-11-09T09:30:00" } },
      { id: "repeating", due: { date: "2026-11-09", string: "every day", lang: "en", is_recurring: true } },
      { id: "standup", due: { date: "2026-11-09T09:30:00", string: "every weekday 9:30", lang: "en", is_recurring: true } },
    ]);
  });

  it("keeps a time that is fixed to a zone at the same time of day", () => {
    const fixed = task({ id: "fixed", due: due("2026-11-06T14:00:00Z", { timezone: "Europe/Madrid" }) });
    const [edit] = moveAllTo([fixed], TODAY);
    // The same clock time as before, on the new day, sent as an instant in UTC.
    const before = new Date("2026-11-06T14:00:00Z");
    const moved = new Date(2026, 10, 9, before.getHours(), before.getMinutes());
    expect(edit).toEqual({ id: "fixed", due: { date: `${moved.toISOString().slice(0, 19)}Z`, timezone: "Europe/Madrid" } });
  });

  it("is exactly what the Today button does for one task", () => {
    for (const each of overdue) expect(moveAllTo([each], TODAY)).toEqual([rescheduleEdit(each, TODAY)]);
  });

  it("sends nothing for a task that is due today already, or for no tasks", () => {
    const today = task({ id: "today", due: due("2026-11-09T18:00:00") });
    expect(moveAllTo([today], TODAY)).toEqual([]);
    expect(moveAllTo([today, overdue[0]], TODAY)).toEqual([{ id: "plain", due: { date: "2026-11-09" } }]);
    expect(moveAllTo([], TODAY)).toEqual([]);
  });
});

describe("saving an edit", () => {
  it("starts from the task as it is", () => {
    expect(draftOf(task({ priority: 4, due: due("2026-11-10T09:00:00") }))).toEqual({
      content: "Call dentist",
      day: "2026-11-10",
      time: "09:00",
      level: 1,
      projectId: "home",
      description: "",
    });
    expect(draftOf(task())).toMatchObject({ day: null, time: "", level: 4 });
  });

  it("changes nothing when nothing was changed", () => {
    for (const before of [task(), task({ priority: 3, due: due("2026-11-10T09:00:00") }), task({ due: due("2026-11-10", { string: "every day", is_recurring: true }) })]) {
      expect(editFor(before, draftOf(before), TODAY)).toBeNull();
    }
    // Spaces around the name are not a change either.
    expect(editFor(task(), { ...draftOf(task()), content: "  Call dentist " }, TODAY)).toBeNull();
  });

  it("sends only the fields that differ", () => {
    const before = task({ priority: 1, due: due("2026-11-10") });
    const draft = draftOf(before);
    expect(editFor(before, { ...draft, content: "Call the dentist" }, TODAY)).toEqual({ id: "t1", content: "Call the dentist" });
    // P1 in the apps is 4 in Todoist.
    expect(editFor(before, { ...draft, level: 1 }, TODAY)).toEqual({ id: "t1", priority: 4 });
    expect(editFor(before, { ...draft, projectId: "work" }, TODAY)).toEqual({ id: "t1", projectId: "work" });
    expect(editFor(before, { ...draft, day: "2026-11-12" }, TODAY)).toEqual({ id: "t1", due: { date: "2026-11-12" } });
    expect(editFor(before, { ...draft, time: "2pm" }, TODAY)).toEqual({ id: "t1", due: { date: "2026-11-10T14:00:00" } });
    expect(editFor(before, { ...draft, day: null }, TODAY)).toEqual({ id: "t1", due: null });
  });

  it("takes a time with no day to mean today", () => {
    expect(editFor(task(), { ...draftOf(task()), time: "18:00" }, TODAY)).toEqual({ id: "t1", due: { date: "2026-11-09T18:00:00" } });
  });

  it("drops the time when the field is emptied", () => {
    const before = task({ due: due("2026-11-10T09:00:00") });
    expect(editFor(before, { ...draftOf(before), time: "" }, TODAY)).toEqual({ id: "t1", due: { date: "2026-11-10" } });
  });

  it("will not save a nameless task or an unclear time", () => {
    const draft = draftOf(task());
    expect(draftProblem(draft)).toBeNull();
    expect(draftProblem({ ...draft, content: "  " })).toBe("A task needs a name.");
    expect(draftProblem({ ...draft, time: "later" })).toMatch(/time/);
    expect(editFor(task(), { ...draft, content: "" }, TODAY)).toBeNull();
    expect(editFor(task(), { ...draft, content: "New name", time: "later" }, TODAY)).toBeNull();
  });
});

describe("editing the notes (Google Tasks)", () => {
  const before = task({ description: "Bring the card" });

  it("never sends a description unless the source can edit it", () => {
    const draft = { ...draftOf(before), description: "Something else entirely" };
    expect(editFor(before, draft, TODAY)).toBeNull();
    expect(editFor(before, { ...draft, content: "New name" }, TODAY)).toEqual({ id: "t1", content: "New name" });
    expect(editFor(before, draft, TODAY, false)).toBeNull();
  });

  it("sends the notes only when they changed", () => {
    expect(editFor(before, draftOf(before), TODAY, true)).toBeNull();
    expect(editFor(before, { ...draftOf(before), description: "Bring the card\nand the form" }, TODAY, true)).toEqual({
      id: "t1",
      description: "Bring the card\nand the form",
    });
    expect(editFor(before, { ...draftOf(before), content: "New name" }, TODAY, true)).toEqual({ id: "t1", content: "New name" });
  });

  it("can clear the notes", () => {
    expect(editFor(before, { ...draftOf(before), description: "" }, TODAY, true)).toEqual({ id: "t1", description: "" });
  });

  it("does not count a Windows-style line break as a change", () => {
    const multi = task({ description: "one\r\ntwo" });
    expect(draftOf(multi).description).toBe("one\ntwo");
    expect(editFor(multi, draftOf(multi), TODAY, true)).toBeNull();
  });

  it("refuses notes over 8192 characters, only where they are edited", () => {
    const long = { ...draftOf(before), description: "x".repeat(8193) };
    expect(draftProblem(long, true)).toMatch(/are 1 character too long.*8192/);
    expect(draftProblem({ ...long, description: "x".repeat(8200) }, true)).toMatch(/are 8 characters too long/);
    expect(editFor(before, long, TODAY, true)).toBeNull();
    expect(draftProblem(long)).toBeNull();
    expect(editFor(before, { ...long, description: "x".repeat(8192) }, TODAY, true)).toEqual({ id: "t1", description: "x".repeat(8192) });
  });

  it("counts an emoji as one character, as the backend does", () => {
    const emoji = "😀".repeat(5000);
    expect(emoji.length).toBe(10000);
    expect(noteLength(emoji)).toBe(5000);
    expect(draftProblem({ ...draftOf(before), description: emoji }, true)).toBeNull();
    expect(draftProblem({ ...draftOf(before), description: "😀".repeat(8193) }, true)).toMatch(/are 1 character too long/);
  });
});

describe("calendar", () => {
  it("lays a month out in weeks from the given first weekday", () => {
    // November 2026 starts on a Sunday and has 30 days.
    const mondayFirst = monthWeeks({ year: 2026, month: 11 }, 1);
    expect(mondayFirst[0]).toEqual([null, null, null, null, null, null, "2026-11-01"]);
    expect(mondayFirst[1][0]).toBe("2026-11-02");
    expect(mondayFirst.at(-1)).toEqual(["2026-11-30", null, null, null, null, null, null]);
    expect(mondayFirst).toHaveLength(6);

    const sundayFirst = monthWeeks({ year: 2026, month: 11 }, 0);
    expect(sundayFirst[0][0]).toBe("2026-11-01");
    expect(sundayFirst).toHaveLength(5);
    expect(sundayFirst.flat().filter(Boolean)).toHaveLength(30);
  });

  it("handles February in a leap year and steps across years", () => {
    expect(monthWeeks({ year: 2028, month: 2 }, 1).flat().filter(Boolean)).toHaveLength(29);
    expect(monthOf("2026-11-09")).toEqual({ year: 2026, month: 11 });
    expect(addMonths({ year: 2026, month: 12 }, 1)).toEqual({ year: 2027, month: 1 });
    expect(addMonths({ year: 2026, month: 1 }, -1)).toEqual({ year: 2025, month: 12 });
    expect(addMonths({ year: 2026, month: 11 }, 14)).toEqual({ year: 2028, month: 1 });
  });
});
