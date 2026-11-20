import { describe, expect, it, vi } from "vitest";

// The PC's zone for these tests: Romania, which has daylight saving. Hoisted, so that it is set before
// dates.ts builds its time formats. No Node typings in this project, hence the cast.
vi.hoisted(() => {
  (globalThis as unknown as { process: { env: Record<string, string> } }).process.env.TZ = "Europe/Bucharest";
});

import type { CalendarEvent } from "./backend";
import { formatTime } from "./dates";
import { eventDays, eventsByDay, eventsOnDay, safeColor, spanOf, whenInWords } from "./events";

let nextKey = 1;

function event(fields: Partial<CalendarEvent> & { from?: string; to?: string }): CalendarEvent {
  const { from, to, ...rest } = fields;
  const isDate = (text?: string) => text !== undefined && text.length === 10;
  const time = (text?: string) => (text === undefined ? { date: null, dateTime: null, timeZone: null } : isDate(text) ? { date: text, dateTime: null, timeZone: null } : { date: null, dateTime: text, timeZone: null });
  return {
    key: `cal|${nextKey++}`,
    provider: "google",
    editable: false,
    calendarId: "cal",
    calendarName: "Personal",
    color: null,
    title: "Event",
    start: time(from),
    end: time(to),
    allDay: isDate(from),
    location: null,
    description: null,
    recurring: false,
    tentative: false,
    hasLink: false,
    ...rest,
  };
}

// Thursday 12 November 2026, noon in Bucharest (UTC+2 in November).
const NOW = new Date(2026, 10, 12, 12, 0, 0);
const at = (y: number, m: number, d: number, h: number, min = 0) => new Date(y, m - 1, d, h, min).getTime();

describe("the test zone", () => {
  it("is Bucharest, with daylight saving", () => {
    expect(new Date(2026, 6, 1).getTimezoneOffset()).toBe(-180);
    expect(new Date(2026, 10, 1).getTimezoneOffset()).toBe(-120);
  });
});

describe("all-day events", () => {
  it("show on the one day when the end is the day after", () => {
    const e = event({ from: "2026-11-12", to: "2026-11-13", title: "Holiday" });
    expect(eventDays(e)).toEqual(["2026-11-12"]);
    const rows = eventsOnDay([e], "2026-11-12", NOW);
    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({ chip: "All day", top: true, past: false, title: "Holiday" });
    expect(eventsOnDay([e], "2026-11-13", NOW)).toEqual([]);
    expect(eventsOnDay([e], "2026-11-11", NOW)).toEqual([]);
  });

  it("show on every day from the start to the day before the end", () => {
    const e = event({ from: "2026-11-12", to: "2026-11-15" });
    expect(eventDays(e)).toEqual(["2026-11-12", "2026-11-13", "2026-11-14"]);
    for (const day of ["2026-11-12", "2026-11-13", "2026-11-14"]) expect(eventsOnDay([e], day, NOW)[0].chip).toBe("All day");
    expect(eventsOnDay([e], "2026-11-15", NOW)).toEqual([]);
  });

  it("run over a month end", () => {
    const e = event({ from: "2026-11-29", to: "2026-12-02" });
    expect(eventDays(e)).toEqual(["2026-11-29", "2026-11-30", "2026-12-01"]);
  });

  it("without an end, or with one that is not after the start, take one day", () => {
    expect(eventDays(event({ from: "2026-11-12" }))).toEqual(["2026-11-12"]);
    expect(eventDays(event({ from: "2026-11-12", to: "2026-11-12" }))).toEqual(["2026-11-12"]);
    expect(eventDays(event({ from: "2026-11-12", to: "2026-11-10" }))).toEqual(["2026-11-12"]);
  });

  it("are never past on their day", () => {
    const e = event({ from: "2026-11-12", to: "2026-11-13" });
    expect(eventsOnDay([e], "2026-11-12", new Date(2026, 10, 12, 23, 59))[0].past).toBe(false);
  });
});

describe("timed events", () => {
  it("show the local time of an event given in another zone", () => {
    // 09:00 in New York in November (UTC-5) is 14:00 UTC, 16:00 in Bucharest.
    const e = event({ from: "2026-11-12T09:00:00-05:00", to: "2026-11-12T10:00:00-05:00" });
    const rows = eventsOnDay([e], "2026-11-12", NOW);
    expect(rows).toHaveLength(1);
    expect(rows[0].chip).toBe(`${formatTime(at(2026, 11, 12, 16))}–${formatTime(at(2026, 11, 12, 17))}`);
    expect(rows[0].top).toBe(false);
  });

  it("move to the next local day when the zone says so", () => {
    // 20:00 in New York is 01:00 the next day in Bucharest.
    const e = event({ from: "2026-11-12T20:00:00-05:00", to: "2026-11-12T21:00:00-05:00" });
    expect(eventsOnDay([e], "2026-11-12", NOW)).toEqual([]);
    expect(eventsOnDay([e], "2026-11-13", NOW)).toHaveLength(1);
  });

  it("read Z and offsets alike", () => {
    const utc = event({ from: "2026-11-12T08:00:00Z", to: "2026-11-12T09:30:00Z" });
    const plus = event({ from: "2026-11-12T10:00:00+02:00", to: "2026-11-12T11:30:00+02:00" });
    const a = eventsOnDay([utc], "2026-11-12", NOW)[0].chip;
    const b = eventsOnDay([plus], "2026-11-12", NOW)[0].chip;
    expect(a).toBe(b);
    expect(a).toBe(`${formatTime(at(2026, 11, 12, 10))}–${formatTime(at(2026, 11, 12, 11, 30))}`);
  });

  it("keep their local time across the daylight saving change (a weekly 10:00)", () => {
    // The last Sunday of October 2026 is the 25th: UTC+3 before it, UTC+2 after.
    const before = event({ from: "2026-10-20T10:00:00+03:00", to: "2026-10-20T11:00:00+03:00" });
    const after = event({ from: "2026-11-03T10:00:00+02:00", to: "2026-11-03T11:00:00+02:00" });
    const expected = `${formatTime(at(2026, 11, 3, 10))}–${formatTime(at(2026, 11, 3, 11))}`;
    expect(eventsOnDay([before], "2026-10-20", NOW)[0].chip).toBe(expected);
    expect(eventsOnDay([after], "2026-11-03", NOW)[0].chip).toBe(expected);
  });

  it("take the right local day on the night the clocks change", () => {
    // 23:30 UTC on the 24th is 02:30 (+03:00) on the 25th in Bucharest; the clocks go back at 04:00 that night.
    const e = event({ from: "2026-10-24T23:30:00Z", to: "2026-10-25T00:30:00Z" });
    expect(eventDays(e)).toEqual(["2026-10-25"]);
  });

  it("across midnight, say where it starts, where it ends and what lies between", () => {
    const e = event({ from: "2026-11-12T22:00:00+02:00", to: "2026-11-13T02:00:00+02:00" });
    expect(eventDays(e)).toEqual(["2026-11-12", "2026-11-13"]);
    const first = eventsOnDay([e], "2026-11-12", NOW)[0];
    expect(first).toMatchObject({ chip: `${formatTime(at(2026, 11, 12, 22))} →`, top: false });
    const last = eventsOnDay([e], "2026-11-13", NOW)[0];
    expect(last).toMatchObject({ chip: `until ${formatTime(at(2026, 11, 13, 2))}`, top: true });
  });

  it("over three days show 'all day' in between, at the top", () => {
    const e = event({ from: "2026-11-12T18:00:00+02:00", to: "2026-11-14T09:00:00+02:00" });
    expect(eventDays(e)).toEqual(["2026-11-12", "2026-11-13", "2026-11-14"]);
    expect(eventsOnDay([e], "2026-11-13", NOW)[0]).toMatchObject({ chip: "all day", top: true });
    expect(eventsOnDay([e], "2026-11-14", NOW)[0]).toMatchObject({ chip: `until ${formatTime(at(2026, 11, 14, 9))}`, top: true });
  });

  it("do not touch the next day when they end exactly at midnight", () => {
    const e = event({ from: "2026-11-12T22:00:00+02:00", to: "2026-11-13T00:00:00+02:00" });
    expect(eventDays(e)).toEqual(["2026-11-12"]);
    expect(eventsOnDay([e], "2026-11-13", NOW)).toEqual([]);
    expect(eventsOnDay([e], "2026-11-12", NOW)[0].chip).toBe(`${formatTime(at(2026, 11, 12, 22))}–${formatTime(at(2026, 11, 13, 0))}`);
  });

  it("with no length show the start only", () => {
    const same = event({ from: "2026-11-12T15:00:00+02:00", to: "2026-11-12T15:00:00+02:00" });
    const none = event({ from: "2026-11-12T15:00:00+02:00" });
    for (const e of [same, none]) {
      expect(eventsOnDay([e], "2026-11-12", NOW)[0].chip).toBe(formatTime(at(2026, 11, 12, 15)));
      expect(eventDays(e)).toEqual(["2026-11-12"]);
    }
  });

  it("stay on today, muted, once they have ended", () => {
    const over = event({ from: "2026-11-12T09:00:00+02:00", to: "2026-11-12T10:00:00+02:00" });
    const running = event({ from: "2026-11-12T11:00:00+02:00", to: "2026-11-12T13:00:00+02:00" });
    const coming = event({ from: "2026-11-12T14:00:00+02:00", to: "2026-11-12T15:00:00+02:00" });
    const rows = eventsOnDay([coming, running, over], "2026-11-12", NOW);
    expect(rows.map((row) => row.past)).toEqual([true, false, false]);
    expect(rows[0].event).toBe(over);
  });

  it("count a moment in the past as past", () => {
    const e = event({ from: "2026-11-12T11:59:00+02:00" });
    expect(eventsOnDay([e], "2026-11-12", NOW)[0].past).toBe(true);
    const later = event({ from: "2026-11-12T12:01:00+02:00" });
    expect(eventsOnDay([later], "2026-11-12", NOW)[0].past).toBe(false);
  });
});

describe("events outside the shown days", () => {
  const events = [
    event({ from: "2026-11-05T10:00:00+02:00", to: "2026-11-05T11:00:00+02:00" }),
    event({ from: "2026-11-20", to: "2026-11-21" }),
    event({ from: "2026-11-20T10:00:00+02:00", to: "2026-11-20T11:00:00+02:00" }),
  ];

  it("are ignored", () => {
    expect(eventsOnDay(events, "2026-11-12", NOW)).toEqual([]);
    expect(eventsByDay(events, ["2026-11-12", "2026-11-13", "2026-11-14"], NOW).size).toBe(0);
  });

  it("are found on their own days", () => {
    const byDay = eventsByDay(events, ["2026-11-19", "2026-11-20", "2026-11-21"], NOW);
    expect([...byDay.keys()]).toEqual(["2026-11-20"]);
    expect(byDay.get("2026-11-20")).toHaveLength(2);
  });

  it("an event that cannot be read is ignored", () => {
    const bad = event({ from: "garbage" });
    bad.start = { date: null, dateTime: "not a time", timeZone: null };
    expect(eventDays(bad)).toEqual([]);
    expect(eventsOnDay([bad], "2026-11-12", NOW)).toEqual([]);
    expect(whenInWords(bad, "2026-11-12")).toBe("");
  });
});

describe("spanOf", () => {
  it("gives an all-day event's days and no instants", () => {
    expect(spanOf(event({ from: "2026-11-12", to: "2026-11-15" }))).toEqual({ allDay: true, firstDay: "2026-11-12", lastDay: "2026-11-14", startAt: null, endAt: null });
    // An end missing or not after the start: one day.
    expect(spanOf(event({ from: "2026-11-12" }))).toMatchObject({ firstDay: "2026-11-12", lastDay: "2026-11-12" });
    expect(spanOf(event({ from: "2026-11-12", to: "2026-11-12" }))).toMatchObject({ firstDay: "2026-11-12", lastDay: "2026-11-12" });
  });

  it("gives a timed event's instants and the local days it touches", () => {
    expect(spanOf(event({ from: "2026-11-12T22:00:00+02:00", to: "2026-11-13T02:00:00+02:00" }))).toEqual({
      allDay: false,
      firstDay: "2026-11-12",
      lastDay: "2026-11-13",
      startAt: at(2026, 11, 12, 22),
      endAt: at(2026, 11, 13, 2),
    });
    // An end at midnight exactly does not touch the next day.
    expect(spanOf(event({ from: "2026-11-12T22:00:00+02:00", to: "2026-11-13T00:00:00+02:00" }))?.lastDay).toBe("2026-11-12");
    // In UTC, read in the PC's zone: 23:30 UTC is 01:30 the next day in Bucharest.
    expect(spanOf(event({ from: "2026-11-12T23:30:00Z", to: "2026-11-13T00:30:00Z" }))).toMatchObject({ firstDay: "2026-11-13", lastDay: "2026-11-13" });
  });

  it("makes an event with no end, or one not after its start, a moment", () => {
    for (const to of [undefined, "2026-11-12T09:00:00+02:00", "2026-11-12T08:00:00+02:00"]) {
      expect(spanOf(event({ from: "2026-11-12T09:00:00+02:00", to }))).toEqual({ allDay: false, firstDay: "2026-11-12", lastDay: "2026-11-12", startAt: at(2026, 11, 12, 9), endAt: at(2026, 11, 12, 9) });
    }
  });

  it("is null when the start cannot be read", () => {
    const bad = event({});
    bad.start = { date: null, dateTime: "not a time", timeZone: null };
    expect(spanOf(bad)).toBeNull();
    expect(spanOf(event({}))).toBeNull();
  });
});

describe("the order of a day", () => {
  it("lists all-day and continuing events first by title, then timed ones by start, then by title", () => {
    const events = [
      event({ title: "Standup", from: "2026-11-12T09:00:00+02:00", to: "2026-11-12T09:15:00+02:00" }),
      event({ title: "Beta", from: "2026-11-12T09:00:00+02:00", to: "2026-11-12T10:00:00+02:00" }),
      event({ title: "Alpha", from: "2026-11-12T09:00:00+02:00", to: "2026-11-12T10:00:00+02:00" }),
      event({ title: "Lunch", from: "2026-11-12T13:00:00+02:00", to: "2026-11-12T14:00:00+02:00" }),
      event({ title: "Zebra day", from: "2026-11-12", to: "2026-11-13" }),
      event({ title: "Conference", from: "2026-11-11T09:00:00+02:00", to: "2026-11-12T17:00:00+02:00" }),
      event({ title: "Apple day", from: "2026-11-12", to: "2026-11-13" }),
      event({ title: "Early", from: "2026-11-12T07:30:00+02:00", to: "2026-11-12T08:00:00+02:00" }),
    ];
    expect(eventsOnDay(events, "2026-11-12", NOW).map((row) => row.title)).toEqual([
      "Apple day",
      "Conference",
      "Zebra day",
      "Early",
      "Alpha",
      "Beta",
      "Standup",
      "Lunch",
    ]);
  });
});

describe("rows", () => {
  it("carry a calendar colour only when it is #rrggbb", () => {
    expect(eventsOnDay([event({ from: "2026-11-12", color: "#1a73e8" })], "2026-11-12", NOW)[0].color).toBe("#1a73e8");
    for (const bad of ["red", "#fff", "#1a73e8ff", "url(x)", "#1a73e8; x", "", null]) {
      expect(eventsOnDay([event({ from: "2026-11-12", color: bad })], "2026-11-12", NOW)[0].color).toBeNull();
    }
    expect(safeColor(undefined)).toBeNull();
  });

  it("carry the tentative mark and the title", () => {
    const row = eventsOnDay([event({ from: "2026-11-12", tentative: true, title: "Maybe" })], "2026-11-12", NOW)[0];
    expect(row).toMatchObject({ tentative: true, title: "Maybe" });
  });
});

describe("whenInWords", () => {
  const today = "2026-11-12";
  const day = (d: string) => new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" }).format(new Date(`${d}T12:00:00`));

  it("words a timed event on one day", () => {
    const e = event({ from: "2026-11-12T10:00:00+02:00", to: "2026-11-12T11:00:00+02:00" });
    expect(whenInWords(e, today)).toBe(`${day("2026-11-12")}, ${formatTime(at(2026, 11, 12, 10))}–${formatTime(at(2026, 11, 12, 11))}`);
  });

  it("words a moment, an all-day event and a run of days", () => {
    expect(whenInWords(event({ from: "2026-11-12T10:00:00+02:00" }), today)).toBe(`${day("2026-11-12")}, ${formatTime(at(2026, 11, 12, 10))}`);
    expect(whenInWords(event({ from: "2026-11-12", to: "2026-11-13" }), today)).toBe(`${day("2026-11-12")}, all day`);
    expect(whenInWords(event({ from: "2026-11-12", to: "2026-11-15" }), today)).toBe(`${day("2026-11-12")} – ${day("2026-11-14")}, all day`);
  });

  it("words an event that crosses midnight", () => {
    const e = event({ from: "2026-11-12T22:00:00+02:00", to: "2026-11-13T02:00:00+02:00" });
    expect(whenInWords(e, today)).toBe(`${day("2026-11-12")} ${formatTime(at(2026, 11, 12, 22))} – ${day("2026-11-13")} ${formatTime(at(2026, 11, 13, 2))}`);
  });

  it("adds the year for another year", () => {
    expect(whenInWords(event({ from: "2027-01-05", to: "2027-01-06" }), today)).toContain("2027");
    expect(whenInWords(event({ from: "2026-12-05", to: "2026-12-06" }), today)).not.toContain("2026");
  });
});
