import { describe, expect, it, vi } from "vitest";

// The PC's zone for these tests: Romania, which has daylight saving. Hoisted, so that it is set before
// dates.ts builds its time formats. No Node typings in this project, hence the cast.
vi.hoisted(() => {
  (globalThis as unknown as { process: { env: Record<string, string> } }).process.env.TZ = "Europe/Bucharest";
});

import type { CalendarEvent } from "./backend";
import { dayOf, formatTime } from "./dates";
import { spanOf } from "./events";
import { buildTimeline, freeLabel, FREE_LABEL_PX, gapHeight, gapParts, GAP_MAX_PX, hasDayPeriod, type TimedItem } from "./timeline";
import type { Task, TaskData } from "./todoist";
import { buildView } from "./views";

let nextId = 1;

/** A task due on `day`, at the floating wall time `time` ("09:00") when given. */
function task(content: string, day: string, time?: string, fields: Partial<Task> = {}): Task {
  return {
    id: String(nextId++),
    content,
    description: "",
    project_id: "inbox",
    section_id: null,
    parent_id: null,
    child_order: 0,
    day_order: 0,
    priority: 1,
    due: { date: day, datetime: time ? `${day}T${time}:00` : null, string: "", is_recurring: false },
    labels: [],
    ...fields,
  };
}

function data(tasks: Task[]): TaskData {
  return { tasks, projects: [{ id: "inbox", name: "Inbox", color: "grey", parent_id: null, child_order: 0, inbox_project: true }], sections: [], labels: [], filters: [], closing: [] };
}

const none = { date: null, dateTime: null, timeZone: null };

function event(title: string, start: Partial<CalendarEvent["start"]>, end: Partial<CalendarEvent["end"]>, fields: Partial<CalendarEvent> = {}): CalendarEvent {
  return {
    key: `cal|${nextId++}`,
    provider: "google",
    editable: false,
    calendarId: "cal",
    calendarName: "Personal",
    color: null,
    title,
    start: { ...none, ...start },
    end: { ...none, ...end },
    allDay: start.date != null,
    location: null,
    description: null,
    recurring: false,
    tentative: false,
    hasLink: false,
    ...fields,
  };
}

/** A timed event from local wall times on local days. */
const at = (y: number, m: number, d: number, h: number, min = 0) => new Date(y, m - 1, d, h, min);
const timed = (title: string, from: Date, to: Date, fields: Partial<CalendarEvent> = {}) =>
  event(title, { dateTime: from.toISOString() }, { dateTime: to.toISOString() }, fields);
const allDay = (title: string, from: string, to: string) => event(title, { date: from }, { date: to });

// Thursday 12 November 2026, noon in Bucharest (UTC+2 in November).
const NOW = at(2026, 11, 12, 12);
const TODAY = "2026-11-12";

function timeline(tasks: Task[], events: CalendarEvent[] = [], now = NOW, timesOfDay = true) {
  const model = buildView({ kind: "today" }, data(tasks), null, new Set(), now, {}, events);
  return buildTimeline(model, events, dayOf(now), now, { timesOfDay });
}

const titleOf = (item: TimedItem) => (item.kind === "task" ? item.row.task.content : item.event.title);
const titles = (items: TimedItem[]) => items.map(titleOf);

describe("the test zone", () => {
  it("is Bucharest, with daylight saving", () => {
    expect(new Date(2026, 6, 1).getTimezoneOffset()).toBe(-180);
    expect(new Date(2026, 10, 1).getTimezoneOffset()).toBe(-120);
  });
});

describe("the parts of the day", () => {
  it("keeps the Overdue list as Today has it, and nothing overdue elsewhere", () => {
    const old = task("Old", "2026-11-10");
    const older = task("Older", "2026-11-01", "08:00");
    const line = timeline([old, older, task("Due", TODAY)]);
    expect(line.overdue.map((row) => row.task.content)).toEqual(["Older", "Old"]);
    expect(line.allDayTasks.map((row) => row.task.content)).toEqual(["Due"]);
    expect(line.timed).toEqual([]);
  });

  it("puts all-day and continuing events, and tasks without a time, in the all-day part", () => {
    const events = [
      allDay("Holiday", TODAY, "2026-11-13"),
      timed("Night shift", at(2026, 11, 11, 22), at(2026, 11, 12, 6)),
      allDay("Conference", "2026-11-10", "2026-11-14"),
      timed("Lunch", at(2026, 11, 12, 13), at(2026, 11, 12, 14)),
    ];
    const line = timeline([task("Buy milk", TODAY), task("Call", TODAY, "09:00")], events);
    expect(line.allDayEvents.map((row) => row.title)).toEqual(["Conference", "Holiday", "Night shift"]);
    expect(line.allDayEvents.map((row) => row.chip)).toEqual(["All day", "All day", `until ${formatTime(at(2026, 11, 12, 6).getTime())}`]);
    expect(line.allDayTasks.map((row) => row.task.content)).toEqual(["Buy milk"]);
    expect(titles(line.timed)).toEqual(["Call", "Lunch"]);
  });

  it("ignores events of other days", () => {
    const line = timeline([], [timed("Tomorrow", at(2026, 11, 13, 9), at(2026, 11, 13, 10)), allDay("Yesterday", "2026-11-11", TODAY)]);
    expect(line.allDayEvents).toEqual([]);
    expect(line.timed).toEqual([]);
  });

  it("puts every task in the all-day part for a source without times of day", () => {
    const line = timeline([task("Call", TODAY, "09:00"), task("Buy milk", TODAY)], [timed("Lunch", at(2026, 11, 12, 13), at(2026, 11, 12, 14))], NOW, false);
    expect(line.allDayTasks.map((row) => row.task.content)).toEqual(["Call", "Buy milk"]);
    expect(titles(line.timed)).toEqual(["Lunch"]);
  });

  it("with nothing timed, has an empty axis with the now line at its start", () => {
    const line = timeline([task("Buy milk", TODAY)]);
    expect(line.timed).toEqual([]);
    expect(line.nowIndex).toBe(0);
    expect(line.nowLabel).toBe(`Now ${formatTime(NOW.getTime())}`);
    expect(line.now).toBe(NOW.getTime());
  });

  it("has nothing at all for an empty day", () => {
    const line = timeline([]);
    expect(line).toMatchObject({ overdue: [], allDayEvents: [], allDayTasks: [], timed: [], nowIndex: 0 });
  });
});

describe("the axis", () => {
  it("lists events and tasks together by start, with the start and an event's end written as the lists write them", () => {
    const events = [timed("Stand-up", at(2026, 11, 12, 9), at(2026, 11, 12, 9, 15)), timed("Review", at(2026, 11, 12, 15), at(2026, 11, 12, 16))];
    const line = timeline([task("Send report", TODAY, "11:30"), task("Pay rent", TODAY, "08:00")], events);
    expect(titles(line.timed)).toEqual(["Pay rent", "Stand-up", "Send report", "Review"]);
    const [rent, standUp] = line.timed;
    expect(rent).toMatchObject({ kind: "task", key: `task:${rent.kind === "task" ? rent.row.task.id : ""}`, start: formatTime(at(2026, 11, 12, 8).getTime()), end: null, continues: false });
    expect(rent.startAt).toBe(rent.endAt);
    expect(standUp).toMatchObject({ kind: "event", start: formatTime(at(2026, 11, 12, 9).getTime()), end: formatTime(at(2026, 11, 12, 9, 15).getTime()), continues: false });
    expect(standUp.key).toBe(`event:${events[0].key}`);
  });

  it("puts an event before a task at the same time, and otherwise orders by name", () => {
    const events = [timed("Zumba", at(2026, 11, 12, 10), at(2026, 11, 12, 11)), timed("Alpha", at(2026, 11, 12, 10), at(2026, 11, 12, 10, 30))];
    const line = timeline([task("beta", TODAY, "10:00"), task("**Apples**", TODAY, "10:00")], events);
    expect(titles(line.timed)).toEqual(["Alpha", "Zumba", "**Apples**", "beta"]);
  });

  it("reads a task's time as the lists do: a fixed zone is turned into the PC's time", () => {
    // 07:00 UTC is 09:00 in Bucharest in November.
    const fixed = task("Fixed", TODAY, undefined, { due: { date: TODAY, datetime: "2026-11-12T07:00:00Z", timezone: "Europe/London", string: "", is_recurring: false } });
    const line = timeline([fixed, task("Floating", TODAY, "08:30")]);
    expect(titles(line.timed)).toEqual(["Floating", "Fixed"]);
    expect(line.timed[1].startAt).toBe(at(2026, 11, 12, 9).getTime());
  });

  it("an event with no end, or one not after its start, is a moment", () => {
    const moment = event("Reminder", { dateTime: at(2026, 11, 12, 16).toISOString() }, {});
    const backwards = timed("Backwards", at(2026, 11, 12, 17), at(2026, 11, 12, 16));
    const line = timeline([], [moment, backwards]);
    for (const item of line.timed) {
      expect(item.endAt).toBe(item.startAt);
      expect(item.end).toBeNull();
    }
  });

  it("an event that starts today and ends tomorrow is on the axis, going on past midnight", () => {
    const late = timed("Night out", at(2026, 11, 12, 23), at(2026, 11, 13, 1));
    const line = timeline([], [late]);
    expect(line.allDayEvents).toEqual([]);
    expect(line.timed[0]).toMatchObject({ kind: "event", start: formatTime(at(2026, 11, 12, 23).getTime()), end: formatTime(at(2026, 11, 13, 1).getTime()), continues: true, past: false });
    // One that ends at midnight exactly does not go on.
    expect(timeline([], [timed("Until midnight", at(2026, 11, 12, 22), at(2026, 11, 13, 0))]).timed[0].continues).toBe(false);
  });

  it("places each event where the lists place it", () => {
    const events = [
      timed("Stand-up", at(2026, 11, 12, 9), at(2026, 11, 12, 9, 15)),
      timed("Night out", at(2026, 11, 12, 23), at(2026, 11, 13, 1)),
      event("Reminder", { dateTime: at(2026, 11, 12, 16).toISOString() }, {}),
      timed("Backwards", at(2026, 11, 12, 17), at(2026, 11, 12, 16)),
      timed("Since yesterday", at(2026, 11, 11, 20), at(2026, 11, 12, 10)),
      allDay("Holiday", TODAY, "2026-11-13"),
    ];
    const line = timeline([], events);
    expect(line.allDayEvents.map((row) => row.title)).toEqual(["Holiday", "Since yesterday"]);
    for (const item of line.timed) {
      if (item.kind !== "event") continue;
      const span = spanOf(item.event.event);
      expect(span && !span.allDay, item.event.title).toBe(true);
      if (!span || span.allDay) continue;
      expect([item.startAt, item.endAt, item.continues], item.event.title).toEqual([span.startAt, span.endAt, span.lastDay > TODAY]);
    }
    expect(line.timed).toHaveLength(4);
  });
});

describe("free time", () => {
  it("is counted from the latest end so far, and there is none before the first item", () => {
    const events = [timed("Long", at(2026, 11, 12, 9), at(2026, 11, 12, 12)), timed("Inside", at(2026, 11, 12, 10), at(2026, 11, 12, 10, 30)), timed("After", at(2026, 11, 12, 13), at(2026, 11, 12, 14))];
    const line = timeline([task("Task", TODAY, "14:45")], events);
    expect(titles(line.timed)).toEqual(["Long", "Inside", "After", "Task"]);
    expect(line.timed.map((item) => item.freeBefore)).toEqual([null, 0, 60, 45]);
    // The short event inside the long one does not end the busy time: the free time runs from the long one's end.
    expect(line.timed[2].freeFrom).toBe(at(2026, 11, 12, 12).getTime());
    expect(line.timed[3].freeFrom).toBe(at(2026, 11, 12, 14).getTime());
    expect(line.timed[0].freeFrom).toBeNull();
    expect(line.timed[1].freeFrom).toBeNull();
  });

  it("is nothing between back-to-back events, or a task at an event's end", () => {
    const events = [timed("One", at(2026, 11, 12, 9), at(2026, 11, 12, 10)), timed("Two", at(2026, 11, 12, 10), at(2026, 11, 12, 11))];
    const line = timeline([task("Then", TODAY, "11:00")], events);
    expect(line.timed.map((item) => item.freeBefore)).toEqual([null, 0, 0]);
  });

  it("a task has no length, so the time after it is free", () => {
    const line = timeline([task("Early", TODAY, "08:00"), task("Late", TODAY, "10:00")]);
    expect(line.timed[1]).toMatchObject({ freeBefore: 120, freeFrom: at(2026, 11, 12, 8).getTime() });
    expect(freeLabel(line.timed[1])).toBe(`Free ${formatTime(at(2026, 11, 12, 8).getTime())}–${formatTime(at(2026, 11, 12, 10).getTime())}`);
  });

  it("is counted in real minutes on the day the clocks go forward", () => {
    // 29 March 2026: in Bucharest 03:00 becomes 04:00, so 02:30 to 04:30 is one hour.
    const now = at(2026, 3, 29, 12);
    const line = timeline([task("After the change", "2026-03-29", "04:30")], [timed("Before the change", at(2026, 3, 29, 1), at(2026, 3, 29, 2, 30))], now);
    expect(line.timed[1].freeBefore).toBe(60);
    expect(line.timed[1].start).toBe(formatTime(at(2026, 3, 29, 4, 30).getTime()));
    expect(freeLabel(line.timed[1])).toBe(`Free ${formatTime(at(2026, 3, 29, 2, 30).getTime())}–${formatTime(at(2026, 3, 29, 4, 30).getTime())}`);
  });

  it("is counted in real minutes on the day the clocks go back", () => {
    // 25 October 2026: in Bucharest 04:00 becomes 03:00 again, so 03:00 (summer time) to 04:00 is two hours.
    const now = at(2026, 10, 25, 12);
    const summerThree = new Date(Date.UTC(2026, 9, 25, 0, 0));
    const line = timeline([task("After the change", "2026-10-25", "04:00")], [timed("Before the change", at(2026, 10, 25, 2), summerThree)], now);
    expect(line.timed[1].freeBefore).toBe(120);
  });
});

describe("now", () => {
  const events = [timed("Morning", at(2026, 11, 12, 9), at(2026, 11, 12, 10)), timed("Afternoon", at(2026, 11, 12, 14), at(2026, 11, 12, 15))];

  it("goes before the first item that starts after now", () => {
    const line = timeline([task("Noon task", TODAY, "11:00")], events);
    expect(titles(line.timed)).toEqual(["Morning", "Noon task", "Afternoon"]);
    expect(line.nowIndex).toBe(2);
  });

  it("goes after everything late in the day, and before everything early in it", () => {
    expect(timeline([], events, at(2026, 11, 12, 20)).nowIndex).toBe(2);
    expect(timeline([], events, at(2026, 11, 12, 7)).nowIndex).toBe(0);
  });

  it("goes after an item that starts exactly now", () => {
    expect(timeline([], events, at(2026, 11, 12, 9)).nowIndex).toBe(1);
  });

  it("goes after an event that is on now", () => {
    const line = timeline([], events, at(2026, 11, 12, 9, 30));
    expect(line.nowIndex).toBe(1);
    expect(line.timed[0].past).toBe(false);
  });

  it("marks what is over: an ended event, a task whose time has gone by", () => {
    const line = timeline([task("Earlier", TODAY, "08:00"), task("Later", TODAY, "16:00")], events, at(2026, 11, 12, 14, 30));
    expect(titles(line.timed)).toEqual(["Earlier", "Morning", "Afternoon", "Later"]);
    expect(line.timed.map((item) => item.past)).toEqual([true, true, false, false]);
    expect(line.nowIndex).toBe(3);
  });
});

describe("drawing the free time", () => {
  it("is a pixel for every four minutes, between 2 and 36, and nothing for none", () => {
    expect(gapHeight(null)).toBe(0);
    expect(gapHeight(0)).toBe(0);
    expect(gapHeight(1)).toBe(2);
    expect(gapHeight(60)).toBe(15);
    expect(gapHeight(120)).toBe(30);
    expect(gapHeight(600)).toBe(GAP_MAX_PX);
  });

  it("says when it is free only for an hour or more", () => {
    const item = { freeBefore: 59, freeFrom: at(2026, 11, 12, 9).getTime(), startAt: at(2026, 11, 12, 9, 59).getTime() };
    expect(freeLabel(item)).toBeNull();
    expect(freeLabel({ ...item, freeBefore: 60, startAt: at(2026, 11, 12, 10).getTime() })).toBe(`Free ${formatTime(item.freeFrom)}–${formatTime(at(2026, 11, 12, 10).getTime())}`);
    expect(freeLabel({ freeBefore: null, freeFrom: null, startAt: 0 })).toBeNull();
  });

  it("is one part, with its label, when the now line is elsewhere", () => {
    const from = at(2026, 11, 12, 10).getTime();
    const to = at(2026, 11, 12, 12).getTime();
    expect(gapParts({ freeBefore: 120, freeFrom: from, startAt: to }, false, NOW.getTime())).toEqual({ top: 30, bottom: 0, label: "top" });
    expect(gapParts({ freeBefore: 20, freeFrom: from, startAt: at(2026, 11, 12, 10, 20).getTime() }, false, NOW.getTime())).toEqual({ top: 5, bottom: 0, label: null });
    expect(gapParts({ freeBefore: null, freeFrom: null, startAt: to }, true, NOW.getTime())).toEqual({ top: 0, bottom: 0, label: null });
  });

  it("is split where the time has got to when the now line is in it, the label in the larger part", () => {
    const from = at(2026, 11, 12, 10).getTime();
    const to = at(2026, 11, 12, 12).getTime();
    const gap = { freeBefore: 120, freeFrom: from, startAt: to };
    expect(gapParts(gap, true, at(2026, 11, 12, 11).getTime())).toEqual({ top: 15, bottom: 15, label: "bottom" });
    expect(gapParts(gap, true, at(2026, 11, 12, 10, 30).getTime())).toEqual({ top: 8, bottom: 22, label: "bottom" });
    expect(gapParts(gap, true, at(2026, 11, 12, 11, 45).getTime())).toEqual({ top: 26, bottom: 4, label: "top" });
    // Before the free time begins (during the item before it), the line is at the top.
    expect(gapParts(gap, true, at(2026, 11, 12, 9).getTime())).toEqual({ top: 0, bottom: 30, label: "bottom" });
  });

  it("makes the labelled part tall enough for the label", () => {
    const from = at(2026, 11, 12, 10).getTime();
    const gap = { freeBefore: 60, freeFrom: from, startAt: at(2026, 11, 12, 11).getTime() };
    const parts = gapParts(gap, true, at(2026, 11, 12, 10, 20).getTime());
    expect(parts.label).toBe("bottom");
    expect(parts.bottom).toBe(FREE_LABEL_PX);
    expect(parts.top).toBe(5);
  });
});

describe("the column of times", () => {
  it("needs room for a day period on a 12-hour clock, not for a 24-hour one", () => {
    for (const time of ["10:00 AM", "1:39 PM", "1:39\u202fPM", "10:00 a.m.", "下午1:39", "13 h 39"]) expect(hasDayPeriod(time)).toBe(true);
    for (const time of ["10:00", "09:30", "13.39", "9:05", "\u00a013:39"]) expect(hasDayPeriod(time)).toBe(false);
  });

  it("is read from the times as the axis writes them", () => {
    const writes = formatTime(new Date(2026, 10, 16, 22, 5).getTime());
    expect(hasDayPeriod(writes)).toBe(/[ap]\.?m|[AP]M/i.test(writes));
  });
});
