import { describe, expect, it, vi } from "vitest";

// The PC's zone for these tests: Romania. Hoisted, so that it is set before dates.ts builds its time formats.
vi.hoisted(() => {
  (globalThis as unknown as { process: { env: Record<string, string> } }).process.env.TZ = "Europe/Bucharest";
});

import type { CalendarEvent } from "./backend";
import { dayOf, formatTime } from "./dates";
import { daySummary, minutesToTime, summaryLine, SUMMARY_LINE_LENGTH, timeToMinutes } from "./summary";
import type { Task, TaskData } from "./todoist";
import { buildView } from "./views";

let nextId = 1;

function task(content: string, day: string, time?: string): Task {
  return {
    id: String(nextId++),
    content,
    description: "",
    project_id: "inbox",
    section_id: null,
    parent_id: null,
    child_order: nextId,
    day_order: 0,
    priority: 1,
    due: { date: day, datetime: time ? `${day}T${time}:00` : null, string: "", is_recurring: false },
    labels: [],
  };
}

function data(tasks: Task[]): TaskData {
  return { tasks, projects: [{ id: "inbox", name: "Inbox", color: "grey", parent_id: null, child_order: 0, inbox_project: true }], sections: [], labels: [], filters: [], closing: [] };
}

const none = { date: null, dateTime: null, timeZone: null };
function event(title: string, start: Partial<CalendarEvent["start"]>, end: Partial<CalendarEvent["end"]>): CalendarEvent {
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
  };
}
const at = (y: number, m: number, d: number, h: number, min = 0) => new Date(y, m - 1, d, h, min);
const timed = (title: string, from: Date, to: Date) => event(title, { dateTime: from.toISOString() }, { dateTime: to.toISOString() });
const allDay = (title: string, from: string, to: string) => event(title, { date: from }, { date: to });
const time = (date: Date) => formatTime(date.getTime());

// Thursday 12 November 2026, 07:30 in Bucharest: before the summary's usual time.
const NOW = at(2026, 11, 12, 7, 30);
const TODAY = "2026-11-12";

function summary(tasks: Task[], events: CalendarEvent[] = [], now = NOW, timesOfDay = true) {
  const model = buildView({ kind: "today" }, data(tasks), null, new Set(), now, {}, events);
  return daySummary(model, events, dayOf(now), now, { timesOfDay });
}

describe("the morning summary", () => {
  it("counts today's tasks, the overdue ones apart, and every event of the day", () => {
    const tasks = [task("Old", "2026-11-10"), task("Due", TODAY), task("Call", TODAY, "09:00"), task("Tomorrow", "2026-11-13")];
    const events = [allDay("Holiday", TODAY, "2026-11-13"), timed("Stand-up", at(2026, 11, 12, 9, 30), at(2026, 11, 12, 9, 45)), timed("Earlier", at(2026, 11, 12, 6), at(2026, 11, 12, 7)), timed("Tomorrow", at(2026, 11, 13, 9), at(2026, 11, 13, 10))];
    expect(summary(tasks, events)).toMatchObject({ day: TODAY, tasks: 2, overdue: 1, events: 3 });
  });

  it("names what is ahead by time, then the tasks without a time, then the all-day events", () => {
    const tasks = [task("Buy **milk**", TODAY), task("Call Ana", TODAY, "11:00"), task("Pay rent", TODAY, "07:00")];
    const events = [allDay("Holiday", TODAY, "2026-11-13"), timed("Stand-up", at(2026, 11, 12, 9), at(2026, 11, 12, 9, 15)), timed("Gym", at(2026, 11, 12, 6), at(2026, 11, 12, 7))];
    expect(summary(tasks, events).items).toEqual([`${time(at(2026, 11, 12, 9))} Stand-up`, `${time(at(2026, 11, 12, 11))} Call Ana`, "Buy milk", "Holiday"]);
  });

  it("names at most four", () => {
    const tasks = ["One", "Two", "Three", "Four", "Five"].map((name) => task(name, TODAY));
    const result = summary(tasks);
    expect(result.items).toEqual(["One", "Two", "Three", "Four"]);
    expect(result.tasks).toBe(5);
  });

  it("names an event that is under way, but not one that is over", () => {
    const events = [timed("Breakfast", at(2026, 11, 12, 7), at(2026, 11, 12, 8)), timed("Run", at(2026, 11, 12, 6), at(2026, 11, 12, 7))];
    expect(summary([], events).items).toEqual([`${time(at(2026, 11, 12, 7))} Breakfast`]);
  });

  it("leaves out an event from yesterday that is over by now, and keeps one that goes on", () => {
    const events = [timed("Night flight", at(2026, 11, 11, 23), at(2026, 11, 12, 5)), timed("Shift", at(2026, 11, 11, 22), at(2026, 11, 12, 10))];
    const result = summary([], events);
    expect(result.events).toBe(2);
    expect(result.items).toEqual(["Shift"]);
  });

  it("names every task without a time for a source without times of day", () => {
    expect(summary([task("Call Ana", TODAY, "11:00")], [], NOW, false).items).toEqual(["Call Ana"]);
  });

  it("says nothing for an empty day", () => {
    expect(summary([])).toEqual({ day: TODAY, tasks: 0, overdue: 0, events: 0, items: [] });
  });

  it("is for the day it is made on", () => {
    const late = at(2026, 11, 13, 0, 5);
    expect(summary([task("Due", "2026-11-13")], [], late)).toMatchObject({ day: "2026-11-13", tasks: 1 });
  });
});

describe("a line of the summary", () => {
  it("is on one line", () => {
    expect(summaryLine("  Buy\n milk  ")).toBe("Buy milk");
  });

  it("is cut at 80 characters, ending in an ellipsis", () => {
    const long = "x".repeat(100);
    const cut = summaryLine(long);
    expect(Array.from(cut)).toHaveLength(SUMMARY_LINE_LENGTH);
    expect(cut.endsWith("…")).toBe(true);
    expect(summaryLine("y".repeat(80))).toBe("y".repeat(80));
  });

  it("counts characters, not halves of an emoji", () => {
    const emoji = "🎉".repeat(85);
    const cut = summaryLine(emoji);
    expect(Array.from(cut)).toHaveLength(SUMMARY_LINE_LENGTH);
    expect(cut.startsWith("🎉".repeat(79))).toBe(true);
  });
});

describe("the summary's time", () => {
  it("is written as a time field holds it", () => {
    expect(minutesToTime(480)).toBe("08:00");
    expect(minutesToTime(0)).toBe("00:00");
    expect(minutesToTime(1439)).toBe("23:59");
    expect(minutesToTime(605)).toBe("10:05");
  });

  it("is 08:00 when the setting is not a time of day", () => {
    expect(minutesToTime(1440)).toBe("08:00");
    expect(minutesToTime(-1)).toBe("08:00");
    expect(minutesToTime(7.5)).toBe("08:00");
    expect(minutesToTime(Number.NaN)).toBe("08:00");
  });

  it("is read back from the field", () => {
    expect(timeToMinutes("08:00")).toBe(480);
    expect(timeToMinutes("23:59")).toBe(1439);
    expect(timeToMinutes("7:05")).toBe(425);
    expect(timeToMinutes("06:30:00")).toBe(390);
    for (const bad of ["", "24:00", "12:60", "noon", "12", "1230"]) expect(timeToMinutes(bad)).toBeNull();
    for (const minutes of [0, 1, 59, 480, 1439]) expect(timeToMinutes(minutesToTime(minutes))).toBe(minutes);
  });
});
