import { describe, expect, it } from "vitest";
import { parseAdd, type ParseOptions, type ParsedAdd } from "./parse-add";

// Friday 13 November 2026, 10:00 on the PC's clock.
const TODAY = "2026-11-13";

const ALL = { timesOfDay: true, priorities: true, labels: true, projects: true };
const GOOGLE = { timesOfDay: false, priorities: false, labels: false, projects: true };
const MARKDOWN = { timesOfDay: false, priorities: true, labels: true, projects: true };

const PROJECTS = [
  { id: "p-inbox", name: "Inbox" },
  { id: "p-work", name: "Work" },
  { id: "p-home", name: "Home" },
  { id: "p-wp", name: "Work Projects" },
  { id: "p-sedinte", name: "Ședințe" },
  { id: "p-cafe", name: "Café" },
  { id: "p-side", name: "Side Hustle" },
  { id: "p-house", name: "🏠 House" },
];
const LABELS = ["Urgent", "Waiting for", "Errand"];

// Spaces that are not ASCII, written by their code so that they can be seen here.
const NBSP = String.fromCharCode(0xa0);
const EM_SPACE = String.fromCharCode(0x2003);

/** A wall time on the PC's clock. */
function local(day: string, hour = 10, minute = 0): Date {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(year, month - 1, date, hour, minute);
}

function options(over: Partial<ParseOptions> = {}): ParseOptions {
  return { now: local(TODAY), weekStart: 1, caps: ALL, sourceKind: "notion", sourceName: "Notion", projects: PROJECTS, labels: LABELS, ...over };
}

const read = (text: string, over: Partial<ParseOptions> = {}) => parseAdd(text, options(over));
const on = (day: string) => ({ now: local(day) });
const google = (over: Partial<ParseOptions> = {}): Partial<ParseOptions> => ({ caps: GOOGLE, sourceKind: "googletasks", sourceName: "Google Tasks", projects: [{ id: "l-shop", name: "Shopping" }, { id: "l-main", name: "My Tasks" }], labels: [], ...over });
const markdown = (over: Partial<ParseOptions> = {}): Partial<ParseOptions> => ({
  caps: MARKDOWN,
  sourceKind: "markdown",
  sourceName: "Markdown notes",
  projects: [
    { id: "mdp-inbox", name: "Tickpane" },
    { id: "mdp-daily", name: "Daily" },
    { id: "mdp-daily2", name: "Daily (2026/11)" },
  ],
  labels: ["Errand"],
  ...over,
});

// Calendar arithmetic for the expectations, on UTC days: independent of the parser's helpers.
function plus(day: string, count: number): string {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(Date.UTC(year, month - 1, date + count)).toISOString().slice(0, 10);
}
function weekdayOf(day: string): number {
  const [year, month, date] = day.split("-").map(Number);
  return new Date(Date.UTC(year, month - 1, date)).getUTCDay();
}

/** The shape every result has, whatever was typed. */
function checkShape(text: string, result: ParsedAdd): void {
  expect(typeof result.title).toBe("string");
  expect(result.title).toBe(result.title.trim());
  expect(result.title).not.toMatch(/\s\s|[\t\n\r]/);
  expect(result.title.includes(NBSP)).toBe(false);
  let previous = 0;
  for (const token of result.tokens) {
    expect(token.start).toBeGreaterThanOrEqual(previous);
    expect(token.end).toBeGreaterThan(token.start);
    expect(token.end).toBeLessThanOrEqual(text.length);
    expect(token.text).toBe(text.slice(token.start, token.end));
    previous = token.end;
  }
  if (result.day === null) {
    expect(result.due).toBeNull();
    expect(result.time).toBeNull();
  } else {
    expect(result.day).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(result.due).toEqual(result.time === null ? { date: result.day } : { date: `${result.day}T${result.time}:00` });
  }
  if (result.time !== null) expect(result.time).toMatch(/^([01]\d|2[0-3]):[0-5]\d$/);
  if (result.priority !== null) expect([1, 2, 3, 4]).toContain(result.priority);
  expect((result.projectId === null) === (result.projectName === null)).toBe(true);
  for (const hint of result.hints) expect(hint).toMatch(/^\S.*[.]$/);
  expect(new Set(result.hints).size).toBe(result.hints.length);
}

describe("a plain name", () => {
  it("is the text, spaces collapsed and trimmed", () => {
    const result = read("  Buy   milk\tand bread  ");
    expect(result).toEqual({ title: "Buy milk and bread", day: null, time: null, due: null, priority: null, projectId: null, projectName: null, labels: [], tokens: [], hints: [] });
  });

  it("leaves an empty name empty, so the page refuses to add", () => {
    expect(read("").title).toBe("");
    expect(read("   ").title).toBe("");
    expect(read("\n\t").title).toBe("");
    expect(read("tomorrow").title).toBe("");
    expect(read("tomorrow 3pm p1 #Work @Urgent").title).toBe("");
    expect(read('""').title).toBe("");
    expect(read("“”").title).toBe("");
  });

  it("keeps Romanian text and its diacritics as typed", () => {
    const result = read("Sună-l pe Ștefan despre ședință mâine");
    expect(result.title).toBe("Sună-l pe Ștefan despre ședință mâine");
    expect(result.day).toBeNull();
    expect(result.hints).toEqual([]);
  });

  it("keeps emoji as typed", () => {
    const result = read("🎉 Party 👨‍👩‍👧 dinner");
    expect(result.title).toBe("🎉 Party 👨‍👩‍👧 dinner");
    expect(result.tokens).toEqual([]);
  });
});

describe("today and tomorrow", () => {
  it.each([
    ["today", TODAY],
    ["Today", TODAY],
    ["TODAY", TODAY],
    ["tomorrow", "2026-11-14"],
    ["tmr", "2026-11-14"],
    ["tmrw", "2026-11-14"],
    ["Tomorrow", "2026-11-14"],
  ])("reads %s", (word, day) => {
    const result = read(`Call Ann ${word}`);
    expect(result.day).toBe(day);
    expect(result.title).toBe("Call Ann");
    expect(result.due).toEqual({ date: day });
    expect(result.tokens).toEqual([{ kind: "date", start: 9, end: 9 + word.length, text: word }]);
  });

  it.each(["tomorrowland", "todo", "today's", "Tomorrow-ish", "xtoday", "tomorrows", "tods"])("does not read %s, which is another word", (word) => {
    const result = read(`Plan ${word}`);
    expect(result.day).toBeNull();
    expect(result.title).toBe(`Plan ${word}`);
    expect(result.hints).toEqual([]);
  });

  it("crosses the end of a month and of a year", () => {
    expect(read("x tomorrow", on("2026-11-30")).day).toBe("2026-12-01");
    expect(read("x tomorrow", on("2026-12-31")).day).toBe("2027-01-01");
    expect(read("x today", on("2026-12-31")).day).toBe("2026-12-31");
  });

  it("knows leap years", () => {
    expect(read("x tomorrow", on("2028-02-28")).day).toBe("2028-02-29");
    expect(read("x tomorrow", on("2027-02-28")).day).toBe("2027-03-01");
    expect(read("x tomorrow", on("2100-02-28")).day).toBe("2100-03-01");
    expect(read("x tomorrow", on("2000-02-28")).day).toBe("2000-02-29");
  });

  it("crosses a change of clocks without losing or doubling a day", () => {
    // The last Sundays of March and October: the clocks change in most of Europe.
    expect(read("x tomorrow", on("2026-03-28")).day).toBe("2026-03-29");
    expect(read("x tomorrow", on("2026-03-29")).day).toBe("2026-03-30");
    expect(read("x tomorrow", on("2026-10-24")).day).toBe("2026-10-25");
    expect(read("x tomorrow", on("2026-10-25")).day).toBe("2026-10-26");
    expect(read("x in 7 days", on("2026-03-25")).day).toBe("2026-04-01");
    expect(read("x in 1 week", on("2026-10-21")).day).toBe("2026-10-28");
    // Late at night and just after midnight, still the same calendar day.
    expect(read("x tomorrow", { now: local("2026-03-28", 23, 59) }).day).toBe("2026-03-29");
    expect(read("x today", { now: local("2026-03-29", 0, 1) }).day).toBe("2026-03-29");
  });
});

describe("weekdays", () => {
  it.each([
    ["sunday", "2026-11-15"],
    ["monday", "2026-11-16"],
    ["tuesday", "2026-11-17"],
    ["wednesday", "2026-11-18"],
    ["thursday", "2026-11-19"],
    ["friday", TODAY],
    ["saturday", "2026-11-14"],
    ["Mon", "2026-11-16"],
    ["tue", "2026-11-17"],
    ["tues", "2026-11-17"],
    ["thu", "2026-11-19"],
    ["thur", "2026-11-19"],
    ["thurs", "2026-11-19"],
    ["fri", TODAY],
    ["FRIDAY", TODAY],
  ])("reads %s as the soonest one, today included", (word, day) => {
    const result = read(`Report ${word} first`);
    expect(result.day).toBe(day);
    expect(result.title).toBe("Report first");
  });

  it.each([
    ["sat", "2026-11-14"],
    ["sun", "2026-11-15"],
    ["wed", "2026-11-18"],
  ])("reads %s at the end of the text", (word, day) => {
    expect(read(`Buy cream ${word}`).day).toBe(day);
    expect(read(`Buy cream ${word}`).title).toBe("Buy cream");
    expect(read(`Buy cream ${word}.`).day).toBe(day);
    expect(read(`Buy cream ${word}.`).title).toBe("Buy cream.");
    expect(read(`Buy cream ${word}  `).day).toBe(day);
  });

  it.each(["on", "next", "this", "by", "due"])("reads sat, sun and wed after %s", (word) => {
    // From Monday 9 November, so that this week's are still to come.
    for (const [day, date] of [
      ["sat", "2026-11-14"],
      ["sun", "2026-11-15"],
      ["wed", "2026-11-11"],
    ]) {
      const result = read(`Pay ${word} ${day} later`, on("2026-11-09"));
      expect(result.day).toBe(word === "next" ? plus(date, 7) : date);
      expect(result.title).toBe("Pay later");
    }
  });

  it("reads sat, sun and wed followed only by other understood parts", () => {
    const result = read("Pay rent sat 3pm p2 #Home");
    expect(result).toMatchObject({ title: "Pay rent", day: "2026-11-14", time: "15:00", priority: 3, projectId: "p-home" });
  });

  it("does not read sat, sun and wed as ordinary words", () => {
    for (const text of ["Buy sun cream", "sat down with Ann", "Get wed in June", "sun cream p1", "Sun is out", "Wed planning", "Wed. planning", "read about the sun", "Photos of my sun", "Enjoy the sun p2"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.hints).toEqual([]);
    }
    // The time is read (so today), the word is not.
    expect(read("sat 3pm cream")).toMatchObject({ day: TODAY, time: "15:00", title: "sat cream" });
    // Text in quotes after it is text too.
    expect(read('Meet sun "Ann"').day).toBeNull();
    expect(read('Meet sun "Ann"').title).toBe("Meet sun Ann");
  });

  it("reads the last sat, sun or wed only, and the earlier one stays without a hint", () => {
    const result = read("Buy sun cream sun");
    expect(result.day).toBe("2026-11-15");
    expect(result.title).toBe("Buy sun cream");
    expect(result.hints).toEqual([]);
    // With a date after it, it is just a word.
    const later = read("Buy sun tomorrow");
    expect(later.day).toBe("2026-11-14");
    expect(later.title).toBe("Buy sun");
    expect(later.hints).toEqual([]);
  });

  it("reads 'wed' at the end even when it means getting married: the preview shows it", () => {
    expect(read("We got wed").day).toBe("2026-11-18");
  });

  it("takes on, by and due with a weekday or a date", () => {
    expect(read("Call Ann on Friday")).toMatchObject({ title: "Call Ann", day: TODAY });
    expect(read("Finish report by Monday")).toMatchObject({ title: "Finish report", day: "2026-11-16" });
    expect(read("Taxes due 20 Nov")).toMatchObject({ title: "Taxes", day: "2026-11-20" });
    expect(read("Finish it by tomorrow")).toMatchObject({ title: "Finish it", day: "2026-11-14" });
    expect(read("Report due tomorrow")).toMatchObject({ title: "Report", day: "2026-11-14" });
    expect(read("Meet on 13.12.")).toMatchObject({ title: "Meet", day: "2026-12-13" });
    const token = read("Call Ann on Friday").tokens[0];
    expect(token).toEqual({ kind: "date", start: 9, end: 18, text: "on Friday" });
  });

  it("does not take 'on' with today or tomorrow: 'turn the heating on tomorrow' keeps its on", () => {
    expect(read("Turn the heating on tomorrow")).toMatchObject({ title: "Turn the heating on", day: "2026-11-14" });
    expect(read("Log on in 2 days")).toMatchObject({ title: "Log on", day: "2026-11-15" });
  });

  it("keeps on, by and due when nothing after them is a date", () => {
    expect(read("Work on it")).toMatchObject({ title: "Work on it", day: null });
    expect(read("Stand by me")).toMatchObject({ title: "Stand by me", day: null });
    expect(read("Pay what is due")).toMatchObject({ title: "Pay what is due", day: null });
    expect(read("Meet on 31 Feb")).toMatchObject({ title: "Meet on 31 Feb", day: null });
  });

  it("reads a weekday written before a date as part of it", () => {
    expect(read("Party Fri 13 Nov")).toMatchObject({ title: "Party", day: TODAY, hints: [] });
    expect(read("Party Friday, 13 November")).toMatchObject({ title: "Party", day: TODAY, hints: [] });
    expect(read("Party sat 14.11.")).toMatchObject({ title: "Party", day: "2026-11-14", hints: [] });
    expect(read("Party Sat Nov 14 2026")).toMatchObject({ title: "Party", day: "2026-11-14", hints: [] });
    expect(read("Party on Fri 13 Nov").tokens).toEqual([{ kind: "date", start: 6, end: 19, text: "on Fri 13 Nov" }]);
  });

  it("reads next and this in any case, with punctuation after the weekday, and with a time", () => {
    expect(read("Plan NEXT MONDAY")).toMatchObject({ title: "Plan", day: "2026-11-16" });
    expect(read("Plan This Saturday, then rest")).toMatchObject({ title: "Plan, then rest", day: "2026-11-14" });
    expect(read("Plan next fri 9am")).toMatchObject({ title: "Plan", day: "2026-11-20", time: "09:00" });
    // "next," is not "next": the weekday alone is read, and the comma before it goes with it.
    expect(read("Plan next, monday")).toMatchObject({ title: "Plan next", day: "2026-11-16" });
  });

  it("does not read a weekday in brackets or with letters around it", () => {
    for (const text of ["Call Ann (tomorrow)", "Call Ann (friday)", "Mondays are long", "fridays", "Sat-Sun trip"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
    }
  });

  it("says when the weekday does not fit the date, and keeps the date", () => {
    const result = read("Party Mon 13 Nov");
    expect(result.day).toBe(TODAY);
    expect(result.title).toBe("Party");
    expect(result.hints).toEqual(["13 Nov 2026 is a Friday, not a Monday."]);
  });
});

// Three weeks: an ordinary one, one across the new year, one with a change of clocks on its Sunday.
const WEEKS = [
  ["2026-11-09", "ordinary"],
  ["2026-12-28", "across the new year"],
  ["2026-03-23", "with the clocks going forward"],
] as const;
const NAMES = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
const SHORT = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const cases: [string, string, string, number][] = [];
for (const [monday, what] of WEEKS) {
  for (let offset = 0; offset < 7; offset++) {
    for (let weekStart = 0; weekStart < 7; weekStart++) cases.push([what, plus(monday, offset), NAMES[weekdayOf(plus(monday, offset))], weekStart]);
  }
}

describe("every weekday against every first day of the week", () => {
  it.each(cases)("%s week: on %s (%s), weeks starting on day %i", (_, today, __, weekStart) => {
    // The week holding today, as a calendar on that week start shows it.
    let start = today;
    while (weekdayOf(start) !== weekStart) start = plus(start, -1);
    const thisWeek = Array.from({ length: 7 }, (___, at) => plus(start, at));
    const nextWeek = Array.from({ length: 7 }, (___, at) => plus(start, 7 + at));
    const settings = { now: local(today), weekStart };

    expect(read("Plan next week", settings).day).toBe(nextWeek[0]);
    for (let weekday = 0; weekday < 7; weekday++) {
      const soonest = Array.from({ length: 7 }, (___, at) => plus(today, at)).find((day) => weekdayOf(day) === weekday);
      for (const name of [NAMES[weekday], SHORT[weekday]]) {
        expect(read(`Plan ${name}`, settings).day).toBe(soonest);

        const next = read(`Plan next ${name}`, settings);
        expect(next.day).toBe(nextWeek.find((day) => weekdayOf(day) === weekday));
        expect(next.title).toBe("Plan");

        const inThisWeek = thisWeek.find((day) => weekdayOf(day) === weekday)!;
        const current = read(`Plan this ${name}`, settings);
        if (inThisWeek >= today) {
          expect(current.day).toBe(inThisWeek);
          expect(current.title).toBe("Plan");
          expect(current.hints).toEqual([]);
        } else {
          expect(current.day).toBeNull();
          expect(current.title).toBe(`Plan this ${name}`);
          expect(current.hints).toEqual([`${NAMES[weekday][0].toUpperCase()}${NAMES[weekday].slice(1)} has passed this week, so “this ${name}” stays in the name.`]);
        }
      }
    }
  });
});

describe("next week", () => {
  it("is the first day of next week by the week start", () => {
    // Friday 13 November 2026.
    expect(read("x next week", { weekStart: 1 }).day).toBe("2026-11-16");
    expect(read("x next week", { weekStart: 0 }).day).toBe("2026-11-15");
    expect(read("x next week", { weekStart: 6 }).day).toBe("2026-11-14");
    expect(read("x next week", { weekStart: 5 }).day).toBe("2026-11-20");
    expect(read("x Next Week", { weekStart: 1 }).day).toBe("2026-11-16");
    expect(read("x next week", { weekStart: 1, ...on("2026-12-31") }).day).toBe("2027-01-04");
  });

  it("is not read from other words after next", () => {
    expect(read("next steps")).toMatchObject({ title: "next steps", day: null });
    expect(read("the next")).toMatchObject({ title: "the next", day: null });
    expect(read("next weekend")).toMatchObject({ title: "next weekend", day: null });
  });

  it("takes a week start outside 0 to 6 as a sensible one, and never throws", () => {
    expect(read("x next week", { weekStart: 8 }).day).toBe("2026-11-16");
    expect(read("x next week", { weekStart: -1 }).day).toBe("2026-11-14");
    expect(read("x next week", { weekStart: Number.NaN }).day).toBe("2026-11-16");
    expect(read("x next week", { weekStart: 2.7 }).day).toBe("2026-11-17");
  });
});

describe("in N days, weeks, months and years", () => {
  it.each([
    ["in 3 days", "2026-11-16"],
    ["in 1 day", "2026-11-14"],
    ["in a day", "2026-11-14"],
    ["in 0 days", TODAY],
    ["in 2 weeks", "2026-11-27"],
    ["in a week", "2026-11-20"],
    ["in 1 weeks", "2026-11-20"],
    ["in 1 month", "2026-12-13"],
    ["in a month", "2026-12-13"],
    ["in 2 months", "2027-01-13"],
    ["in 12 months", "2027-11-13"],
    ["in a year", "2027-11-13"],
    ["in 3 years", "2029-11-13"],
    ["In 10 Days", "2026-11-23"],
    ["in 365 days", "2027-11-13"],
  ])("reads %s", (phrase, day) => {
    const result = read(`Renew ${phrase}`);
    expect(result.day).toBe(day);
    expect(result.title).toBe("Renew");
  });

  it("keeps the day of the month, or the month's last day", () => {
    expect(read("x in 1 month", on("2027-01-31")).day).toBe("2027-02-28");
    expect(read("x in 1 month", on("2028-01-31")).day).toBe("2028-02-29");
    expect(read("x in 1 month", on("2026-03-31")).day).toBe("2026-04-30");
    expect(read("x in 1 month", on("2026-12-31")).day).toBe("2027-01-31");
    expect(read("x in 13 months", on("2026-01-31")).day).toBe("2027-02-28");
    expect(read("x in 1 year", on("2028-02-29")).day).toBe("2029-02-28");
    expect(read("x in 4 years", on("2028-02-29")).day).toBe("2032-02-29");
    expect(read("x in 3 days", on("2026-12-30")).day).toBe("2027-01-02");
  });

  it("says when it is too far away", () => {
    const result = read("x in 999999 years");
    expect(result.day).toBeNull();
    expect(result.title).toBe("x in 999999 years");
    expect(result.hints).toEqual(["“in 999999 years” is too far away, so it stays in the name."]);
    expect(read("x in 999999 weeks").hints).toEqual(["“in 999999 weeks” is too far away, so it stays in the name."]);
    expect(read("x in 99999 months").day).toBeNull();
    expect(read("x in 999999 days").day).toBe(plus(TODAY, 999999));
  });

  it("does not read what is not a count and a unit", () => {
    for (const text of ["in 3 dayz", "in 3", "in days", "in 1234567 days", "in -3 days", "in 3.5 days", "in two days", "in an hour", "in 3, days", "check in 3 places"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });
});

describe("dates with a month name", () => {
  it.each([
    ["20 Nov", "2026-11-20"],
    ["20 November", "2026-11-20"],
    ["Nov 20", "2026-11-20"],
    ["November 20th", "2026-11-20"],
    ["20th Nov", "2026-11-20"],
    ["1st Dec", "2026-12-01"],
    ["2nd dec", "2026-12-02"],
    ["3rd DEC", "2026-12-03"],
    ["20th of November", "2026-11-20"],
    ["20 of Nov", "2026-11-20"],
    ["Nov. 20", "2026-11-20"],
    ["20 Nov 2027", "2027-11-20"],
    ["Nov 20 2027", "2027-11-20"],
    ["Nov 20, 2027", "2027-11-20"],
    ["November 20th, 2027", "2027-11-20"],
    ["20th of November 2027", "2027-11-20"],
    ["20 Nov, 2027", "2027-11-20"],
    ["20 Nov. 2027", "2027-11-20"],
    ["5 sept", "2027-09-05"],
    ["5 sep", "2027-09-05"],
    ["may 5", "2027-05-05"],
    ["5 May", "2027-05-05"],
    ["March 3rd", "2027-03-03"],
    ["31 Dec", "2026-12-31"],
    ["1 jan", "2027-01-01"],
    ["13 Nov", TODAY],
  ])("reads %s", (phrase, day) => {
    const result = read(`Pay ${phrase}`);
    expect(result.day).toBe(day);
    expect(result.title).toBe("Pay");
    expect(result.hints).toEqual([]);
  });

  it("takes the next such day on or after today, so a past one is next year's", () => {
    expect(read("x 12 Nov").day).toBe("2027-11-12");
    expect(read("x 13 Nov").day).toBe("2026-11-13");
    expect(read("x 14 Nov").day).toBe("2026-11-14");
    expect(read("x 31 Dec", on("2026-12-31")).day).toBe("2026-12-31");
    expect(read("x 30 Dec", on("2026-12-31")).day).toBe("2027-12-30");
    expect(read("x 1 Jan", on("2026-12-31")).day).toBe("2027-01-01");
  });

  it("takes 29 February in the next leap year", () => {
    expect(read("x 29 Feb").day).toBe("2028-02-29");
    expect(read("x 29 Feb", on("2028-02-29")).day).toBe("2028-02-29");
    expect(read("x 29 Feb", on("2028-03-01")).day).toBe("2032-02-29");
    // 2100 is not a leap year.
    expect(read("x 29 Feb", on("2096-03-01")).day).toBe("2104-02-29");
    expect(read("x 29 Feb 2028").day).toBe("2028-02-29");
  });

  it("says when there is no such day, and leaves it in the name", () => {
    for (const phrase of ["31 Feb", "Feb 30", "29 Feb 2027", "31 April", "Nov 31", "0 Nov", "32 Dec", "31st of June"]) {
      const result = read(`Pay ${phrase}`);
      expect(result.day).toBeNull();
      expect(result.title).toBe(`Pay ${phrase}`);
      expect(result.hints).toEqual([`“${phrase}” is not a date, so it stays in the name.`]);
      expect(result.tokens).toEqual([]);
    }
  });

  it("never reads a month name alone", () => {
    for (const text of ["I may call", "May I call", "march on", "March", "Plan for may", "dec the halls", "jan's birthday", "Sept", "May 2027"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
    }
  });

  it("joins a year only from last year on, so a year of birth stays in the name", () => {
    expect(read("Mum's birthday 13 Nov 1960")).toMatchObject({ title: "Mum's birthday 1960", day: TODAY });
    expect(read("Look back 13 Nov 2025")).toMatchObject({ title: "Look back", day: "2025-11-13" });
    expect(read("Far 13 Nov 9999")).toMatchObject({ title: "Far", day: "9999-11-13" });
    expect(read("Order 13 Nov 12345")).toMatchObject({ title: "Order 12345", day: TODAY });
  });

  it("keeps the punctuation after it in the name", () => {
    expect(read("Pay 20 Nov, then relax").title).toBe("Pay, then relax");
    expect(read("Pay 20 Nov.").title).toBe("Pay.");
    expect(read("Pay Nov 20!").title).toBe("Pay!");
  });
});

describe("dates with dots, ISO dates and slashes", () => {
  it.each([
    ["13.11.", TODAY],
    ["14.11.", "2026-11-14"],
    ["12.11.", "2027-11-12"],
    ["5.12.", "2026-12-05"],
    ["05.12.", "2026-12-05"],
    ["13.11.2027", "2027-11-13"],
    ["13.11.27", "2027-11-13"],
    ["13.1.2027", "2027-01-13"],
    ["1.1.27", "2027-01-01"],
    ["31.12.2026", "2026-12-31"],
    ["29.02.", "2028-02-29"],
    ["29.02.2028", "2028-02-29"],
    ["2026-11-20", "2026-11-20"],
    ["2028-02-29", "2028-02-29"],
    ["2025-01-01", "2025-01-01"],
  ])("reads %s", (phrase, day) => {
    const result = read(`Pay ${phrase} now`);
    expect(result.day).toBe(day);
    expect(result.title).toBe("Pay now");
    expect(result.hints).toEqual([]);
  });

  it("takes the dot after a dotted date with it", () => {
    const result = read("Pay 13.11.");
    expect(result.day).toBe(TODAY);
    expect(result.title).toBe("Pay");
    expect(result.tokens).toEqual([{ kind: "date", start: 4, end: 10, text: "13.11." }]);
  });

  it("says when a dotted or ISO date has no such day", () => {
    for (const phrase of ["31.11.", "13.13.", "30.02.", "31.02.2027", "13.13.2027", "29.02.2027", "2026-02-30", "2026-13-01", "2027-02-29", "0999-01-01"]) {
      const result = read(`Pay ${phrase}`);
      expect(result.day).toBeNull();
      expect(result.title).toBe(`Pay ${phrase}`);
      expect(result.hints).toEqual([`“${phrase}” is not a date, so it stays in the name.`]);
    }
  });

  it("leaves numbers with a dot alone: amounts, prices, versions", () => {
    for (const text of ["Buy 1.5 kg flour", "Pay 12.50", "Pay 0.10", "Update to 1.2.3", "Ping 10.0.0.1", "Run 2.5 km", "Pay 3.999"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });

  it("reads a dotted date without its year only with the dot after the month, so versions stay in the name", () => {
    for (const text of ["Update Python to 3.12", "Install 3.10 first", "Move to 2.10 and test", "Read chapter 17.11", "Pay 13.11 now"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
    expect(read("Pay 13.11. now")).toMatchObject({ title: "Pay now", day: TODAY });
    expect(read("Read chapter 1.5.")).toMatchObject({ title: "Read chapter 1.5.", day: null });
  });

  it("keeps Tod, a name, rather than reading it as today", () => {
    for (const text of ["Call Tod about the invoice", "Email tod", "Tod"]) {
      const result = read(text);
      expect(result.day).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });

  it("does not read dates with a slash, and says how to write one", () => {
    for (const phrase of ["11/13", "13/11", "1/2", "11/13/2026", "13/11/26"]) {
      const result = read(`Pay ${phrase}`);
      expect(result.day).toBeNull();
      expect(result.title).toBe(`Pay ${phrase}`);
      expect(result.hints).toEqual(["Dates with / are not read: write 13 Nov or 13.11."]);
    }
    expect(read("Pay 11/13 or 12/13").hints).toEqual(["Dates with / are not read: write 13 Nov or 13.11."]);
    expect(read("Pay 11/13 tomorrow")).toMatchObject({ day: "2026-11-14", title: "Pay 11/13", hints: ["Dates with / are not read: write 13 Nov or 13.11."] });
    for (const text of ["and/or", "40/50", "0/1", "1/2/3/4", "a/b/c"]) expect(read(text).hints).toEqual([]);
  });
});

describe("times", () => {
  it.each([
    ["3pm", "15:00"],
    ["3 pm", "15:00"],
    ["3PM", "15:00"],
    ["3 PM", "15:00"],
    ["3:30pm", "15:30"],
    ["3:30 pm", "15:30"],
    ["3.30pm", "15:30"],
    ["3 p.m.", "15:00"],
    ["3p.m.", "15:00"],
    ["9am", "09:00"],
    ["9 a.m.", "09:00"],
    ["11:59pm", "23:59"],
    ["12am", "00:00"],
    ["12:30am", "00:30"],
    ["12pm", "12:00"],
    ["12:00am", "00:00"],
    ["1am", "01:00"],
    ["15:00", "15:00"],
    ["9:05", "09:05"],
    ["09:05", "09:05"],
    ["0:00", "00:00"],
    ["00:00", "00:00"],
    ["23:59", "23:59"],
    ["at 15:00", "15:00"],
    ["at 3pm", "15:00"],
    ["at 3 pm", "15:00"],
    ["by 5pm", "17:00"],
    ["noon", "12:00"],
    ["at noon", "12:00"],
    ["midnight", "00:00"],
    ["at midnight", "00:00"],
    ["Noon", "12:00"],
  ])("reads %s", (phrase, time) => {
    const result = read(`Call Ann ${phrase}`);
    expect(result.time).toBe(time);
    expect(result.title).toBe("Call Ann");
    expect(result.hints).toEqual([]);
    expect(result.tokens).toEqual([{ kind: "time", start: 9, end: 9 + phrase.length, text: phrase }]);
  });

  it("puts a time alone on today", () => {
    const result = read("Call Ann 15:00");
    expect(result.day).toBe(TODAY);
    expect(result.due).toEqual({ date: "2026-11-13T15:00:00" });
    // Even when that time has passed today.
    expect(read("Call Ann 7am", { now: local(TODAY, 20) }).day).toBe(TODAY);
  });

  it("puts a time on the day written, before or after it", () => {
    expect(read("Dentist tomorrow 9am")).toMatchObject({ title: "Dentist", day: "2026-11-14", time: "09:00", due: { date: "2026-11-14T09:00:00" } });
    expect(read("Dentist 9am tomorrow")).toMatchObject({ title: "Dentist", day: "2026-11-14", time: "09:00" });
    expect(read("Dentist tomorrow at midnight")).toMatchObject({ day: "2026-11-14", time: "00:00" });
    expect(read("Dentist 20 Nov 2027 15:30")).toMatchObject({ day: "2027-11-20", time: "15:30" });
  });

  it("says when it is not a time, and leaves it in the name", () => {
    for (const phrase of ["24:00", "25:00", "12:60", "13pm", "0am", "0:30pm", "13:00pm", "99:99"]) {
      const result = read(`Meet ${phrase}`);
      expect(result.time).toBeNull();
      expect(result.day).toBeNull();
      expect(result.title).toBe(`Meet ${phrase}`);
      expect(result.hints).toEqual([`“${phrase}” is not a time, so it stays in the name.`]);
    }
    expect(read("Meet at 24:00")).toMatchObject({ title: "Meet at 24:00", time: null, hints: ["“24:00” is not a time, so it stays in the name."] });
    expect(read("Meet 13 pm").hints).toEqual(["“13 pm” is not a time, so it stays in the name."]);
  });

  it("does not read numbers that are not times", () => {
    for (const text of ["Meet at 3", "Buy 3 apples", "Room 1530", "Look at this", "7:5 split", "3m long", "pm notes", "am I late", "at"]) {
      const result = read(text);
      expect(result.time).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });

  it("keeps the punctuation after a time in the name, and the 'at' with a time that cannot be read", () => {
    expect(read("Call at 3pm, then lunch").title).toBe("Call, then lunch");
    expect(read("Call at 3pm.").title).toBe("Call.");
  });
});

describe("priorities", () => {
  it.each([
    ["p1", 4],
    ["p2", 3],
    ["p3", 2],
    ["p4", 1],
    ["P1", 4],
    ["p1,", 4],
  ])("reads %s as priority %i", (word, priority) => {
    const result = read(`Report ${word} today`);
    expect(result.priority).toBe(priority);
    expect(result.tokens[0]).toEqual({ kind: "priority", start: 7, end: 9, text: word.slice(0, 2) });
  });

  it("reads whole words only", () => {
    for (const text of ["Report p0", "Report p5", "Report p10", "Report sp1", "Report p1x", "Report #p1", "Report p-1", "Report p 1"]) {
      const result = read(text);
      expect(result.priority).toBeNull();
      expect(result.title).toBe(text);
    }
  });

  it("reads the last one; an earlier one stays in the name", () => {
    const result = read("Report p1 p3");
    expect(result.priority).toBe(2);
    expect(result.title).toBe("Report p1");
    expect(result.hints).toEqual(["Only the last priority is read, so “p1” stays in the name."]);
  });
});

describe("projects", () => {
  const project = (text: string, over: Partial<ParseOptions> = {}) => {
    const result = read(text, over);
    return { id: result.projectId, name: result.projectName, title: result.title, hints: result.hints };
  };

  it("finds a project by its name", () => {
    expect(project("Report #Work")).toEqual({ id: "p-work", name: "Work", title: "Report", hints: [] });
    expect(project("#Home fix the sink")).toEqual({ id: "p-home", name: "Home", title: "fix the sink", hints: [] });
  });

  it("ignores case, accents, spaces, _ and -", () => {
    for (const typed of ["#work", "#WORK", "#Work,"]) expect(project(`x ${typed}`).id).toBe("p-work");
    for (const typed of ["#Ședințe", "#ședințe", "#Sedinte", "#SEDINTE", "#Şedinţe"]) expect(project(`x ${typed}`).id).toBe("p-sedinte");
    for (const typed of ["#cafe", "#Café", "#CAFÉ"]) expect(project(`x ${typed}`).id).toBe("p-cafe");
    for (const typed of ["#SideHustle", "#side_hustle", "#side-hustle", "#Side Hustle", "#sidehustle"]) expect(project(`x ${typed} now`)).toMatchObject({ id: "p-side", title: "x now" });
    // A name with an emoji: letters and digits are enough.
    expect(project("x #house").id).toBe("p-house");
    expect(project("x #House").name).toBe("🏠 House");
  });

  it("takes the longest name that fits", () => {
    expect(project("Plan #Work Projects tomorrow")).toEqual({ id: "p-wp", name: "Work Projects", title: "Plan", hints: [] });
    expect(project("Plan #work projects")).toMatchObject({ id: "p-wp", title: "Plan" });
    expect(project("Plan #workprojects")).toMatchObject({ id: "p-wp", title: "Plan" });
    expect(project("Plan #Work stuff")).toMatchObject({ id: "p-work", title: "Plan stuff" });
    expect(read("Plan #Work Projects tomorrow").tokens).toEqual([
      { kind: "project", start: 5, end: 19, text: "#Work Projects" },
      { kind: "date", start: 20, end: 28, text: "tomorrow" },
    ]);
    // A name stops at punctuation.
    expect(project("Plan #Work, Projects")).toMatchObject({ id: "p-work", title: "Plan, Projects" });
  });

  it("takes the most exact name, then the first listed, when names compare the same", () => {
    const projects = [
      { id: "lower", name: "work" },
      { id: "upper", name: "Work" },
      { id: "dash", name: "Home-Office" },
      { id: "space", name: "Home Office" },
      { id: "plain", name: "Resume" },
      { id: "accent", name: "Résumé" },
    ];
    expect(project("x #Work", { projects }).id).toBe("upper");
    expect(project("x #work", { projects }).id).toBe("lower");
    expect(project("x #WORK", { projects }).id).toBe("lower");
    expect(project("x #Home-Office", { projects }).id).toBe("dash");
    expect(project("x #Home Office", { projects }).id).toBe("space");
    expect(project("x #home_office", { projects }).id).toBe("dash");
    expect(project("x #homeoffice", { projects }).id).toBe("dash");
    expect(project("x #Résumé", { projects }).id).toBe("accent");
    expect(project("x #résumé", { projects }).id).toBe("accent");
    expect(project("x #resume", { projects }).id).toBe("plain");
    expect(project("x #RESUMÉ", { projects }).id).toBe("plain");
  });

  it("leaves an unknown project in the name and says so", () => {
    expect(project("Report #Garden")).toEqual({ id: null, name: null, title: "Report #Garden", hints: ["No project “Garden”, so #Garden stays in the name."] });
    expect(project("Report #x")).toMatchObject({ title: "Report #x", hints: ["No project “x”, so #x stays in the name."] });
    expect(project("Report #garden.")).toMatchObject({ title: "Report #garden.", hints: ["No project “garden”, so #garden stays in the name."] });
  });

  it("reads only a # at the start of a word, and says nothing about #123", () => {
    for (const text of ["Learn C#", "Fix bug #123", "Use # signs", "a#Work", "##", "#!", "##Work", "#@Work", "#..."]) {
      const result = read(text);
      expect(result.projectId).toBeNull();
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });

  it("reads the last project; an earlier one stays in the name", () => {
    expect(project("Report #Home #Work")).toEqual({ id: "p-work", name: "Work", title: "Report #Home", hints: ["Only the last project is read, so “#Home” stays in the name."] });
  });

  it("is not confused by names that are words of the object model", () => {
    const projects = [{ id: "c", name: "constructor" }];
    expect(project("x #constructor", { projects }).id).toBe("c");
    expect(project("x #toString", { projects }).hints).toEqual(["No project “toString”, so #toString stays in the name."]);
    expect(project("x #__proto__", { projects: [] }).id).toBeNull();
    expect(read("constructor toString __proto__ hasOwnProperty valueOf").title).toBe("constructor toString __proto__ hasOwnProperty valueOf");
  });

  it("copes with many projects", () => {
    const projects = Array.from({ length: 2000 }, (_, at) => ({ id: `p${at}`, name: `Project ${at}` }));
    expect(project("x #project 1999", { projects }).id).toBe("p1999");
    expect(project("x #Project_42", { projects }).id).toBe("p42");
  });
});

describe("labels", () => {
  it("takes Notion's known labels only, in their spelling", () => {
    expect(read("Report @urgent")).toMatchObject({ title: "Report", labels: ["Urgent"], hints: [] });
    expect(read("Report @Waiting for Ann")).toMatchObject({ title: "Report Ann", labels: ["Waiting for"] });
    expect(read("Report @waiting_for")).toMatchObject({ title: "Report", labels: ["Waiting for"] });
    expect(read("Report @nope")).toMatchObject({ title: "Report @nope", labels: [], hints: ["No label “nope”, so @nope stays in the name."] });
    expect(read("Report @nope", { labels: [] }).hints).toEqual(["No label “nope”, so @nope stays in the name."]);
  });

  it("takes several labels once each, in the order typed", () => {
    expect(read("@errand Report @urgent @URGENT @Errand")).toMatchObject({ title: "Report", labels: ["Errand", "Urgent"] });
  });

  it("reads only an @ at the start of a word", () => {
    for (const text of ["Mail ann@example.com", "Reply to @", "a@urgent"]) {
      const result = read(text);
      expect(result.labels).toEqual([]);
      expect(result.title).toBe(text);
      expect(result.hints).toEqual([]);
    }
  });

  it("takes any label for Todoist, which makes new ones", () => {
    expect(read("Report @newlabel @Urgent", { sourceKind: "todoist", sourceName: "Todoist" })).toMatchObject({ title: "Report", labels: ["newlabel", "Urgent"] });
  });
});

describe("Markdown notes", () => {
  it("takes @label as a tag, any name", () => {
    expect(read("Buy milk @shopping @errand", markdown())).toMatchObject({ title: "Buy milk", labels: ["shopping", "Errand"], hints: [] });
    expect(read("Buy milk @ziua-de-mâine/acasă", markdown())).toMatchObject({ title: "Buy milk", labels: ["ziua-de-mâine/acasă"] });
    expect(read("Buy milk @shopping.", markdown())).toMatchObject({ title: "Buy milk.", labels: ["shopping"] });
  });

  it("leaves what cannot be a tag in the name and says so", () => {
    expect(read("Meet @2026", markdown())).toMatchObject({ title: "Meet @2026", labels: [], hints: ["“@2026” cannot be a tag, so it stays in the name."] });
    expect(read("Meet @a&b", markdown())).toMatchObject({ title: "Meet @a&b", labels: [], hints: ["“@a&b” cannot be a tag, so it stays in the name."] });
  });

  it("says so if the notes take no labels", () => {
    expect(read("Buy milk @errand", markdown({ caps: { ...MARKDOWN, labels: false } }))).toMatchObject({ title: "Buy milk @errand", labels: [], hints: ["There are no labels in Markdown notes, so @errand stays in the name."] });
  });

  it("keeps an unknown #word in the name as a tag, with no hint and no label", () => {
    expect(read("Buy milk #shopping tomorrow", markdown())).toMatchObject({ title: "Buy milk #shopping", labels: [], projectId: null, day: "2026-11-14", hints: [] });
    expect(read("Buy milk #shopping", markdown({ caps: { ...MARKDOWN, projects: false } })).hints).toEqual([]);
  });

  it("takes a #word that names a note as that note", () => {
    expect(read("Stand-up notes #daily", markdown())).toMatchObject({ title: "Stand-up notes", projectId: "mdp-daily", projectName: "Daily" });
    expect(read("Try it #Tickpane", markdown())).toMatchObject({ title: "Try it", projectId: "mdp-inbox" });
  });

  it("drops a time, as the notes keep dates only, and keeps the day", () => {
    expect(read("Call Ann tomorrow 15:00 p2", markdown())).toMatchObject({
      title: "Call Ann",
      day: "2026-11-14",
      time: null,
      due: { date: "2026-11-14" },
      priority: 3,
      hints: ["Dates in Markdown notes have no times, so 15:00 is left out."],
    });
  });
});

describe("what each source can keep", () => {
  it("reads everything for Notion with every property mapped", () => {
    const result = read("Report tomorrow at 15:00 p2 #Work @Urgent");
    expect(result).toEqual({
      title: "Report",
      day: "2026-11-14",
      time: "15:00",
      due: { date: "2026-11-14T15:00:00" },
      priority: 3,
      projectId: "p-work",
      projectName: "Work",
      labels: ["Urgent"],
      tokens: [
        { kind: "date", start: 7, end: 15, text: "tomorrow" },
        { kind: "time", start: 16, end: 24, text: "at 15:00" },
        { kind: "priority", start: 25, end: 27, text: "p2" },
        { kind: "project", start: 28, end: 33, text: "#Work" },
        { kind: "label", start: 34, end: 41, text: "@Urgent" },
      ],
      hints: [],
    });
  });

  it("leaves out p1 to p4 for Notion without a priority property", () => {
    const result = read("Report p2", { caps: { ...ALL, priorities: false } });
    expect(result).toMatchObject({ title: "Report", priority: null, hints: ["There are no priorities in Notion, so p2 is left out."] });
    expect(result.tokens).toEqual([{ kind: "priority", start: 7, end: 9, text: "p2" }]);
  });

  it("leaves @label in the name for Notion without a tags property", () => {
    expect(read("Report @Urgent", { caps: { ...ALL, labels: false } })).toMatchObject({ title: "Report @Urgent", labels: [], hints: ["There are no labels in Notion, so @Urgent stays in the name."] });
  });

  it("leaves #project in the name for Notion without a project property", () => {
    expect(read("Report #Work", { caps: { ...ALL, projects: false } })).toMatchObject({ title: "Report #Work", projectId: null, hints: ["There are no projects in Notion, so #Work stays in the name."] });
    expect(read("Fix #123", { caps: { ...ALL, projects: false } }).hints).toEqual([]);
  });

  it("for Google Tasks: no times, priorities or labels, and lists as projects", () => {
    const result = read("Buy milk tomorrow at 15:00 p1 @errand #Shopping", google());
    expect(result).toEqual({
      title: "Buy milk @errand",
      day: "2026-11-14",
      time: null,
      due: { date: "2026-11-14" },
      priority: null,
      projectId: "l-shop",
      projectName: "Shopping",
      labels: [],
      tokens: [
        { kind: "date", start: 9, end: 17, text: "tomorrow" },
        { kind: "time", start: 18, end: 26, text: "at 15:00" },
        { kind: "priority", start: 27, end: 29, text: "p1" },
        { kind: "project", start: 38, end: 47, text: "#Shopping" },
      ],
      hints: ["Dates in Google Tasks have no times, so 15:00 is left out.", "There are no priorities in Google Tasks, so p1 is left out.", "There are no labels in Google Tasks, so @errand stays in the name."],
    });
  });

  it("for Google Tasks a time alone still means today", () => {
    expect(read("Call Ann 3pm", google())).toMatchObject({ title: "Call Ann", day: TODAY, time: null, due: { date: TODAY }, hints: ["Dates in Google Tasks have no times, so 3pm is left out."] });
  });

  it("finds a Google task list with a space in its name", () => {
    expect(read("Call Ann #my tasks", google())).toMatchObject({ title: "Call Ann", projectId: "l-main" });
  });

  it("names the source in the hints, or says 'this source' without a name", () => {
    expect(read("Report p1", { caps: GOOGLE, sourceName: "" }).hints).toEqual(["There are no priorities in this source, so p1 is left out."]);
  });
});

describe("several dates, times and priorities", () => {
  it("reads the last date; the earlier ones stay in the name", () => {
    const result = read("Move from monday to friday");
    expect(result.day).toBe(TODAY);
    expect(result.title).toBe("Move from monday to");
    expect(result.hints).toEqual(["Only the last date is read, so “monday” stays in the name."]);
  });

  it("reads the last date even with on, by and due", () => {
    expect(read("Due on Monday, moved by 20 Nov")).toMatchObject({ day: "2026-11-20", title: "Due on Monday, moved", hints: ["Only the last date is read, so “Monday” stays in the name."] });
  });

  it("does not let a date that cannot be read push out one that can", () => {
    expect(read("tomorrow or 31 Feb")).toMatchObject({ day: "2026-11-14", title: "or 31 Feb", hints: ["“31 Feb” is not a date, so it stays in the name."] });
  });

  it("reads the last time", () => {
    expect(read("Call 3pm or 4pm")).toMatchObject({ time: "16:00", title: "Call 3pm or", hints: ["Only the last time is read, so “3pm” stays in the name."] });
  });

  it("puts the hints in the order of the text", () => {
    expect(read("p1 #Garden 31 Feb @nope 11/13 p2").hints).toEqual([
      "Only the last priority is read, so “p1” stays in the name.",
      "No project “Garden”, so #Garden stays in the name.",
      "“31 Feb” is not a date, so it stays in the name.",
      "No label “nope”, so @nope stays in the name.",
      "Dates with / are not read: write 13 Nov or 13.11.",
    ]);
  });
});

describe("quotes", () => {
  it("keep their text as typed and are removed", () => {
    const result = read('Read "tomorrow never dies" tomorrow');
    expect(result).toMatchObject({ title: "Read tomorrow never dies", day: "2026-11-14" });
    expect(result.tokens).toEqual([
      { kind: "quoted", start: 5, end: 26, text: '"tomorrow never dies"' },
      { kind: "date", start: 27, end: 35, text: "tomorrow" },
    ]);
  });

  it("work with curly and Romanian quote marks", () => {
    expect(read("Watch “p1 at 3pm” tonight")).toMatchObject({ title: "Watch p1 at 3pm tonight", priority: null, time: null });
    expect(read("Citește „mâine 3pm” azi")).toMatchObject({ title: "Citește mâine 3pm azi", time: null });
    expect(read("Citește „mâine 3pm“ azi")).toMatchObject({ title: "Citește mâine 3pm azi", time: null });
    expect(read("Say ”hi #Work” now")).toMatchObject({ title: "Say hi #Work now", projectId: null });
  });

  it("keep a #word or @word literal, with no hint", () => {
    expect(read('Tweet "#Work @Urgent p1 tomorrow"')).toMatchObject({ title: "Tweet #Work @Urgent p1 tomorrow", projectId: null, labels: [], priority: null, day: null, hints: [] });
  });

  it("leave an unmatched quote mark as text", () => {
    expect(read('Buy 27" monitor tomorrow')).toMatchObject({ title: 'Buy 27" monitor', day: "2026-11-14" });
    expect(read('Call "Ann tomorrow')).toMatchObject({ title: 'Call "Ann', day: "2026-11-14" });
    expect(read('"')).toMatchObject({ title: '"', tokens: [] });
    expect(read("“")).toMatchObject({ title: "“", tokens: [] });
    expect(read('a"b"c')).toMatchObject({ title: 'a"b"c', tokens: [] });
  });

  it("close only at the end of a word", () => {
    expect(read('"foo"bar baz" tomorrow')).toMatchObject({ title: 'foo"bar baz', day: "2026-11-14" });
  });

  it("may have punctuation or brackets around them", () => {
    expect(read('Say "hi", then go')).toMatchObject({ title: "Say hi, then go" });
    expect(read('Say ("tomorrow") now')).toMatchObject({ title: "Say (tomorrow) now", day: null });
    expect(read('Say "hi"!')).toMatchObject({ title: "Say hi!" });
  });

  it("stop phrases from running across them", () => {
    expect(read('in "3" days')).toMatchObject({ title: "in 3 days", day: null });
    expect(read('13 "Nov"')).toMatchObject({ title: "13 Nov", day: null });
    expect(read('next "monday"')).toMatchObject({ title: "next monday", day: null });
  });

  it("may be empty, or all there is", () => {
    expect(read('""')).toMatchObject({ title: "", tokens: [{ kind: "quoted", start: 0, end: 2, text: '""' }] });
    expect(read('"" tomorrow').title).toBe("");
    expect(read('""""').title).toBe('""');
    expect(read('"   "').title).toBe("");
  });
});

describe("offsets of what was understood", () => {
  it("count UTF-16 units, so emoji take two", () => {
    expect(read("🎉 Party tomorrow").tokens).toEqual([{ kind: "date", start: 9, end: 17, text: "tomorrow" }]);
    const family = "👨‍👩‍👧 dinner 7pm";
    expect(read(family).tokens).toEqual([{ kind: "time", start: 16, end: 19, text: "7pm" }]);
    expect(family.slice(16, 19)).toBe("7pm");
  });

  it("count after quotes and Romanian letters", () => {
    const text = "Ședință „buget” mâine 15:00 #Ședințe p2";
    const result = read(text);
    expect(result.title).toBe("Ședință buget mâine");
    expect(result.tokens).toEqual([
      { kind: "quoted", start: 8, end: 15, text: "„buget”" },
      { kind: "time", start: 22, end: 27, text: "15:00" },
      { kind: "project", start: 28, end: 36, text: "#Ședințe" },
      { kind: "priority", start: 37, end: 39, text: "p2" },
    ]);
  });

  it("cover a phrase of several words, with the spaces as typed", () => {
    expect(read("x  in   3  days").tokens).toEqual([{ kind: "date", start: 3, end: 15, text: "in   3  days" }]);
    expect(read("x 3   pm").tokens).toEqual([{ kind: "time", start: 2, end: 8, text: "3   pm" }]);
  });

  it("leave out punctuation after a word", () => {
    expect(read("x tomorrow, y").tokens).toEqual([{ kind: "date", start: 2, end: 10, text: "tomorrow" }]);
    expect(read("x #Work; y").tokens).toEqual([{ kind: "project", start: 2, end: 7, text: "#Work" }]);
  });

  it("include words separated by other kinds of space", () => {
    const text = `Call${NBSP}Ann\ttomorrow${EM_SPACE}at${NBSP}3pm`;
    const result = read(text);
    expect(result.title).toBe("Call Ann");
    expect(result.tokens.map((token) => token.text)).toEqual(["tomorrow", `at${NBSP}3pm`]);
  });
});

describe("the name around what was taken out", () => {
  it.each([
    ["Buy milk tomorrow, then call Ann", "Buy milk, then call Ann"],
    ["Buy eggs, milk, tomorrow, bread", "Buy eggs, milk, bread"],
    ["tomorrow: call Ann", "call Ann"],
    ["Tomorrow - call Ann", "call Ann"],
    ["Call Ann, tomorrow", "Call Ann"],
    ["Report – Friday", "Report"],
    ["Report — Friday 3pm p1", "Report"],
    ["Pay rent tomorrow!", "Pay rent!"],
    ["tomorrow.", ""],
    ["Call Ann; tomorrow", "Call Ann"],
    ["Plan x-ray tomorrow", "Plan x-ray"],
    ["Temperature -5 tomorrow", "Temperature -5"],
    ["tomorrow -5 degrees", "-5 degrees"],
    ["Ratio 3: tomorrow", "Ratio 3"],
    ["Call  tomorrow   Ann", "Call Ann"],
  ])("%s → %s", (text, title) => {
    expect(read(text).title).toBe(title);
  });

  it("never trims text in quotes", () => {
    expect(read('tomorrow "- x"').title).toBe("- x");
    expect(read('"- x" tomorrow').title).toBe("- x");
    expect(read('Report "Ann," tomorrow').title).toBe("Report Ann,");
    expect(read('"a," tomorrow, b').title).toBe("a,, b");
    expect(read('tomorrow ", x"').title).toBe(", x");
  });

  it("keeps punctuation the user typed where nothing was taken out", () => {
    expect(read("Buy eggs, milk, bread; call Ann: now -").title).toBe("Buy eggs, milk, bread; call Ann: now -");
    expect(read(", start with a comma").title).toBe(", start with a comma");
  });
});

describe("daylight saving", () => {
  const zoned = (zone: string, now: string) => ({ timeZone: zone, now: new Date(now) });
  const clock = (zone: string, instant: string) => new Intl.DateTimeFormat("en-GB", { timeZone: zone, hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(new Date(instant));

  it("has both zones in this runtime, with their changes of clocks (fails if not)", () => {
    expect(clock("Europe/Bucharest", "2026-03-29T00:59:00Z")).toBe("02:59");
    expect(clock("Europe/Bucharest", "2026-03-29T01:00:00Z")).toBe("04:00");
    expect(clock("Europe/Bucharest", "2026-10-25T00:59:00Z")).toBe("03:59");
    expect(clock("Europe/Bucharest", "2026-10-25T01:00:00Z")).toBe("03:00");
    expect(clock("America/New_York", "2026-03-08T06:59:00Z")).toBe("01:59");
    expect(clock("America/New_York", "2026-03-08T07:00:00Z")).toBe("03:00");
    expect(clock("America/New_York", "2026-11-01T05:59:00Z")).toBe("01:59");
    expect(clock("America/New_York", "2026-11-01T06:00:00Z")).toBe("01:00");
  });

  it("takes today in the zone named", () => {
    // 23:30 UTC on 13 November: already the 14th in Romania, still the 13th in New York.
    expect(read("x today", zoned("Europe/Bucharest", "2026-11-13T23:30:00Z")).day).toBe("2026-11-14");
    expect(read("x today", zoned("America/New_York", "2026-11-13T23:30:00Z")).day).toBe("2026-11-13");
    expect(read("x tomorrow", zoned("America/New_York", "2026-11-14T03:00:00Z")).day).toBe("2026-11-14");
  });

  const bucharest = (text: string, now = "2026-03-20T10:00:00Z") => read(text, zoned("Europe/Bucharest", now));
  const newYork = (text: string, now = "2026-03-01T15:00:00Z") => read(text, zoned("America/New_York", now));

  it("says when the clocks go forward over the time (Bucharest)", () => {
    expect(bucharest("Call 29 Mar 03:30")).toMatchObject({ day: "2026-03-29", time: "03:30", title: "Call", hints: ["There is no 03:30 on Sun 29 Mar here: the clocks go forward."] });
    expect(bucharest("Call 29 Mar 03:00").hints).toEqual(["There is no 03:00 on Sun 29 Mar here: the clocks go forward."]);
    expect(bucharest("Call 29 Mar 3:59am").hints).toEqual(["There is no 03:59 on Sun 29 Mar here: the clocks go forward."]);
    for (const time of ["02:59", "04:00", "12:00", "00:00", "23:59"]) expect(bucharest(`Call 29 Mar ${time}`).hints).toEqual([]);
    expect(bucharest("Call 28 Mar 03:30").hints).toEqual([]);
    expect(bucharest("Call 30 Mar 03:30").hints).toEqual([]);
    expect(bucharest("Call 28.03.2027 03:15").hints).toEqual(["There is no 03:15 on Sun 28 Mar here: the clocks go forward."]);
    expect(bucharest("Call 2027-03-28 04:00").hints).toEqual([]);
  });

  it("says when the clocks go back over the time (Bucharest)", () => {
    expect(bucharest("Call 25 Oct 03:30")).toMatchObject({ day: "2026-10-25", time: "03:30", hints: ["03:30 on Sun 25 Oct happens twice here: the clocks go back."] });
    expect(bucharest("Call 25 Oct 03:00").hints).toEqual(["03:00 on Sun 25 Oct happens twice here: the clocks go back."]);
    expect(bucharest("Call 25 Oct 03:59").hints).toEqual(["03:59 on Sun 25 Oct happens twice here: the clocks go back."]);
    for (const time of ["02:59", "04:00", "12:00"]) expect(bucharest(`Call 25 Oct ${time}`).hints).toEqual([]);
    expect(bucharest("Call 31 Oct 2027 3:45am").hints).toEqual(["03:45 on Sun 31 Oct happens twice here: the clocks go back."]);
    expect(bucharest("Call 1 Nov 2027 03:30").hints).toEqual([]);
  });

  it("says when the clocks go forward or back over the time (New York)", () => {
    expect(newYork("Call 8 Mar 2:30am")).toMatchObject({ day: "2026-03-08", time: "02:30", hints: ["There is no 02:30 on Sun 8 Mar here: the clocks go forward."] });
    expect(newYork("Call 8 Mar 02:00").hints).toEqual(["There is no 02:00 on Sun 8 Mar here: the clocks go forward."]);
    for (const time of ["01:59", "03:00", "12:00"]) expect(newYork(`Call 8 Mar ${time}`).hints).toEqual([]);
    expect(newYork("Call 1 Nov 01:30")).toMatchObject({ day: "2026-11-01", hints: ["01:30 on Sun 1 Nov happens twice here: the clocks go back."] });
    expect(newYork("Call 1 Nov 01:00").hints).toEqual(["01:00 on Sun 1 Nov happens twice here: the clocks go back."]);
    for (const time of ["00:59", "02:00", "12:00"]) expect(newYork(`Call 1 Nov ${time}`).hints).toEqual([]);
    expect(newYork("Call 14 Mar 2027 2am").hints).toEqual(["There is no 02:00 on Sun 14 Mar here: the clocks go forward."]);
    expect(newYork("Call 7 Nov 2027 1:15am").hints).toEqual(["01:15 on Sun 7 Nov happens twice here: the clocks go back."]);
  });

  it("goes by the zone named: the same wall time is fine in the other zone", () => {
    expect(newYork("Call 29 Mar 03:30").hints).toEqual([]);
    expect(newYork("Call 25 Oct 03:30").hints).toEqual([]);
    expect(bucharest("Call 8 Mar 02:30").hints).toEqual([]);
    expect(bucharest("Call 1 Nov 01:30").hints).toEqual([]);
    expect(read("Call 29 Mar 03:30", zoned("Asia/Tokyo", "2026-03-20T10:00:00Z")).hints).toEqual([]);
  });

  it("puts a time alone on that day too", () => {
    expect(bucharest("Call 03:30", "2026-03-29T00:30:00Z")).toMatchObject({ day: "2026-03-29", hints: ["There is no 03:30 on Sun 29 Mar here: the clocks go forward."] });
  });

  it("says nothing for a source without times", () => {
    expect(read("Call 29 Mar 03:30", { ...google(), ...zoned("Europe/Bucharest", "2026-03-20T10:00:00Z") }).hints).toEqual(["Dates in Google Tasks have no times, so 03:30 is left out."]);
  });

  it("keeps working with a zone it does not know, or the page's own", () => {
    expect(read("x tomorrow 03:30", { timeZone: "Not/A_Zone" })).toMatchObject({ day: "2026-11-14", time: "03:30" });
    expect(read("x tomorrow 03:30", { timeZone: "" })).toMatchObject({ day: "2026-11-14", time: "03:30" });
    expect(read("x tomorrow 03:30", { timeZone: undefined })).toMatchObject({ day: "2026-11-14", time: "03:30" });
  });
});

describe("robustness", () => {
  it("never throws on odd options", () => {
    const odd = [
      { now: new Date(Number.NaN) },
      { now: "yesterday" as unknown as Date },
      { caps: undefined as unknown as ParseOptions["caps"] },
      { projects: [null, { id: 1, name: "x" }, { id: "ok", name: "Ok" }] as unknown as ParseOptions["projects"] },
      { labels: [null, 3, "Fine"] as unknown as string[] },
      { projects: undefined as unknown as ParseOptions["projects"], labels: undefined as unknown as string[] },
      { sourceName: undefined as unknown as string },
      { sourceKind: "something" as unknown as ParseOptions["sourceKind"] },
    ];
    for (const over of odd) {
      for (const text of ["Buy milk tomorrow 3pm p1 #Ok @Fine", "", "#x @y"]) {
        expect(() => read(text, over)).not.toThrow();
        checkShape(text, read(text, over));
      }
    }
    expect(read("#Ok now", { projects: [null, { id: "ok", name: "Ok" }] as unknown as ParseOptions["projects"] }).projectId).toBe("ok");
    expect(() => parseAdd(undefined as unknown as string, options())).not.toThrow();
    expect(parseAdd(undefined as unknown as string, options()).title).toBe("");
    expect(() => parseAdd("x tomorrow", undefined as unknown as ParseOptions)).not.toThrow();
    expect(parseAdd("x tomorrow", undefined as unknown as ParseOptions).title).toBe("x");
  });

  it("never throws on 10,000 characters, and is quick about it", () => {
    const pieces = ["tomorrow", "sat", "13", "Nov", "13.11", "11/13", "at", "3pm", "p1", "#Work", "@Urgent", '"', "“", "„", "”", "🎉", "Ședință", "in", "3", "days", ",", "!!!", "#", "@"];
    let text = "";
    for (let at = 0; text.length < 10_000; at++) text += pieces[(at * 7) % pieces.length] + (at % 5 === 0 ? "" : " ");
    text = text.slice(0, 10_000);
    const started = performance.now();
    const result = read(text);
    expect(performance.now() - started).toBeLessThan(500);
    checkShape(text, result);

    for (const long of ["x".repeat(10_000), " ".repeat(10_000), '"'.repeat(10_000), "#".repeat(10_000), `#${"a".repeat(9_999)}`, "!".repeat(9_999) + "a", ", ".repeat(5_000), "🎉".repeat(5_000), "p1 ".repeat(3_333), `"${"a ".repeat(4_999)}"`, "tomorrow ".repeat(1_111)]) {
      const begun = performance.now();
      const parsed = read(long);
      expect(performance.now() - begun).toBeLessThan(500);
      checkShape(long, parsed);
    }
  });

  it("never throws on random text, and every result has the right shape", () => {
    // A fixed pseudo-random sequence, so a failure can be repeated.
    let seed = 20261113;
    const random = () => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return seed / 2147483648;
    };
    const pieces = [
      "tomorrow", "today", "tod", "sat", "sun", "wed", "mon", "Friday", "next", "this", "week", "on", "by", "due", "at", "in", "a", "2", "13", "31", "0",
      "days", "weeks", "months", "years", "Nov", "Feb", "may", "march", "of", "13th", "2027", "1960", "13.11", "31.02", "1.5", "12.50", "13.13", "13.11.27",
      "2026-11-20", "2026-02-30", "11/13", "1/2", "3pm", "3", "pm", "p.m.", "12am", "24:00", "15:00", "noon", "midnight", "13pm", "p1", "p4", "p5", "P2",
      "#Work", "#work", "#Work Projects", "#Ședințe", "#nope", "#123", "#", "C#", "@Urgent", "@nope", "@", "a@b.com", '"', "“", "”", "„", "(", ")",
      ",", ".", "!", ":", "-", "–", "🎉", "👨‍👩‍👧", "mâine", "ședință", NBSP, "\t", "constructor", "__proto__",
    ];
    const kinds: Partial<ParseOptions>[] = [{}, google(), markdown(), { caps: { ...ALL, priorities: false } }, { sourceKind: "todoist", sourceName: "Todoist" }, { timeZone: "Europe/Bucharest" }];
    for (let run = 0; run < 1500; run++) {
      const count = Math.floor(random() * 14);
      let text = "";
      for (let at = 0; at < count; at++) text += pieces[Math.floor(random() * pieces.length)] + (random() < 0.85 ? " " : random() < 0.5 ? "" : "  ");
      const over = kinds[run % kinds.length];
      const result = read(text, over);
      checkShape(text, result);
      // With nothing understood, the name is the text as typed.
      if (result.tokens.length === 0) expect(result.title).toBe(text.replace(/\s+/g, " ").trim());
    }
  });
});

describe("speed", () => {
  it("parses a 200-character line well under a millisecond", () => {
    const line = "Ședință cu echipa despre bugetul pe 2027 și „planul” tomorrow at 15:30 p2 #Work Projects @Urgent, apoi sun-l pe Ion despre raport; next week maybe 13 Nov or 13.11 or 11/13 #Home";
    expect(line.length).toBeGreaterThanOrEqual(150);
    const padded = line.padEnd(200, " x");
    const projects = () => Array.from({ length: 300 }, (_, at) => ({ id: `p${at}`, name: `Project number ${at}` })).concat(PROJECTS);
    const settings = options({ projects: projects() });
    // The best of three batches, so that a moment of load on the PC (a build
    // running beside the tests) does not count as slowness of the parser.
    const timed = (make: () => ParseOptions) => {
      for (let at = 0; at < 100; at++) parseAdd(padded, make());
      const runs = 500;
      let best = Infinity;
      for (let batch = 0; batch < 3; batch++) {
        const made = Array.from({ length: runs }, make);
        const started = performance.now();
        for (const each of made) parseAdd(padded, each);
        best = Math.min(best, (performance.now() - started) / runs);
      }
      return best;
    };
    // Well under a millisecond on a PC; CI's shared runners are slower, but a
    // parser gone wrong (work growing with the square of the line) is far slower still.
    const ci = (globalThis as unknown as { process?: { env?: Record<string, string | undefined> } }).process?.env?.CI;
    const limit = ci ? 3 : 1;
    // The same list on every key press, and a new list each time (nothing kept from the last parse).
    expect(timed(() => settings)).toBeLessThan(limit);
    expect(timed(() => options({ projects: projects() }))).toBeLessThan(limit);
    expect(parseAdd(padded, settings)).toMatchObject({ day: TODAY, time: "15:30", priority: 3, projectId: "p-home", labels: ["Urgent"] });
    // The last date written is 13 Nov, today (a bare 13.11 is no date).
  });
});

describe("the list of names it keeps between key presses", () => {
  it("notices a list changed in place", () => {
    const projects = [{ id: "a", name: "Garden" }];
    const settings = options({ projects });
    expect(parseAdd("x #Garden", settings).projectId).toBe("a");
    projects[0] = { id: "b", name: "Kitchen" };
    expect(parseAdd("x #Garden", settings).projectId).toBeNull();
    expect(parseAdd("x #Kitchen", settings).projectId).toBe("b");
    projects.push({ id: "c", name: "Garden" });
    expect(parseAdd("x #Garden", settings).projectId).toBe("c");
    // Same names, other ids: the id comes from the list as it is now.
    projects[1] = { id: "d", name: "Garden" };
    expect(parseAdd("x #Garden", settings).projectId).toBe("d");
  });

  it("notices labels changed in place", () => {
    const labels = ["Urgent"];
    const settings = options({ labels });
    expect(parseAdd("x @urgent", settings).labels).toEqual(["Urgent"]);
    labels[0] = "Later";
    expect(parseAdd("x @urgent", settings).labels).toEqual([]);
    expect(parseAdd("x @later", settings).labels).toEqual(["Later"]);
  });
});

describe("readDates off", () => {
  it("keeps date and time words in the name", () => {
    const parsed = read("Dentist tomorrow at 3pm p1", { readDates: false });
    expect(parsed.title).toBe("Dentist tomorrow at 3pm");
    expect(parsed.day).toBeNull();
    expect(parsed.time).toBeNull();
    expect(parsed.due).toBeNull();
    expect(parsed.priority).toBe(4);
    expect(parsed.tokens.map((token) => token.kind)).toEqual(["priority"]);
    expect(parsed.hints).toEqual([]);
  });

  it("still reads projects, labels and quotes", () => {
    const parsed = read('Call Ann friday #Work @Urgent "p2"', { readDates: false });
    expect(parsed.title).toBe("Call Ann friday p2");
    expect(parsed.projectId).toBe("p-work");
    expect(parsed.labels).toEqual(["Urgent"]);
    expect(parsed.day).toBeNull();
  });

  it("reads dates by default and when true", () => {
    expect(read("x tomorrow").day).toBe(plus(TODAY, 1));
    expect(read("x tomorrow", { readDates: true }).day).toBe(plus(TODAY, 1));
  });

  it("leaves a lone time and weekday alone too", () => {
    const parsed = read("Meet 15:00 on Monday", { readDates: false });
    expect(parsed.title).toBe("Meet 15:00 on Monday");
    expect(parsed.due).toBeNull();
  });
});
