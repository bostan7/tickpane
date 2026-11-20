import { describe, expect, it } from "vitest";
import type { CalendarData, CalendarEvent } from "./backend";
import { calendarNote, mergeCalendars } from "./calendar-merge";

const event = (key: string, title: string, start: { date?: string; dateTime?: string }, editable = false): CalendarEvent => ({
  key,
  provider: key.startsWith("outlook|") ? "outlook" : "google",
  editable,
  calendarId: "c",
  calendarName: "C",
  color: null,
  title,
  start: { date: start.date ?? null, dateTime: start.dateTime ?? null, timeZone: null },
  end: { date: null, dateTime: null, timeZone: null },
  allDay: Boolean(start.date),
  location: null,
  description: null,
  recurring: false,
  tentative: false,
  hasLink: true,
});

const data = (fields: Partial<CalendarData> = {}): CalendarData => ({ events: [], state: "ok", message: null, syncedAt: 1000, ...fields });

describe("mergeCalendars", () => {
  it("is null only when both are null", () => {
    expect(mergeCalendars(null, null)).toBeNull();
    expect(mergeCalendars(data(), null)).not.toBeNull();
    expect(mergeCalendars(null, data())).not.toBeNull();
  });

  it("keeps one reading as it is", () => {
    const only = data({ state: "offline", message: "No internet.", syncedAt: 5, events: [event("a|1", "A", { dateTime: "2026-11-16T09:00:00+02:00" })] });
    expect(mergeCalendars(only, null)).toEqual(only);
    expect(mergeCalendars(null, only)).toEqual(only);
  });

  it("sorts both providers' events by start, mixing offsets and UTC", () => {
    const google = data({ events: [event("g|1", "Google 10:00", { dateTime: "2026-11-16T10:00:00+02:00" })] });
    const outlook = data({
      events: [event("outlook|c|2", "Outlook 07:30 UTC", { dateTime: "2026-11-16T07:30:00Z" }), event("outlook|c|3", "Outlook 05:00 UTC", { dateTime: "2026-11-16T05:00:00Z" })],
    });
    const titles = mergeCalendars(google, outlook)!.events.map((each) => each.title);
    expect(titles).toEqual(["Outlook 05:00 UTC", "Outlook 07:30 UTC", "Google 10:00"]);
  });

  it("keeps each event as its engine sent it: Google's may be editable, Outlook's never are", () => {
    const google = data({ events: [event("g|1", "Mine", { dateTime: "2026-11-16T10:00:00Z" }, true), event("g|2", "Theirs", { dateTime: "2026-11-16T11:00:00Z" })] });
    const outlook = data({ events: [event("outlook|c|1", "Outlook", { dateTime: "2026-11-16T09:00:00Z" })] });
    const merged = mergeCalendars(google, outlook)!.events.map((each) => [each.key, each.provider, each.editable]);
    expect(merged).toEqual([
      ["outlook|c|1", "outlook", false],
      ["g|1", "google", true],
      ["g|2", "google", false],
    ]);
  });

  it("puts all-day events before timed ones on the same day, then by title and key", () => {
    const google = data({ events: [event("g|2", "B", { date: "2026-11-16" }), event("g|1", "Timed", { dateTime: "2026-11-16T12:00:00Z" })] });
    const outlook = data({ events: [event("outlook|c|2", "A", { date: "2026-11-16" }), event("outlook|c|1", "A", { date: "2026-11-16" })] });
    const keys = mergeCalendars(google, outlook)!.events.map((each) => each.key);
    expect(keys).toEqual(["outlook|c|1", "outlook|c|2", "g|2", "g|1"]);
  });

  it("puts an earlier all-day event before a later day's events", () => {
    const merged = mergeCalendars(data({ events: [event("g|1", "Later", { dateTime: "2026-11-17T08:00:00Z" })] }), data({ events: [event("outlook|c|1", "Multi", { date: "2026-11-16" })] }));
    expect(merged!.events.map((each) => each.key)).toEqual(["outlook|c|1", "g|1"]);
  });

  it("takes the worse state", () => {
    const pairs: [CalendarData["state"], CalendarData["state"], CalendarData["state"]][] = [
      ["ok", "signedOut", "signedOut"],
      ["error", "offline", "error"],
      ["offline", "syncing", "offline"],
      ["syncing", "ok", "syncing"],
      ["ok", "off", "ok"],
      ["off", "off", "off"],
      ["off", "error", "error"],
    ];
    for (const [a, b, expected] of pairs) {
      expect(mergeCalendars(data({ state: a }), data({ state: b }))!.state).toBe(expected);
      expect(mergeCalendars(data({ state: b }), data({ state: a }))!.state).toBe(expected);
    }
  });

  it("joins both messages with their providers' names, and leaves a lone message plain", () => {
    expect(mergeCalendars(data({ message: "One." }), data({ message: "Two." }))!.message).toBe("Google Calendar: One. Outlook: Two.");
    expect(mergeCalendars(data({ message: "One." }), data())!.message).toBe("One.");
    expect(mergeCalendars(data(), data({ message: "Two." }))!.message).toBe("Two.");
    expect(mergeCalendars(data(), data())!.message).toBeNull();
  });

  it("takes the older of the two read times, ignoring a missing one", () => {
    expect(mergeCalendars(data({ syncedAt: 500 }), data({ syncedAt: 900 }))!.syncedAt).toBe(500);
    expect(mergeCalendars(data({ syncedAt: null }), data({ syncedAt: 900 }))!.syncedAt).toBe(900);
    expect(mergeCalendars(data({ syncedAt: null }), data({ syncedAt: null }))!.syncedAt).toBeNull();
  });
});

describe("calendarNote", () => {
  it("is null when nothing needs saying", () => {
    expect(calendarNote(null, null)).toBeNull();
    expect(calendarNote(data({ state: "offline", message: "x" }), data({ state: "syncing" }))).toBeNull();
  });

  it("keeps Google's wording", () => {
    expect(calendarNote(data({ state: "signedOut" }), null)).toBe("Google Calendar: sign in to Google again in Settings.");
    expect(calendarNote(data({ state: "error", message: "Broken." }), null)).toBe("Broken.");
    expect(calendarNote(data({ state: "error" }), null)).toBe("Google Calendar could not be read.");
  });

  it("says Outlook's own", () => {
    expect(calendarNote(null, data({ state: "signedOut" }))).toBe("Outlook: sign in to Microsoft again in Settings.");
    expect(calendarNote(null, data({ state: "error", message: "Bad." }))).toBe("Bad.");
    expect(calendarNote(null, data({ state: "error" }))).toBe("Outlook could not be read.");
  });

  it("joins both", () => {
    expect(calendarNote(data({ state: "signedOut" }), data({ state: "signedOut" }))).toBe(
      "Google Calendar: sign in to Google again in Settings. Outlook: sign in to Microsoft again in Settings.",
    );
  });
});
