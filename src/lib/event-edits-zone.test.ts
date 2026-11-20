import { describe, expect, it, vi } from "vitest";

// The PC's zone for these tests: New York, which is behind UTC and has daylight
// saving (it ends on 1 November 2026 and begins on 8 March 2026). Hoisted, so
// that it is set before dates.ts builds its time formats. No Node typings in
// this project, hence the cast.
vi.hoisted(() => {
  (globalThis as unknown as { process: { env: Record<string, string> } }).process.env.TZ = "America/New_York";
});

import type { CalendarEvent, EventTime } from "./backend";
import { checkDraft, draftOf, editOf, moveToDay, timesOf, type EventDraft } from "./event-edits";

const ZONE = "America/New_York";
const time = (dateTime: string, timeZone: string | null = null): EventTime => ({ date: null, dateTime, timeZone });

function event(start: EventTime, end: EventTime): CalendarEvent {
  return {
    key: "cal|1",
    provider: "google",
    editable: true,
    calendarId: "cal",
    calendarName: "Personal",
    color: null,
    title: "Dentist",
    start,
    end,
    allDay: false,
    location: null,
    description: null,
    recurring: false,
    tentative: false,
    hasLink: true,
  };
}

const draft = (fields: Partial<EventDraft>): EventDraft => ({ title: "Dentist", day: "2026-11-16", allDay: false, start: "09:00", end: "10:00", lastDay: "2026-11-16", ...fields });

describe("the test zone", () => {
  it("is New York, with daylight saving", () => {
    expect(new Date(2026, 6, 1).getTimezoneOffset()).toBe(240);
    expect(new Date(2026, 10, 16).getTimezoneOffset()).toBe(300);
  });
});

describe("written offsets", () => {
  it("are those of the day the event is on", () => {
    expect(timesOf(draft({}), ZONE)).toEqual({ start: time("2026-11-16T09:00:00-05:00", ZONE), end: time("2026-11-16T10:00:00-05:00", ZONE) });
    expect(timesOf(draft({ day: "2026-10-20", lastDay: "2026-10-20" }), ZONE)?.start).toEqual(time("2026-10-20T09:00:00-04:00", ZONE));
  });

  it("keep a late evening on its own day, though in UTC it is the next one", () => {
    const times = timesOf(draft({ start: "21:00", end: "23:30" }), ZONE)!;
    expect(times.start.dateTime).toBe("2026-11-16T21:00:00-05:00");
    expect(new Date(times.start.dateTime!).toISOString()).toBe("2026-11-17T02:00:00.000Z");
    expect(draftOf(event(time("2026-11-17T02:00:00Z"), time("2026-11-17T04:30:00Z")))).toMatchObject({ day: "2026-11-16", start: "21:00", end: "23:30" });
  });

  it("follow an evening to after midnight onto the next day", () => {
    expect(timesOf(draft({ start: "22:00", end: "01:00" }), ZONE)?.end.dateTime).toBe("2026-11-17T01:00:00-05:00");
  });
});

describe("the clocks changing", () => {
  it("refuse a time the clocks skip", () => {
    expect(checkDraft(draft({ day: "2026-03-08", lastDay: "2026-03-08", start: "02:30", end: "04:00" }))).toMatch(/^There is no 02:30 on .+ here: the clocks go forward\.$/);
    expect(timesOf(draft({ day: "2026-03-08", lastDay: "2026-03-08", start: "02:30", end: "04:00" }), ZONE)).toBeNull();
    expect(checkDraft(draft({ day: "2026-03-08", lastDay: "2026-03-08", start: "01:00", end: "02:15" }))).toMatch(/^There is no 02:15 on /);
    expect(checkDraft(draft({ day: "2026-03-08", lastDay: "2026-03-08", start: "01:00", end: "03:00" }))).toBeNull();
  });

  it("keep the local time when an event moves across them, and its length", () => {
    const before = event(time("2026-10-30T09:00:00-04:00"), time("2026-10-30T10:00:00-04:00"));
    expect(moveToDay(before, "2026-11-02", ZONE)).toEqual({ start: time("2026-11-02T09:00:00-05:00", ZONE), end: time("2026-11-02T10:00:00-05:00", ZONE) });
    // An evening of three hours moved onto the night the clocks go forward still lasts three hours.
    const evening = event(time("2026-03-01T23:00:00-05:00"), time("2026-03-02T02:00:00-05:00"));
    const moved = moveToDay(evening, "2026-03-07", ZONE)!;
    expect(moved.start?.dateTime).toBe("2026-03-07T23:00:00-05:00");
    expect(moved.end?.dateTime).toBe("2026-03-08T03:00:00-04:00");
  });
});

describe("an event fixed to another zone", () => {
  // 15:00 in Paris is 09:00 in New York in the middle of November.
  const paris = event(time("2026-11-16T15:00:00+01:00", "Europe/Paris"), time("2026-11-16T16:00:00+01:00", "Europe/Paris"));

  it("shows in local time", () => {
    expect(draftOf(paris)).toMatchObject({ day: "2026-11-16", start: "09:00", end: "10:00" });
  });

  it("moves at the local time and keeps its own zone", () => {
    expect(moveToDay(paris, "2026-11-17", ZONE)).toEqual({ start: time("2026-11-17T09:00:00-05:00", "Europe/Paris"), end: time("2026-11-17T10:00:00-05:00", "Europe/Paris") });
  });

  it("keeps its own zone when its times are changed in the form", () => {
    expect(editOf(paris, { ...draftOf(paris), start: "08:00" }, ZONE)).toEqual({ start: time("2026-11-16T08:00:00-05:00", "Europe/Paris"), end: time("2026-11-16T10:00:00-05:00", "Europe/Paris") });
  });
});
