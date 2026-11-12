import { describe, expect, it } from "vitest";
import { parseDue } from "./dates";
import type { Due } from "./todoist";

const due = (date: string, fields: Partial<Due> = {}): Due => ({ date, string: "", is_recurring: false, ...fields });

describe("a wall time with a time zone named", () => {
  it("is read as the time in that zone, in summer", () => {
    // Madrid is UTC+2 in July.
    expect(parseDue(due("2026-07-01T09:00:00", { timezone: "Europe/Madrid" }))?.at).toBe(Date.UTC(2026, 6, 1, 7, 0));
  });

  it("is read as the time in that zone, in winter", () => {
    // Madrid is UTC+1 in January.
    expect(parseDue(due("2026-01-15T09:00:00.000", { timezone: "Europe/Madrid" }))?.at).toBe(Date.UTC(2026, 0, 15, 8, 0));
  });

  it("reads a zone on the other side of the date line", () => {
    // Auckland is UTC+13 in January (summer time).
    expect(parseDue(due("2026-01-15T09:00:00", { timezone: "Pacific/Auckland" }))?.at).toBe(Date.UTC(2026, 0, 14, 20, 0));
    // New York is UTC-5 in January.
    expect(parseDue(due("2026-01-15T09:00:00", { timezone: "America/New_York" }))?.at).toBe(Date.UTC(2026, 0, 15, 14, 0));
  });

  it("takes the right offset on the day the clocks change", () => {
    // Madrid went to summer time on 29 March 2026 at 02:00 local; 10:00 that day is UTC+2.
    expect(parseDue(due("2026-03-29T10:00:00", { timezone: "Europe/Madrid" }))?.at).toBe(Date.UTC(2026, 2, 29, 8, 0));
    // And 01:00 the same day was still UTC+1.
    expect(parseDue(due("2026-03-29T01:00:00", { timezone: "Europe/Madrid" }))?.at).toBe(Date.UTC(2026, 2, 29, 0, 0));
  });

  it("is read as a floating time when the zone is not known", () => {
    const floating = new Date(2026, 6, 1, 9, 0, 0).getTime();
    expect(parseDue(due("2026-07-01T09:00:00", { timezone: "Mars/Olympus_Mons" }))?.at).toBe(floating);
    expect(parseDue(due("2026-07-01T09:00:00", { timezone: "" }))?.at).toBe(floating);
    expect(parseDue(due("2026-07-01T09:00:00", { timezone: null }))?.at).toBe(floating);
  });

  it("leaves a time that has an offset or a Z as it was", () => {
    expect(parseDue(due("2026-07-01T09:00:00+02:00", { timezone: "America/New_York" }))?.at).toBe(Date.UTC(2026, 6, 1, 7, 0));
    expect(parseDue(due("2026-07-01T07:00:00Z", { timezone: "Europe/Madrid" }))?.at).toBe(Date.UTC(2026, 6, 1, 7, 0));
  });

  it("does not touch a whole day", () => {
    expect(parseDue(due("2026-07-01", { timezone: "Europe/Madrid" }))).toEqual({ day: "2026-07-01", at: null });
  });
});
