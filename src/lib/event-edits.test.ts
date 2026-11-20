// The event form's rules in whatever time zone the PC running the tests is in:
// every expectation about a time is built from `new Date(y, m, d, h, min)`, the
// local moment, so these hold in any zone. event-edits-zone.test.ts checks the
// written offsets in one fixed zone with daylight saving.

import { describe, expect, it } from "vitest";
import type { CalendarEvent, EventTime } from "./backend";
import { addDays, formatDay, formatTime } from "./dates";
import {
  BLOCK_MINUTES,
  END_BEFORE_START,
  MAX_DAYS,
  MAX_TITLE,
  NAME_TOO_LONG,
  NO_DAY,
  NO_NAME,
  NO_TIMES,
  NO_TITLE,
  TOO_LONG,
  UNCLEAR_TIME,
  blankDraft,
  checkDraft,
  draftForTask,
  draftOf,
  editOf,
  eventAddedSummary,
  eventChangeSummary,
  eventDeleteSummary,
  eventMoveSummary,
  isDay,
  localDateTime,
  localZone,
  moveToDay,
  newEventOf,
  offsetText,
  readOnlyReason,
  timesOf,
  typedClock,
  undoEditOf,
  withDay,
  type EventDraft,
} from "./event-edits";
import { dayInWords } from "./events";
import type { Due, Task } from "./todoist";

const ZONE = "Test/Zone";
const TODAY = "2026-11-16";

/** A local moment, in November 2026 unless said otherwise (no zone changes its clocks then, in the daytime). */
const local = (day: number, hour: number, minute = 0, month = 11) => new Date(2026, month - 1, day, hour, minute);
const timedAt = (date: Date, timeZone: string | null = null): EventTime => ({ date: null, dateTime: localDateTime(date), timeZone });
const dated = (date: string): EventTime => ({ date, dateTime: null, timeZone: null });
const instant = (time: EventTime | undefined) => (time?.dateTime ? new Date(time.dateTime).getTime() : null);

function event(fields: Partial<CalendarEvent> = {}): CalendarEvent {
  return {
    key: "cal|1",
    provider: "google",
    editable: true,
    calendarId: "cal",
    calendarName: "Personal",
    color: null,
    title: "Dentist",
    start: timedAt(local(16, 9)),
    end: timedAt(local(16, 10)),
    allDay: false,
    location: null,
    description: null,
    recurring: false,
    tentative: false,
    hasLink: true,
    ...fields,
  };
}

const allDayEvent = (from: string, to: string, fields: Partial<CalendarEvent> = {}) => event({ start: dated(from), end: dated(to), allDay: true, ...fields });

function draft(fields: Partial<EventDraft> = {}): EventDraft {
  return { title: "Dentist", day: TODAY, allDay: false, start: "09:00", end: "10:00", lastDay: TODAY, ...fields };
}

describe("the PC's time zone and how a moment is written", () => {
  it("names the zone Intl knows, or nothing", () => {
    const zone = localZone();
    expect(zone === null || zone === Intl.DateTimeFormat().resolvedOptions().timeZone).toBe(true);
  });

  it("writes offsets the way RFC 3339 does", () => {
    expect(offsetText(120)).toBe("+02:00");
    expect(offsetText(0)).toBe("+00:00");
    expect(offsetText(-300)).toBe("-05:00");
    expect(offsetText(330)).toBe("+05:30");
    expect(offsetText(-570)).toBe("-09:30");
    expect(offsetText(825)).toBe("+13:45");
  });

  it("writes a local moment with its wall-clock time and this zone's offset, and reads back the same instant", () => {
    const moment = local(16, 9, 30);
    const text = localDateTime(moment);
    expect(text.startsWith("2026-11-16T09:30:00")).toBe(true);
    expect(text.slice(19)).toBe(offsetText(-moment.getTimezoneOffset()));
    expect(new Date(text).getTime()).toBe(moment.getTime());
  });

  it("knows a real day from a made-up one", () => {
    expect(isDay("2026-11-16")).toBe(true);
    expect(isDay("2028-02-29")).toBe(true);
    expect(isDay("2026-02-29")).toBe(false);
    expect(isDay("2026-13-01")).toBe(false);
    expect(isDay("2026-1-01")).toBe(false);
    expect(isDay("")).toBe(false);
  });

  it("reads a typed time the way the task editor does", () => {
    expect(typedClock("9")).toBe("09:00");
    expect(typedClock("9:30")).toBe("09:30");
    expect(typedClock("1430")).toBe("14:30");
    expect(typedClock("2:30 pm")).toBe("14:30");
    expect(typedClock(" 23.05 ")).toBe("23:05");
    expect(typedClock("soon")).toBe("soon");
    expect(typedClock("  ")).toBe("");
  });
});

describe("checkDraft", () => {
  it("accepts a plain event", () => {
    expect(checkDraft(draft())).toBeNull();
    expect(checkDraft(draft({ allDay: true }))).toBeNull();
  });

  it("needs a name of at most 1024 characters, counted as the backend counts them", () => {
    expect(checkDraft(draft({ title: "" }))).toBe(NO_NAME);
    expect(checkDraft(draft({ title: "   " }))).toBe(NO_NAME);
    expect(NO_NAME).toBe("Give the event a name.");
    expect(checkDraft(draft({ title: "a".repeat(MAX_TITLE) }))).toBeNull();
    expect(checkDraft(draft({ title: "a".repeat(MAX_TITLE + 1) }))).toBe(NAME_TOO_LONG);
    expect(NAME_TOO_LONG).toBe("That name is too long.");
    // An emoji is two UTF-16 units but one character.
    expect(checkDraft(draft({ title: "😀".repeat(MAX_TITLE) }))).toBeNull();
    // The spaces around the name are not counted: they are trimmed.
    expect(checkDraft(draft({ title: `  ${"a".repeat(MAX_TITLE)}  ` }))).toBeNull();
  });

  it("needs a real day", () => {
    expect(checkDraft(draft({ day: "" }))).toBe(NO_DAY);
    expect(checkDraft(draft({ day: "2026-02-30" }))).toBe(NO_DAY);
  });

  it("needs a last day that is not before the first, at most 366 days in all", () => {
    expect(checkDraft(draft({ allDay: true, lastDay: "2026-11-15" }))).toBe(END_BEFORE_START);
    expect(END_BEFORE_START).toBe("The end must be after the start.");
    expect(checkDraft(draft({ allDay: true, lastDay: "" }))).toBe(END_BEFORE_START);
    expect(checkDraft(draft({ allDay: true, lastDay: addDays(TODAY, MAX_DAYS - 1) }))).toBeNull();
    expect(checkDraft(draft({ allDay: true, lastDay: addDays(TODAY, MAX_DAYS) }))).toBe(TOO_LONG);
  });

  it("needs both times, written HH:MM, the end after the start", () => {
    expect(checkDraft(draft({ start: "" }))).toBe(NO_TIMES);
    expect(checkDraft(draft({ end: " " }))).toBe(NO_TIMES);
    expect(checkDraft(draft({ start: "9:00" }))).toBe(UNCLEAR_TIME);
    expect(checkDraft(draft({ end: "24:00" }))).toBe(UNCLEAR_TIME);
    expect(checkDraft(draft({ end: "10:60" }))).toBe(UNCLEAR_TIME);
    expect(checkDraft(draft({ end: "09:00" }))).toBe(END_BEFORE_START);
    // An end earlier on the clock is after midnight.
    expect(checkDraft(draft({ start: "22:00", end: "01:30" }))).toBeNull();
  });

  it("does not look at the times of an all-day event, nor at the last day of a timed one", () => {
    expect(checkDraft(draft({ allDay: true, start: "", end: "nonsense" }))).toBeNull();
    expect(checkDraft(draft({ lastDay: "" }))).toBeNull();
  });
});

describe("timesOf", () => {
  it("gives an all-day event dates, the end the day after the last day, with all three keys", () => {
    expect(timesOf(draft({ allDay: true }), ZONE)).toEqual({ start: dated("2026-11-16"), end: dated("2026-11-17") });
    expect(timesOf(draft({ allDay: true, lastDay: "2026-11-18" }), ZONE)).toEqual({ start: dated("2026-11-16"), end: dated("2026-11-19") });
    // Across the end of a month and a year.
    expect(timesOf(draft({ allDay: true, day: "2026-12-31", lastDay: "2026-12-31" }), ZONE)?.end).toEqual(dated("2027-01-01"));
  });

  it("gives a timed event its local times with their offset and the zone", () => {
    const times = timesOf(draft({ start: "09:00", end: "10:30" }), ZONE)!;
    expect(times.start).toEqual({ date: null, dateTime: localDateTime(local(16, 9)), timeZone: ZONE });
    expect(times.end).toEqual({ date: null, dateTime: localDateTime(local(16, 10, 30)), timeZone: ZONE });
    expect(instant(times.start)).toBe(local(16, 9).getTime());
    expect(instant(times.end)).toBe(local(16, 10, 30).getTime());
  });

  it("leaves the zone out when it is not known", () => {
    expect(timesOf(draft(), null)?.start.timeZone).toBeNull();
  });

  it("puts an end earlier on the clock on the next day", () => {
    const times = timesOf(draft({ start: "22:00", end: "01:30" }), ZONE)!;
    expect(instant(times.start)).toBe(local(16, 22).getTime());
    expect(instant(times.end)).toBe(local(17, 1, 30).getTime());
    expect(times.end.dateTime?.startsWith("2026-11-17T01:30:00")).toBe(true);
  });

  it("gives nothing for a draft with a problem", () => {
    expect(timesOf(draft({ end: "09:00" }), ZONE)).toBeNull();
    expect(timesOf(draft({ allDay: true, lastDay: "2026-11-01" }), ZONE)).toBeNull();
    expect(timesOf(draft({ day: "nope" }), ZONE)).toBeNull();
  });
});

describe("newEventOf", () => {
  it("is the draft on the chosen calendar, its name trimmed", () => {
    const added = newEventOf(draft({ title: "  Dentist  " }), "work@example.com", ZONE);
    expect(added).toEqual({ calendarId: "work@example.com", title: "Dentist", ...timesOf(draft(), ZONE) });
  });

  it("is nothing for a draft with a problem", () => {
    expect(newEventOf(draft({ title: "" }), "cal", ZONE)).toBeNull();
    expect(newEventOf(draft({ end: "08:00", start: "08:00" }), "cal", ZONE)).toBeNull();
  });
});

describe("draftOf", () => {
  it("reads an all-day event's first and last day, with times ready in case it becomes a timed one", () => {
    expect(draftOf(allDayEvent("2026-11-16", "2026-11-17"))).toEqual({ title: "Dentist", day: "2026-11-16", allDay: true, start: "09:00", end: "10:00", lastDay: "2026-11-16" });
    expect(draftOf(allDayEvent("2026-11-16", "2026-11-19"))).toMatchObject({ day: "2026-11-16", lastDay: "2026-11-18" });
    // An end that is missing or not after the start: one day.
    expect(draftOf(allDayEvent("2026-11-16", "2026-11-16")).lastDay).toBe("2026-11-16");
  });

  it("reads a timed event in local time, whatever offset it was written with", () => {
    expect(draftOf(event())).toEqual({ title: "Dentist", day: "2026-11-16", allDay: false, start: "09:00", end: "10:00", lastDay: "2026-11-16" });
    const utc = event({ start: { date: null, dateTime: local(16, 14, 15).toISOString(), timeZone: "UTC" }, end: { date: null, dateTime: local(16, 15).toISOString(), timeZone: "UTC" } });
    expect(draftOf(utc)).toMatchObject({ day: "2026-11-16", start: "14:15", end: "15:00" });
  });

  it("reads an event without an end as ending when it starts", () => {
    expect(draftOf(event({ end: { date: null, dateTime: null, timeZone: null } }))).toMatchObject({ start: "09:00", end: "09:00" });
  });

  it("round-trips: the times of an event's own draft are the event's", () => {
    const times = timesOf(draftOf(event()), ZONE)!;
    expect(instant(times.start)).toBe(instant(event().start));
    expect(instant(times.end)).toBe(instant(event().end));
  });
});

describe("withDay", () => {
  it("moves the last day along, so an all-day event keeps its length", () => {
    expect(withDay(draft({ allDay: true, lastDay: "2026-11-18" }), "2026-11-20")).toMatchObject({ day: "2026-11-20", lastDay: "2026-11-22" });
    expect(withDay(draft(), "2026-11-20")).toMatchObject({ day: "2026-11-20", lastDay: "2026-11-20" });
  });

  it("leaves the last day alone while the day is not a real one yet", () => {
    expect(withDay(draft({ lastDay: "2026-11-18" }), "")).toMatchObject({ day: "", lastDay: "2026-11-18" });
  });
});

describe("draftForTask", () => {
  const task = (content: string, due: Partial<Due> | null): Pick<Task, "content" | "due"> => ({
    content,
    due: due ? { date: "", string: "", is_recurring: false, ...due } : null,
  });

  it("takes the task's day and time, for half an hour", () => {
    expect(BLOCK_MINUTES).toBe(30);
    expect(draftForTask(task("Write the report", { date: "2026-11-18T14:00:00" }), TODAY, local(16, 10, 7))).toEqual({
      title: "Write the report",
      day: "2026-11-18",
      allDay: false,
      start: "14:00",
      end: "14:30",
      lastDay: "2026-11-18",
    });
  });

  it("takes the next half hour from now for a task without a time", () => {
    expect(draftForTask(task("Call mum", null), TODAY, local(16, 10, 7))).toMatchObject({ day: TODAY, start: "10:30", end: "11:00" });
    expect(draftForTask(task("Call mum", { date: TODAY }), TODAY, local(16, 10, 30))).toMatchObject({ day: TODAY, start: "11:00", end: "11:30" });
    expect(draftForTask(task("Call mum", { date: TODAY }), TODAY, local(16, 10, 0))).toMatchObject({ start: "10:30", end: "11:00" });
    expect(draftForTask(task("Call mum", { date: "2026-11-20" }), TODAY, local(16, 15, 45))).toMatchObject({ day: "2026-11-20", start: "16:00", end: "16:30" });
  });

  it("puts an overdue task on today, at the next half hour", () => {
    expect(draftForTask(task("Pay the bill", { date: "2026-11-12T09:00:00" }), TODAY, local(16, 13, 20))).toMatchObject({ day: TODAY, start: "13:30", end: "14:00", lastDay: TODAY });
  });

  it("goes to tomorrow just before midnight", () => {
    expect(draftForTask(task("Late call", null), TODAY, local(16, 23, 40))).toMatchObject({ day: "2026-11-17", start: "00:00", end: "00:30", lastDay: "2026-11-17" });
  });

  it("runs past midnight for a task at 23:30", () => {
    const made = draftForTask(task("Night shift", { date: "2026-11-16T23:30:00" }), TODAY, local(16, 9));
    expect(made).toMatchObject({ start: "23:30", end: "00:00" });
    expect(instant(timesOf(made, ZONE)?.end)).toBe(local(17, 0).getTime());
  });

  it("uses the name as plain text", () => {
    expect(draftForTask(task("**Read** [the paper](https://example.com)", null), TODAY, local(16, 9)).title).toBe("Read the paper");
  });

  it("starts a new event the same way, without a name", () => {
    expect(blankDraft(TODAY, local(16, 9, 10))).toEqual({ title: "", day: TODAY, allDay: false, start: "09:30", end: "10:00", lastDay: TODAY });
  });
});

describe("editOf", () => {
  it("changes nothing for the event's own draft", () => {
    expect(editOf(event(), draftOf(event()), ZONE)).toBeNull();
    expect(editOf(allDayEvent("2026-11-16", "2026-11-18"), draftOf(allDayEvent("2026-11-16", "2026-11-18")), ZONE)).toBeNull();
  });

  it("changes only the name, trimmed", () => {
    expect(editOf(event(), { ...draftOf(event()), title: "  Dentist at 9  " }, ZONE)).toEqual({ title: "Dentist at 9" });
    expect(editOf(event(), { ...draftOf(event()), title: " Dentist " }, ZONE)).toBeNull();
  });

  it("changes the start and the end together, keeping the event's own time zone", () => {
    const own = event({ start: timedAt(local(16, 9), "Europe/Paris"), end: timedAt(local(16, 10), "Europe/Paris") });
    const edit = editOf(own, { ...draftOf(own), end: "11:00" }, ZONE)!;
    expect(Object.keys(edit).sort()).toEqual(["end", "start"]);
    expect(edit.start).toEqual(timedAt(local(16, 9), "Europe/Paris"));
    expect(edit.end).toEqual(timedAt(local(16, 11), "Europe/Paris"));
  });

  it("uses the PC's zone for an event that has none", () => {
    const edit = editOf(event(), withDay(draftOf(event()), "2026-11-17"), ZONE)!;
    expect(edit.start).toEqual(timedAt(local(17, 9), ZONE));
    expect(edit.end).toEqual(timedAt(local(17, 10), ZONE));
  });

  it("makes a timed event all-day, clearing its times, and back", () => {
    expect(editOf(event(), { ...draftOf(event()), allDay: true }, ZONE)).toEqual({ start: dated("2026-11-16"), end: dated("2026-11-17") });
    const holiday = allDayEvent("2026-11-16", "2026-11-17");
    expect(editOf(holiday, { ...draftOf(holiday), allDay: false, start: "13:00", end: "14:00" }, ZONE)).toEqual({ start: timedAt(local(16, 13), ZONE), end: timedAt(local(16, 14), ZONE) });
  });

  it("changes the last day of an all-day event", () => {
    const holiday = allDayEvent("2026-11-16", "2026-11-17");
    expect(editOf(holiday, { ...draftOf(holiday), lastDay: "2026-11-20" }, ZONE)).toEqual({ start: dated("2026-11-16"), end: dated("2026-11-21") });
  });

  it("leaves an event that is longer than the form can say as it is when only its name changes", () => {
    const long = event({ start: timedAt(local(16, 10)), end: timedAt(local(18, 12)) });
    expect(editOf(long, { ...draftOf(long), title: "Conference" }, ZONE)).toEqual({ title: "Conference" });
  });

  it("changes nothing when the fields were changed and put back", () => {
    const changed = { ...draftOf(event()), start: "09:00", end: "10:00" };
    expect(editOf(event(), changed, ZONE)).toBeNull();
  });

  it("does not look at the hidden last day of an event written in UTC", () => {
    // The form shows it in local time; only the fields it shows count.
    const utc = event({ start: { date: null, dateTime: local(16, 9).toISOString(), timeZone: null }, end: { date: null, dateTime: local(16, 10).toISOString(), timeZone: null } });
    expect(editOf(utc, { ...draftOf(utc), lastDay: "2026-12-01" }, ZONE)).toBeNull();
  });

  it("is nothing for a draft with a problem", () => {
    expect(editOf(event(), { ...draftOf(event()), title: "" }, ZONE)).toBeNull();
    expect(editOf(event(), { ...draftOf(event()), end: "08:00", start: "08:00" }, ZONE)).toBeNull();
  });
});

describe("moveToDay", () => {
  it("moves an all-day event, keeping its number of days", () => {
    expect(moveToDay(allDayEvent("2026-11-16", "2026-11-17"), "2026-11-20", ZONE)).toEqual({ start: dated("2026-11-20"), end: dated("2026-11-21") });
    expect(moveToDay(allDayEvent("2026-11-16", "2026-11-19"), "2026-11-30", ZONE)).toEqual({ start: dated("2026-11-30"), end: dated("2026-12-03") });
    // An end that is missing or not after the start: one day.
    expect(moveToDay(allDayEvent("2026-11-16", "2026-11-16"), "2026-11-20", ZONE)).toEqual({ start: dated("2026-11-20"), end: dated("2026-11-21") });
  });

  it("moves a timed event to the same local time, for as long as before", () => {
    const meeting = event({ start: timedAt(local(16, 9, 15)), end: timedAt(local(16, 10, 45)) });
    expect(moveToDay(meeting, "2026-11-20", ZONE)).toEqual({ start: timedAt(local(20, 9, 15), ZONE), end: timedAt(local(20, 10, 45), ZONE) });
    // Backwards too, and one that runs past midnight keeps running past it.
    const late = event({ start: timedAt(local(16, 23)), end: timedAt(local(17, 1)) });
    const moved = moveToDay(late, "2026-11-12", ZONE)!;
    expect(instant(moved.start)).toBe(local(12, 23).getTime());
    expect(instant(moved.end)).toBe(local(13, 1).getTime());
  });

  it("keeps the event's own time zone", () => {
    const own = event({ start: timedAt(local(16, 9), "Asia/Tokyo"), end: timedAt(local(16, 10), "Asia/Tokyo") });
    const moved = moveToDay(own, "2026-11-17", ZONE)!;
    expect(moved.start?.timeZone).toBe("Asia/Tokyo");
    expect(moved.end?.timeZone).toBe("Asia/Tokyo");
  });

  it("is nothing when the event starts on that day already, or cannot be read", () => {
    expect(moveToDay(event(), "2026-11-16", ZONE)).toBeNull();
    expect(moveToDay(allDayEvent("2026-11-16", "2026-11-18"), "2026-11-16", ZONE)).toBeNull();
    expect(moveToDay(event({ start: { date: null, dateTime: "soon", timeZone: null } }), "2026-11-17", ZONE)).toBeNull();
    expect(moveToDay(event(), "2026-11-31", ZONE)).toBeNull();
  });
});

describe("undoEditOf", () => {
  const own = event({ title: "Dentist", start: { date: null, dateTime: "2026-11-16T09:00:00+02:00", timeZone: "Europe/Bucharest" }, end: { date: null, dateTime: "2026-11-16T10:00:00+02:00", timeZone: "Europe/Bucharest" } });

  it("puts the old name back", () => {
    expect(undoEditOf(own, { title: "Doctor" })).toEqual({ title: "Dentist" });
  });

  it("puts the old start and end back exactly as the event had them", () => {
    expect(undoEditOf(own, moveToDay(own, "2026-11-20", ZONE)!)).toEqual({ start: own.start, end: own.end });
    const holiday = allDayEvent("2026-11-16", "2026-11-18");
    expect(undoEditOf(holiday, { start: dated("2026-11-20"), end: dated("2026-11-22") })).toEqual({ start: dated("2026-11-16"), end: dated("2026-11-18") });
  });

  it("puts both back after a change of both, and copies the times rather than sharing them", () => {
    const undo = undoEditOf(own, { title: "Doctor", start: dated("2026-11-16"), end: dated("2026-11-17") });
    expect(undo).toEqual({ title: "Dentist", start: own.start, end: own.end });
    expect(undo.start).not.toBe(own.start);
  });

  it("changes nothing back for an empty edit", () => {
    expect(undoEditOf(own, {})).toEqual({});
  });

  it("gives an event that had no title none back, not the “(No title)” it was shown with", () => {
    expect(NO_TITLE).toBe("(No title)");
    const untitled = { ...own, title: NO_TITLE };
    expect(undoEditOf(untitled, { title: "Dentist" })).toEqual({ title: "" });
    expect(undoEditOf(untitled, { title: "Dentist", start: dated("2026-11-16"), end: dated("2026-11-17") })).toEqual({ title: "", start: own.start, end: own.end });
    // A move alone sends no title at all.
    expect(undoEditOf(untitled, moveToDay(untitled, "2026-11-20", ZONE)!)).toEqual({ start: own.start, end: own.end });
  });
});

describe("the words", () => {
  it("say what was moved, changed and deleted", () => {
    expect(eventMoveSummary(event(), "2026-11-17", TODAY)).toBe("Moved “Dentist” to Tomorrow");
    expect(eventMoveSummary(event(), "2026-11-25", TODAY)).toBe(`Moved “Dentist” to ${formatDay("2026-11-25", TODAY)}`);
    expect(eventChangeSummary(event(), { end: dated("2026-11-17") })).toBe("Changed “Dentist”");
    expect(eventChangeSummary(event(), { title: "Doctor" })).toBe("Changed “Doctor”");
    expect(eventDeleteSummary(event())).toBe("Deleted “Dentist”");
  });

  it("say where an event was added and when it is", () => {
    expect(eventAddedSummary(event(), TODAY)).toBe(`Added “Dentist” to Personal, ${dayInWords("2026-11-16", TODAY)}, ${formatTime(local(16, 9).getTime())}`);
    expect(eventAddedSummary(allDayEvent("2026-11-16", "2026-11-17", { calendarName: "Family" }), TODAY)).toBe(`Added “Dentist” to Family, ${dayInWords("2026-11-16", TODAY)}, all day`);
    expect(eventAddedSummary(event({ start: { date: null, dateTime: null, timeZone: null } }), TODAY)).toBe("Added “Dentist” to Personal");
  });

  it("say why an event cannot be changed here", () => {
    const allowed = { calendarWriteAllowed: true };
    expect(readOnlyReason(event({ editable: true }), allowed)).toBeNull();
    expect(readOnlyReason(event({ editable: false, provider: "outlook" }), allowed)).toBe("Outlook events are shown read-only.");
    expect(readOnlyReason(event({ editable: false, provider: "outlook" }), { calendarWriteAllowed: false })).not.toMatch(/Google/);
    expect(readOnlyReason(event({ editable: false }), { calendarWriteAllowed: false })).toBe(
      "To change events here, sign in to Google again with “Add and change events” ticked (Settings → Google).",
    );
    expect(readOnlyReason(event({ editable: false }), null)).toMatch(/sign in to Google again/);
    expect(readOnlyReason(event({ editable: false }), allowed)).toBe(
      "Tickpane changes only your own events without guests, on calendars you own. Change this one in Google Calendar.",
    );
  });
});
