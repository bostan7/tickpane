// The quick-add parser for sources that do not read the text of a new task
// themselves (Notion, Google Tasks, Markdown notes). It reads a few English
// phrases the way Todoist does: a day, a time, p1 to p4, #project and @label,
// and says in short sentences what it left alone and why. The page shows the
// result live under the field, so what is understood is seen before Enter.
//
// Pure: no Svelte, no Tauri. Dates are worked out on calendar days, never by
// adding milliseconds, so a change of clocks cannot move a day. It never
// throws, whatever is typed.

import type { Capabilities, SourceKind } from "./backend";
import { addDays, dayOf, weekdayOf, type Day } from "./dates";
import { clockText, dueInput, parseTime, type ClockTime } from "./edits";
import type { DueInput } from "./todoist";

export interface ParseOptions {
  /** The local clock. */
  now: Date;
  /** The first day of the week, 0 (Sunday) to 6 (Saturday): UiState.firstWeekday. */
  weekStart: number;
  caps: Pick<Capabilities, "timesOfDay" | "priorities" | "labels" | "projects">;
  /** "markdown": @label is a tag the source writes as #label, and an unknown #word stays as a tag. */
  sourceKind: SourceKind | "markdown";
  /** What the source is called, for the hints. */
  sourceName: string;
  projects: { id: string; name: string }[];
  /** Known label names. Notion takes only these; Markdown takes any tag. */
  labels: string[];
  /** The PC's IANA time zone; undefined for the zone the page runs in. Tests name one. */
  timeZone?: string;
  /**
   * False: date and time words are not read; they stay in the name, as when a
   * day or time was picked with the buttons, which then wins. Default true.
   */
  readDates?: boolean;
}

export type TokenKind = "date" | "time" | "priority" | "project" | "label" | "quoted";

/** A part of the typed text that was understood. Offsets are UTF-16 indices into the typed text. */
export interface ParsedToken {
  kind: TokenKind;
  start: number;
  end: number;
  text: string;
}

export interface ParsedAdd {
  /** The name: the typed text without what was understood and without the quote marks, spaces collapsed, trimmed. "" when nothing is left. */
  title: string;
  day: Day | null;
  /** "HH:MM", only for a source with times of day. */
  time: string | null;
  /** dueInput(day, time, null), or null without a day. */
  due: DueInput | null;
  /** As Task.priority: p1 → 4 … p4 → 1. Null when none was typed or the source has none. */
  priority: 1 | 2 | 3 | 4 | null;
  projectId: string | null;
  projectName: string | null;
  labels: string[];
  /** What was understood, in text order. */
  tokens: ParsedToken[];
  /** Sentences about what was not read, or not kept. */
  hints: string[];
}

export function parseAdd(text: string, options: ParseOptions): ParsedAdd {
  const typed = typeof text === "string" ? text : "";
  try {
    return parse(typed, options);
  } catch {
    // Not expected; the add box must keep working all the same.
    return { ...nothing(), title: collapse(typed) };
  }
}

// ---------------------------------------------------------------------------
// Words of the language.

// No "tod": it is a name too ("Call Tod about the invoice").
const RELATIVE = new Map<string, number>([
  ["today", 0],
  ["tomorrow", 1],
  ["tmr", 1],
  ["tmrw", 1],
]);

/** Weekday names: the day (0 Sunday) and whether the word is also an ordinary word (sat, sun, wed). */
const WEEKDAYS = new Map<string, { day: number; ambiguous: boolean }>();
for (const [day, names] of [
  [0, ["sunday", "sun"]],
  [1, ["monday", "mon"]],
  [2, ["tuesday", "tue", "tues"]],
  [3, ["wednesday", "wed"]],
  [4, ["thursday", "thu", "thur", "thurs"]],
  [5, ["friday", "fri"]],
  [6, ["saturday", "sat"]],
] as const) {
  for (const name of names) WEEKDAYS.set(name, { day, ambiguous: name === "sun" || name === "wed" || name === "sat" });
}

const MONTHS = new Map<string, number>();
for (const [month, names] of [
  [1, ["jan", "january"]],
  [2, ["feb", "february"]],
  [3, ["mar", "march"]],
  [4, ["apr", "april"]],
  [5, ["may"]],
  [6, ["jun", "june"]],
  [7, ["jul", "july"]],
  [8, ["aug", "august"]],
  [9, ["sep", "sept", "september"]],
  [10, ["oct", "october"]],
  [11, ["nov", "november"]],
  [12, ["dec", "december"]],
] as const) {
  for (const name of names) MONTHS.set(name, month);
}

type Unit = "day" | "week" | "month" | "year";
const UNITS = new Map<string, Unit>([
  ["day", "day"],
  ["days", "day"],
  ["week", "week"],
  ["weeks", "week"],
  ["month", "month"],
  ["months", "month"],
  ["year", "year"],
  ["years", "year"],
]);

/** Words that may come before a date and go with it: "on Friday", "by tomorrow", "due 13 Nov". "on" only before a weekday or a date. */
const DATE_PREFIXES = new Set(["on", "by", "due"]);
/** Words that may come before a time and go with it: "at 3pm", "by 17:00". */
const TIME_PREFIXES = new Set(["at", "by"]);

const WEEKDAY_LONG = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const WEEKDAY_SHORT = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTH_SHORT = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;
/** 13.11., 13.11.27, 13.11.2027: day first. Groups: day, month, the dot after the month, the year. */
const DOTTED_DATE = /^(\d{1,2})\.(\d{1,2})(?:(\.)(\d{4}|\d{2})?)?$/;
const SLASH_DATE = /^(\d{1,2})\/(\d{1,2})(?:\/(?:\d{4}|\d{2}))?$/;
const DAY_NUMBER = /^(\d{1,2})(?:st|nd|rd|th)?$/;
const YEAR = /^\d{4}$/;
const COUNT = /^\d{1,6}$/;
/** 3pm, 3:30pm, 3.30pm, 3p.m. */
const TIME_WITH_HALF = /^\d{1,2}(?:[:.]\d{2})?(?:[ap]m|[ap]\.m\.?)$/;
const TIME_NUMBER = /^\d{1,2}(?:[:.]\d{2})?$/;
const HALF = /^(?:[ap]m|[ap]\.m\.?)$/;
const TIME_24 = /^\d{1,2}:\d{2}$/;
const PRIORITY = /^p([1-4])$/;
/** Characters an Obsidian tag may have. */
const TAG = /^[\p{L}\p{N}\p{M}_\-/]+$/u;

/** Punctuation that may follow a word without being part of it: "tomorrow," "3pm." */
const PUNCTUATION = /[.,;:!?]/;
const SPACE = /\s/;

/** Quote marks: each opening one and the marks that close it. */
const QUOTES = new Map<string, string>([
  ['"', '"'],
  ["“", "”"],
  ["„", "”“"],
  ["”", "”"],
]);

const MAX_NAME_WORDS = 8;
const DAY_MS = 86_400_000;

// ---------------------------------------------------------------------------
// Hints. Short full sentences; what was typed is quoted.

const quoted = (text: string) => `“${text}”`;
const SLASH_HINT = "Dates with / are not read: write 13 Nov or 13.11.";
const notADate = (text: string) => `${quoted(text)} is not a date, so it stays in the name.`;
const notATime = (text: string) => `${quoted(text)} is not a time, so it stays in the name.`;
const tooFar = (text: string) => `${quoted(text)} is too far away, so it stays in the name.`;
const weekPassed = (day: number, text: string) => `${WEEKDAY_LONG[day]} has passed this week, so ${quoted(text)} stays in the name.`;
const noTimes = (source: string, text: string) => `Dates in ${source} have no times, so ${text} is left out.`;
const noPriorities = (source: string, text: string) => `There are no priorities in ${source}, so ${text} is left out.`;
const noLabels = (source: string, text: string) => `There are no labels in ${source}, so ${text} stays in the name.`;
const noProjects = (source: string, text: string) => `There are no projects in ${source}, so ${text} stays in the name.`;
const unknownProject = (name: string) => `No project “${name}”, so #${name} stays in the name.`;
const unknownLabel = (name: string) => `No label “${name}”, so @${name} stays in the name.`;
const notATag = (text: string) => `${quoted(text)} cannot be a tag, so it stays in the name.`;
const onlyLast = (what: string, text: string) => `Only the last ${what} is read, so ${quoted(text)} stays in the name.`;

function otherWeekday(day: Day, typed: number): string {
  const [year, month, date] = partsOf(day);
  return `${date} ${MONTH_SHORT[month - 1]} ${year} is a ${WEEKDAY_LONG[weekdayOf(day)]}, not a ${WEEKDAY_LONG[typed]}.`;
}

function clockHint(change: "gap" | "overlap", day: Day, time: ClockTime): string {
  const [, month, date] = partsOf(day);
  const when = `${WEEKDAY_SHORT[weekdayOf(day)]} ${date} ${MONTH_SHORT[month - 1]}`;
  return change === "gap" ? `There is no ${clockText(time)} on ${when} here: the clocks go forward.` : `${clockText(time)} on ${when} happens twice here: the clocks go back.`;
}

// ---------------------------------------------------------------------------
// Calendar days, as `YYYY-MM-DD`.

const pad = (value: number, width = 2) => String(value).padStart(width, "0");

function partsOf(day: Day): [number, number, number] {
  return [Number(day.slice(0, 4)), Number(day.slice(5, 7)), Number(day.slice(8, 10))];
}

function dayText(year: number, month: number, date: number): Day {
  return `${pad(year, 4)}-${pad(month)}-${pad(date)}`;
}

const isLeap = (year: number) => (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;

function daysInMonth(year: number, month: number): number {
  return month === 2 ? (isLeap(year) ? 29 : 28) : [4, 6, 9, 11].includes(month) ? 30 : 31;
}

function isDate(year: number, month: number, date: number): boolean {
  return year >= 1000 && year <= 9999 && month >= 1 && month <= 12 && date >= 1 && date <= daysInMonth(year, month);
}

/** The first day on or after `today` that is `date` `month`: this year's, else a later year's (29 Feb: the next leap year's). */
function nextDate(month: number, date: number, today: Day): Day | null {
  const [year] = partsOf(today);
  for (let later = 0; later <= 8; later++) {
    if (!isDate(year + later, month, date)) continue;
    const day = dayText(year + later, month, date);
    if (day >= today) return day;
  }
  return null;
}

/** A day typed with its month (and maybe its year); null when there is no such day. */
function namedDay(year: number | null, month: number, date: number, today: Day): Day | null {
  if (month < 1 || month > 12 || date < 1 || date > 31) return null;
  if (year !== null) return isDate(year, month, date) ? dayText(year, month, date) : null;
  return date <= (month === 2 ? 29 : daysInMonth(2001, month)) ? nextDate(month, date, today) : null;
}

/** `count` days, weeks, months or years after `today`; a month or a year on keeps the day of the month where it can (31 Jan + 1 month = 28 or 29 Feb). Null past year 9999. */
function later(today: Day, count: number, unit: Unit): Day | null {
  const [year, month, date] = partsOf(today);
  if (unit === "day" || unit === "week") {
    const days = unit === "week" ? count * 7 : count;
    if (days > 3_000_000) return null;
    const day = addDays(today, days);
    return /^\d{4}-\d{2}-\d{2}$/.test(day) ? day : null;
  }
  const index = unit === "month" ? year * 12 + (month - 1) + count : (year + count) * 12 + (month - 1);
  const toYear = Math.floor(index / 12);
  const toMonth = (index % 12) + 1;
  if (toYear > 9999) return null;
  return dayText(toYear, toMonth, Math.min(date, daysInMonth(toYear, toMonth)));
}

function startOfWeek(today: Day, weekStart: number): Day {
  return addDays(today, -((weekdayOf(today) - weekStart + 7) % 7));
}

const placeInWeek = (weekday: number, weekStart: number) => (weekday - weekStart + 7) % 7;

// ---------------------------------------------------------------------------
// Time zones: today's date where the PC is, and whether a wall time exists.

const zoneFormats = new Map<string, Intl.DateTimeFormat | null>();

function zoneFormat(zone: string | undefined): Intl.DateTimeFormat | null {
  const key = zone ?? "";
  const known = zoneFormats.get(key);
  if (known !== undefined) return known;
  let format: Intl.DateTimeFormat | null;
  try {
    format = new Intl.DateTimeFormat("en-US", { timeZone: zone, hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit" });
  } catch {
    format = null;
  }
  if (zoneFormats.size > 64) zoneFormats.clear();
  zoneFormats.set(key, format);
  return format;
}

interface Wall {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
}

function wallAt(format: Intl.DateTimeFormat, instant: number): Wall {
  const parts: Record<string, number> = {};
  for (const part of format.formatToParts(instant)) if (part.type !== "literal") parts[part.type] = Number(part.value);
  return { year: parts.year, month: parts.month, day: parts.day, hour: parts.hour % 24, minute: parts.minute, second: parts.second };
}

/** How far the zone's clocks are ahead of UTC at an instant, in whole minutes (as milliseconds). */
function offsetAt(format: Intl.DateTimeFormat, instant: number): number {
  const wall = wallAt(format, instant);
  const shown = Date.UTC(wall.year, wall.month - 1, wall.day, wall.hour, wall.minute, wall.second);
  return Math.round((shown - instant) / 60_000) * 60_000;
}

function todayIn(now: Date, zone: string | undefined): Day {
  if (zone !== undefined) {
    const format = zoneFormat(zone);
    if (format) {
      const wall = wallAt(format, now.getTime());
      if (isDate(wall.year, wall.month, wall.day)) return dayText(wall.year, wall.month, wall.day);
    }
  }
  return dayOf(now);
}

/** "gap" when the clocks jump over this wall time that day, "overlap" when they show it twice, else null. */
function clockChange(day: Day, time: ClockTime, zone: string | undefined): "gap" | "overlap" | null {
  const format = zoneFormat(zone);
  if (!format) return null;
  const [year, month, date] = partsOf(day);
  const wall = Date.UTC(year, month - 1, date, time.hour, time.minute);
  const before = offsetAt(format, wall - DAY_MS);
  const after = offsetAt(format, wall + DAY_MS);
  if (before === after) return null;
  let found = 0;
  for (const offset of [before, after]) {
    const shown = wallAt(format, wall - offset);
    if (shown.year === year && shown.month === month && shown.day === date && shown.hour === time.hour && shown.minute === time.minute) found++;
  }
  return found === 0 ? "gap" : found === 2 ? "overlap" : null;
}

// ---------------------------------------------------------------------------
// Names (projects, labels): compared without case, accents, spaces, _ and -.

/** The ways a name is compared, from the most exact to the loosest. */
const LEVELS = 5;
const nameKeyCache = new Map<string, string[]>();

function nameKeys(name: string): string[] {
  const known = nameKeyCache.get(name);
  if (known) return known;
  const lower = name.toLowerCase();
  const folded = lower.normalize("NFD").replace(/\p{M}/gu, "").normalize("NFC");
  const keys = [
    name,
    lower,
    folded,
    folded.replace(/[\s_-]/g, ""),
    // The loosest: letters and digits only, so "#home" finds "🏠 Home".
    folded.replace(/[^\p{L}\p{N}]/gu, ""),
  ];
  if (nameKeyCache.size > 10_000) nameKeyCache.clear();
  nameKeyCache.set(name, keys);
  return keys;
}

interface NameIndex {
  /** For each level, key → the first name (by list order) with that key. */
  levels: Map<string, number>[];
}

function indexNames(names: string[]): NameIndex {
  const levels = Array.from({ length: LEVELS }, () => new Map<string, number>());
  names.forEach((name, at) => {
    if (typeof name !== "string") return;
    const keys = nameKeys(name);
    for (let level = 0; level < LEVELS; level++) {
      const key = keys[level];
      if (key.trim() !== "" && !levels[level].has(key)) levels[level].set(key, at);
    }
  });
  return { levels };
}

const indexCache = new WeakMap<object, { names: string[]; index: NameIndex }>();

/** The index of `names`, kept while the page passes the same list with the same names: it parses on every key press. */
function indexFor(list: unknown, names: string[]): NameIndex {
  if (typeof list !== "object" || list === null) return indexNames(names);
  const known = indexCache.get(list);
  if (known && known.names.length === names.length && known.names.every((name, at) => name === names[at])) return known.index;
  const index = indexNames(names);
  indexCache.set(list, { names, index });
  return index;
}

/** The listed name `typed` stands for, and how exactly; null when none. */
function findName(index: NameIndex, typed: string, loosest = LEVELS - 1): { at: number; level: number } | null {
  const keys = nameKeys(typed);
  for (let level = 0; level <= loosest; level++) {
    const key = keys[level];
    if (key.trim() === "") continue;
    const at = index.levels[level].get(key);
    if (at !== undefined) return { at, level };
  }
  return null;
}

// ---------------------------------------------------------------------------
// Reading the text.

interface Word {
  start: number;
  end: number;
  raw: string;
  lower: string;
  /** The word without punctuation after it ("tomorrow," → "tomorrow"). */
  core: string;
  coreLower: string;
  /** Words with a quoted part between them are in different runs; no phrase spans a quoted part. */
  run: number;
}

interface Quote {
  start: number;
  end: number;
}

interface Ctx {
  text: string;
  words: Word[];
  today: Day;
  year: number;
  weekStart: number;
  options: ParseOptions;
  caps: { timesOfDay: boolean; priorities: boolean; labels: boolean; projects: boolean };
  sourceName: string;
  markdown: boolean;
  projectIndex: NameIndex | null;
  labelIndex: NameIndex | null;
  projects: { id: string; name: string }[];
  labels: string[];
}

type DateKind = "relative" | "weekday" | "absolute";

interface DateHit {
  first: number;
  last: number;
  end: number;
  /** Null: a date was written, but there is no such day; it stays in the name. */
  day: Day | null;
  hint: string | null;
  kind: DateKind;
  /** sat, sun, wed alone: a date only at the end of the text. */
  deferred: boolean;
}

interface TimeHit {
  first: number;
  last: number;
  end: number;
  time: ClockTime | null;
  hint: string | null;
}

interface Match {
  kind: Exclude<TokenKind, "quoted">;
  first: number;
  last: number;
  start: number;
  end: number;
  /** Understood and taken out of the name. False: it stays in the name (the hint says why, if anything needs saying). */
  ok: boolean;
  deferred: boolean;
  hint: string | null;
  /** The phrase without a leading on/by/due/at, for the hints. */
  shown: string;
  day?: Day;
  time?: ClockTime;
  level?: 1 | 2 | 3 | 4;
  project?: { id: string; name: string };
  label?: string;
}

function nothing(): ParsedAdd {
  return { title: "", day: null, time: null, due: null, priority: null, projectId: null, projectName: null, labels: [], tokens: [], hints: [] };
}

const collapse = (text: string) => text.replace(/\s+/g, " ").trim();

function opensAt(text: string, at: number): boolean {
  return at === 0 || /[\s([{]/.test(text[at - 1]);
}

function closesAt(text: string, at: number): boolean {
  return at + 1 >= text.length || /[\s.,;:!?)\]}]/.test(text[at + 1]);
}

/** Quoted parts: an opening mark at the start of a word, up to a closing mark at the end of one. An unmatched mark is text. */
function findQuotes(text: string): Quote[] {
  const quotes: Quote[] = [];
  const unclosed = new Set<string>();
  for (let at = 0; at < text.length; at++) {
    const closers = QUOTES.get(text[at]);
    if (closers === undefined || unclosed.has(text[at]) || !opensAt(text, at)) continue;
    let close = -1;
    for (let next = at + 1; next < text.length; next++) {
      if (closers.includes(text[next]) && closesAt(text, next)) {
        close = next;
        break;
      }
    }
    if (close < 0) {
      // No closing mark after here, so none after any later opening mark of this kind either.
      unclosed.add(text[at]);
      continue;
    }
    quotes.push({ start: at, end: close + 1 });
    at = close;
  }
  return quotes;
}

function wordsOf(text: string, quotes: Quote[]): Word[] {
  const words: Word[] = [];
  const split = (from: number, to: number, run: number) => {
    let at = from;
    while (at < to) {
      while (at < to && SPACE.test(text[at])) at++;
      if (at >= to) break;
      const start = at;
      while (at < to && !SPACE.test(text[at])) at++;
      const raw = text.slice(start, at);
      let coreEnd = raw.length;
      while (coreEnd > 0 && PUNCTUATION.test(raw[coreEnd - 1])) coreEnd--;
      const core = raw.slice(0, coreEnd);
      words.push({ start, end: at, raw, lower: raw.toLowerCase(), core, coreLower: core.toLowerCase(), run });
    }
  };
  let from = 0;
  quotes.forEach((quote, run) => {
    split(from, quote.start, run);
    from = quote.end;
  });
  split(from, text.length, quotes.length);
  return words;
}

/** Word `at`, if there is one in the same run. */
function wordIn(ctx: Ctx, at: number, run: number): Word | null {
  const word = ctx.words[at];
  return word !== undefined && word.run === run ? word : null;
}

/** For the last word of a phrase: the word as typed, else without the punctuation after it. */
function lastForm<T>(word: Word, read: (text: string) => T | null | undefined): { value: T; end: number } | null {
  const whole = read(word.lower);
  if (whole !== null && whole !== undefined) return { value: whole, end: word.end };
  if (word.core.length === word.raw.length || word.core.length === 0) return null;
  const core = read(word.coreLower);
  return core !== null && core !== undefined ? { value: core, end: word.start + word.core.length } : null;
}

/** For a word inside a phrase: the word, also with one of `allowed` after it ("Nov." "13,"); null with other punctuation. */
function innerForm(word: Word, allowed: string): string | null {
  if (word.core.length === word.raw.length) return word.lower;
  const after = word.raw.slice(word.core.length);
  return after.length === 1 && allowed.includes(after) && word.core.length > 0 ? word.coreLower : null;
}

// ---------------------------------------------------------------------------
// Dates.

function dateHit(first: number, last: number, end: number, day: Day | null, hint: string | null, kind: DateKind, deferred = false): DateHit {
  return { first, last, end, day, hint, kind, deferred };
}

function matchDate(ctx: Ctx, at: number, run: number, afterPrefix: boolean): DateHit | null {
  const word = wordIn(ctx, at, run);
  if (!word) return null;
  const { today } = ctx;

  // A weekday before a date only confirms it: "Fri 13 Nov", "Friday, 13 November".
  const named = WEEKDAYS.get(innerForm(word, ",.") ?? "");
  if (named) {
    const date = matchAbsolute(ctx, at + 1, run);
    if (date) {
      const hint = date.day !== null && weekdayOf(date.day) !== named.day ? otherWeekday(date.day, named.day) : date.hint;
      return { ...date, first: at, hint };
    }
  }

  const second = wordIn(ctx, at + 1, run);
  if (word.lower === "next" && second) {
    const week = lastForm(second, (text) => (text === "week" ? true : null));
    if (week) return dateHit(at, at + 1, week.end, addDays(startOfWeek(today, ctx.weekStart), 7), null, "relative");
    const weekday = lastForm(second, (text) => WEEKDAYS.get(text));
    if (weekday) return dateHit(at, at + 1, weekday.end, addDays(startOfWeek(today, ctx.weekStart), 7 + placeInWeek(weekday.value.day, ctx.weekStart)), null, "weekday");
  }
  if (word.lower === "this" && second) {
    const weekday = lastForm(second, (text) => WEEKDAYS.get(text));
    if (weekday) {
      const day = addDays(startOfWeek(today, ctx.weekStart), placeInWeek(weekday.value.day, ctx.weekStart));
      if (day >= today) return dateHit(at, at + 1, weekday.end, day, null, "weekday");
      return dateHit(at, at + 1, weekday.end, null, weekPassed(weekday.value.day, ctx.text.slice(word.start, weekday.end)), "weekday");
    }
  }
  if (word.lower === "in" && second) {
    const unitWord = wordIn(ctx, at + 2, run);
    const count = second.lower === "a" ? 1 : COUNT.test(second.lower) ? Number(second.lower) : null;
    const unit = unitWord && count !== null ? lastForm(unitWord, (text) => UNITS.get(text)) : null;
    if (unit && count !== null) {
      const day = later(today, count, unit.value);
      return dateHit(at, at + 2, unit.end, day, day === null ? tooFar(ctx.text.slice(word.start, unit.end)) : null, "relative");
    }
  }

  const relative = lastForm(word, (text) => RELATIVE.get(text));
  if (relative) return dateHit(at, at, relative.end, addDays(today, relative.value), null, "relative");

  const absolute = matchAbsolute(ctx, at, run);
  if (absolute) return absolute;

  const weekday = lastForm(word, (text) => WEEKDAYS.get(text));
  if (weekday) {
    const day = addDays(today, (weekday.value.day - weekdayOf(today) + 7) % 7);
    return dateHit(at, at, weekday.end, day, null, "weekday", weekday.value.ambiguous && !afterPrefix);
  }

  const slash = lastForm(word, (text) => {
    const match = SLASH_DATE.exec(text);
    return match && [match[1], match[2]].every((part) => Number(part) >= 1 && Number(part) <= 31) ? true : null;
  });
  if (slash) return dateHit(at, at, slash.end, null, SLASH_HINT, "absolute");
  return null;
}

/** A date written with its month: ISO, 13.11., 13 Nov, Nov 13, with or without the year. */
function matchAbsolute(ctx: Ctx, at: number, run: number): DateHit | null {
  const word = wordIn(ctx, at, run);
  if (!word) return null;
  const { today, text } = ctx;
  const resolved = (last: number, end: number, day: Day | null) => dateHit(at, last, end, day, day === null ? notADate(text.slice(word.start, end)) : null, "absolute");

  const iso = lastForm(word, (form) => ISO_DATE.exec(form));
  if (iso) {
    const [year, month, date] = [Number(iso.value[1]), Number(iso.value[2]), Number(iso.value[3])];
    return resolved(at, iso.end, isDate(year, month, date) ? dayText(year, month, date) : null);
  }

  const dotted = lastForm(word, (form) => {
    const match = DOTTED_DATE.exec(form);
    if (!match) return null;
    const [date, month] = [Number(match[1]), Number(match[2])];
    if (match[4] === undefined) {
      // Without a year, a date needs the dot after its month ("13.11."): "Python 3.12" and
      // "chapter 17.11" are numbers. And the month needs two digits: "1.5." is a number, not 1 May.
      if (match[3] === undefined || match[2].length !== 2) return null;
      if (date >= 1 && date <= 31 && month >= 1 && month <= 12) return { day: namedDay(null, month, date, today) };
      // Two numbers that could each be a day of the month: meant as a date, so say why it is not one.
      return date >= 1 && date <= 31 && month >= 1 && month <= 31 ? { day: null } : null;
    }
    const year = match[4].length === 2 ? 2000 + Number(match[4]) : Number(match[4]);
    return { day: isDate(year, month, date) ? dayText(year, month, date) : null };
  });
  if (dotted) return resolved(at, dotted.end, dotted.value.day);

  // "13 Nov", "13th Nov 2027", "13 of November", "13th of November, 2027".
  const date = DAY_NUMBER.exec(word.lower);
  if (date) {
    let monthAt = at + 1;
    if (wordIn(ctx, monthAt, run)?.lower === "of") monthAt++;
    const month = monthAndYear(ctx, monthAt, run);
    if (month) return resolved(month.last, month.end, namedDay(month.year, month.month, Number(date[1]), today));
  }

  // "Nov 13", "November 13th, 2027", "Nov. 13".
  const month = MONTHS.get(innerForm(word, ".") ?? "");
  const dayWord = wordIn(ctx, at + 1, run);
  if (month !== undefined && dayWord) {
    const inner = innerForm(dayWord, ",");
    const innerDate = inner !== null ? DAY_NUMBER.exec(inner) : null;
    const yearWord = wordIn(ctx, at + 2, run);
    const year = innerDate && yearWord ? lastForm(yearWord, (form) => yearOf(ctx, form)) : null;
    if (innerDate && year) return resolved(at + 2, year.end, namedDay(year.value, month, Number(innerDate[1]), today));
    const alone = lastForm(dayWord, (form) => DAY_NUMBER.exec(form));
    if (alone) return resolved(at + 1, alone.end, namedDay(null, month, Number(alone.value[1]), today));
  }
  return null;
}

/** A month name at `at`, with the year after it if there is one. */
function monthAndYear(ctx: Ctx, at: number, run: number): { month: number; year: number | null; last: number; end: number } | null {
  const word = wordIn(ctx, at, run);
  if (!word) return null;
  const inner = MONTHS.get(innerForm(word, ".,") ?? "");
  const yearWord = wordIn(ctx, at + 1, run);
  const year = inner !== undefined && yearWord ? lastForm(yearWord, (form) => yearOf(ctx, form)) : null;
  if (inner !== undefined && year) return { month: inner, year: year.value, last: at + 1, end: year.end };
  const month = lastForm(word, (form) => MONTHS.get(form));
  return month ? { month: month.value, year: null, last: at, end: month.end } : null;
}

/** A four-digit year that belongs to the date before it: from last year on, so "Mum's birthday 13 Nov 1960" keeps 1960 in the name. */
function yearOf(ctx: Ctx, text: string): number | null {
  if (!YEAR.test(text)) return null;
  const year = Number(text);
  return year >= ctx.year - 1 ? year : null;
}

// ---------------------------------------------------------------------------
// Times, priorities, projects, labels.

function matchTime(ctx: Ctx, at: number, run: number): TimeHit | null {
  const word = wordIn(ctx, at, run);
  if (!word) return null;
  const read = (first: number, last: number, end: number, typed: string): TimeHit => {
    const time = parseTime(typed);
    return { first, last, end, time: time ?? null, hint: time ? null : notATime(ctx.text.slice(word.start, end)) };
  };

  const named = lastForm(word, (text) => (text === "noon" ? { hour: 12, minute: 0 } : text === "midnight" ? { hour: 0, minute: 0 } : null));
  if (named) return { first: at, last: at, end: named.end, time: named.value, hint: null };

  const withHalf = lastForm(word, (text) => (TIME_WITH_HALF.test(text) ? text : null));
  if (withHalf) return read(at, at, withHalf.end, withHalf.value);

  const halfWord = wordIn(ctx, at + 1, run);
  if (halfWord && word.raw === word.core && TIME_NUMBER.test(word.lower)) {
    const half = lastForm(halfWord, (text) => (HALF.test(text) ? text : null));
    if (half) return read(at, at + 1, half.end, `${word.lower} ${half.value}`);
  }

  const clock = lastForm(word, (text) => (TIME_24.test(text) ? text : null));
  if (clock) return read(at, at, clock.end, clock.value);
  return null;
}

function matchPriority(ctx: Ctx, at: number): Match | null {
  const word = ctx.words[at];
  const found = lastForm(word, (text) => PRIORITY.exec(text));
  if (!found) return null;
  return { ...base("priority", at, at, word.start, found.end, ctx), level: Number(found.value[1]) as 1 | 2 | 3 | 4 };
}

function base(kind: Match["kind"], first: number, last: number, start: number, end: number, ctx: Ctx, shownFrom = start): Match {
  return { kind, first, last, start, end, ok: true, deferred: false, hint: null, shown: ctx.text.slice(shownFrom, end) };
}

/**
 * The listed name a `#…` or `@…` word stands for. A name may have spaces, so
 * the words after it are tried too; the longest match wins, then the most
 * exact one, then the first listed.
 */
function longestName(ctx: Ctx, at: number, index: NameIndex): { at: number; last: number; end: number } | null {
  const first = ctx.words[at];
  let best: { at: number; last: number; end: number; level: number } | null = null;
  for (let last = at; last < Math.min(ctx.words.length, at + MAX_NAME_WORDS); last++) {
    const word = ctx.words[last];
    if (word.run !== first.run) break;
    if (last > at) {
      // A name stops at punctuation, and at the next #… or @….
      const before = ctx.words[last - 1];
      if (before.core.length !== before.raw.length || word.raw[0] === "#" || word.raw[0] === "@") break;
    }
    const ends = word.core.length === word.raw.length || (last === at && word.core.length <= 1) ? [word.end] : [word.end, word.start + word.core.length];
    for (const end of ends) {
      const found = findName(index, ctx.text.slice(first.start + 1, end));
      if (found && (best === null || last > best.last || (last === best.last && found.level < best.level))) best = { at: found.at, last, end, level: found.level };
    }
  }
  return best;
}

/** What follows the sign of a single word, without punctuation after it. */
function signedName(word: Word): string {
  return (word.core.length > 1 ? word.core : word.raw).slice(1);
}

/** A `#…` or `@…` word that may name something: "##", "#!" and "@@" are just text. */
function isSigned(word: Word, sign: string): boolean {
  const name = signedName(word);
  return word.raw[0] === sign && name !== "" && name[0] !== "#" && name[0] !== "@" && /[\p{L}\p{N}\p{S}]/u.test(name);
}

function matchProject(ctx: Ctx, at: number): Match | null {
  const word = ctx.words[at];
  if (!isSigned(word, "#")) return null;
  const name = signedName(word);
  const shownEnd = word.start + 1 + name.length;
  const stays = (hint: string | null): Match => ({ ...base("project", at, at, word.start, shownEnd, ctx), ok: false, hint });
  // In Markdown notes a #word that is not a note is a tag, kept in the name as written; #123 is often an issue number.
  const quiet = ctx.markdown || /^\d+$/.test(name);
  if (!ctx.caps.projects) return stays(quiet ? null : noProjects(ctx.sourceName, `#${name}`));
  ctx.projectIndex ??= indexFor(ctx.options.projects, ctx.projects.map((each) => each.name));
  const found = longestName(ctx, at, ctx.projectIndex);
  if (!found) return stays(quiet ? null : unknownProject(name));
  const project = ctx.projects[found.at];
  return { ...base("project", at, found.last, word.start, found.end, ctx), project: { id: project.id, name: project.name } };
}

function matchLabel(ctx: Ctx, at: number): Match | null {
  const word = ctx.words[at];
  if (!isSigned(word, "@")) return null;
  const name = signedName(word);
  const shownEnd = word.start + 1 + name.length;
  const stays = (hint: string | null): Match => ({ ...base("label", at, at, word.start, shownEnd, ctx), ok: false, hint });
  if (!ctx.caps.labels) return stays(noLabels(ctx.sourceName, `@${name}`));
  ctx.labelIndex ??= indexFor(ctx.options.labels, ctx.labels);
  const kind = ctx.options.sourceKind;

  if (kind === "markdown" || kind === "todoist") {
    // Any name will do; a known one keeps its spelling. A Markdown tag has no spaces or signs and is not only digits.
    const typed = lastForm(word, (text) => {
      const label = text.slice(1);
      return label !== "" && (kind !== "markdown" || (TAG.test(label) && /\D/.test(label))) ? true : null;
    });
    if (!typed) return stays(notATag(ctx.text.slice(word.start, shownEnd)));
    const label = ctx.text.slice(word.start + 1, typed.end);
    const known = findName(ctx.labelIndex, label, 1);
    return { ...base("label", at, at, word.start, typed.end, ctx), label: known ? ctx.labels[known.at] : label };
  }

  // Notion: only the options the property has.
  const found = longestName(ctx, at, ctx.labelIndex);
  if (!found) return stays(unknownLabel(name));
  return { ...base("label", at, found.last, word.start, found.end, ctx), label: ctx.labels[found.at] };
}

function matchAt(ctx: Ctx, at: number): Match | null {
  const word = ctx.words[at];
  const { run } = word;

  if (DATE_PREFIXES.has(word.lower)) {
    const date = matchDate(ctx, at + 1, run, true);
    if (date && date.day !== null && (word.lower !== "on" || date.kind !== "relative")) return fromDate(ctx, date, at);
  }
  if (TIME_PREFIXES.has(word.lower)) {
    const time = matchTime(ctx, at + 1, run);
    if (time && time.time !== null) return fromTime(ctx, time, at);
  }
  const date = matchDate(ctx, at, run, false);
  if (date) return fromDate(ctx, date, at);
  const time = matchTime(ctx, at, run);
  if (time) return fromTime(ctx, time, at);
  return matchPriority(ctx, at) ?? matchProject(ctx, at) ?? matchLabel(ctx, at);
}

function fromDate(ctx: Ctx, hit: DateHit, first: number): Match {
  const match = base("date", first, hit.last, ctx.words[first].start, hit.end, ctx, ctx.words[hit.first].start);
  return { ...match, ok: hit.day !== null && !hit.deferred, deferred: hit.deferred, hint: hit.hint, day: hit.day ?? undefined };
}

function fromTime(ctx: Ctx, hit: TimeHit, first: number): Match {
  const match = base("time", first, hit.last, ctx.words[first].start, hit.end, ctx, ctx.words[hit.first].start);
  return { ...match, ok: hit.time !== null, hint: hit.hint, time: hit.time ?? undefined };
}

/** Words after which sat, sun or wed is a thing, not a day. */
const NOUN_MARKERS = new Set(["the", "a", "an", "my", "your", "his", "her", "its", "our", "their"]);

/**
 * sat, sun and wed are ordinary words too ("sun cream", "sat down"), so alone
 * they are a date only at the end of the text: when every word after them was
 * understood, no date comes later, and no article or possessive comes just before.
 */
function settleDeferred(ctx: Ctx, matches: Match[], lastRun: number): void {
  const byLastWord = new Map<number, Match>();
  for (const match of matches) byLastWord.set(match.last, match);
  let atEnd = true;
  let dateLater = false;
  for (let at = ctx.words.length - 1; at >= 0; ) {
    const match = byLastWord.get(at);
    if (match?.deferred) {
      match.deferred = false;
      // After an article or a possessive it is a noun ("read about the sun", "my wed").
      const before = match.first > 0 && ctx.words[match.first - 1].run === ctx.words[match.first].run ? ctx.words[match.first - 1].coreLower : "";
      if (atEnd && !dateLater && ctx.words[at].run === lastRun && !NOUN_MARKERS.has(before)) {
        match.ok = true;
        dateLater = true;
      } else {
        atEnd = false;
      }
    } else if (match?.ok) {
      if (match.kind === "date") dateLater = true;
    } else {
      atEnd = false;
    }
    at = match ? match.first - 1 : at - 1;
  }
}

// ---------------------------------------------------------------------------
// The name that is left.

interface Cut {
  start: number;
  end: number;
  /** "part": something understood; punctuation after it closes up to the text before it. "open"/"close": a quote mark. */
  role: "part" | "open" | "close";
}

interface Piece {
  text: string;
  /** Text inside quotes: never trimmed. */
  literal: boolean;
}

const JOINING = /[,;:]/;
const DASH = /[-–—]/;
const SPACE_OR_JOINING = /[\s,;:]/;

/** The name: the text between the cuts. What joined a removed part to the rest goes with it, but never text in quotes. */
function titleOf(text: string, cuts: Cut[]): string {
  cuts.sort((a, b) => a.start - b.start);
  const pieces: Piece[] = [];
  let kept = false;
  let at = 0;
  cuts.forEach((cut, index) => {
    if (cut.start < at) return;
    const piece = text.slice(at, cut.start);
    pieces.push({ text: piece, literal: cut.role === "close" });
    if (/\S/.test(piece)) kept = true;
    at = cut.end;
    if (cut.role !== "part" || at >= text.length || !PUNCTUATION.test(text[at])) return;
    if (!kept) {
      // Nothing before it: the punctuation after it goes too ("tomorrow: call Ann").
      const stop = cuts[index + 1]?.start ?? text.length;
      while (at < stop && PUNCTUATION.test(text[at])) at++;
    } else {
      // "Call Ann tomorrow, then Bob" → "Call Ann, then Bob".
      trimEnd(pieces, SPACE_OR_JOINING);
    }
  });
  pieces.push({ text: text.slice(at), literal: false });

  // "tomorrow - call Ann" → "call Ann": only when something was removed at the start.
  for (let index = 1; index < pieces.length && !/\S/.test(pieces[0].text); index++) {
    const piece = pieces[index];
    if (piece.literal) break;
    piece.text = piece.text.slice(joinerAtStart(piece.text));
    if (/\S/.test(piece.text)) break;
  }
  // "Call Ann, tomorrow" → "Call Ann": only when something was removed at the end.
  const lastPiece = pieces[pieces.length - 1];
  for (let index = pieces.length - 2; index >= 0 && !/\S/.test(lastPiece.text); index--) {
    const piece = pieces[index];
    if (piece.literal) break;
    piece.text = piece.text.slice(0, joinerAtEnd(piece.text));
    if (/\S/.test(piece.text)) break;
  }
  return collapse(pieces.map((piece) => piece.text).join(""));
}

/** Takes characters matching `pattern` off the end of the pieces, stopping at text in quotes. */
function trimEnd(pieces: Piece[], pattern: RegExp): void {
  while (pieces.length > 0) {
    const last = pieces[pieces.length - 1];
    if (last.literal) return;
    let end = last.text.length;
    while (end > 0 && pattern.test(last.text[end - 1])) end--;
    if (end > 0) {
      last.text = last.text.slice(0, end);
      return;
    }
    pieces.pop();
  }
}

/** Where the text starts after spaces, `,` `;` `:` and dashes standing alone. */
function joinerAtStart(text: string): number {
  let at = 0;
  for (;;) {
    while (at < text.length && SPACE.test(text[at])) at++;
    let next = at;
    while (next < text.length && JOINING.test(text[next])) next++;
    if (next === at) {
      while (next < text.length && DASH.test(text[next])) next++;
      // A dash before a word is part of it: "-5 degrees".
      if (next === at || (next < text.length && !SPACE.test(text[next]))) return at;
    }
    at = next;
  }
}

/** Where the text ends before spaces, `,` `;` `:` and dashes standing alone. */
function joinerAtEnd(text: string): number {
  let end = text.length;
  for (;;) {
    while (end > 0 && SPACE.test(text[end - 1])) end--;
    let mark = end;
    while (mark > 0 && JOINING.test(text[mark - 1])) mark--;
    if (mark === end) {
      while (mark > 0 && DASH.test(text[mark - 1])) mark--;
      // A dash after a word is part of it: "x-".
      if (mark === end || (mark > 0 && !SPACE.test(text[mark - 1]))) return end;
    }
    end = mark;
  }
}

// ---------------------------------------------------------------------------

function parse(text: string, options: ParseOptions): ParsedAdd {
  const given = (options ?? {}) as Partial<ParseOptions>;
  const caps = given.caps ?? ({} as ParseOptions["caps"]);
  const now = given.now instanceof Date && !Number.isNaN(given.now.getTime()) ? given.now : new Date();
  const zone = typeof given.timeZone === "string" && given.timeZone !== "" ? given.timeZone : undefined;
  const weekStart = typeof given.weekStart === "number" && Number.isFinite(given.weekStart) ? ((Math.trunc(given.weekStart) % 7) + 7) % 7 : 1;
  const today = todayIn(now, zone);
  const readDates = given.readDates !== false;
  const quotes = findQuotes(text);
  const ctx: Ctx = {
    text,
    words: wordsOf(text, quotes),
    today,
    year: partsOf(today)[0],
    weekStart,
    options: given as ParseOptions,
    caps: { timesOfDay: caps.timesOfDay === true, priorities: caps.priorities === true, labels: caps.labels === true, projects: caps.projects === true },
    sourceName: typeof given.sourceName === "string" && given.sourceName.trim() !== "" ? given.sourceName.trim() : "this source",
    markdown: given.sourceKind === "markdown",
    projectIndex: null,
    labelIndex: null,
    projects: Array.isArray(given.projects) ? given.projects.filter((each) => each && typeof each.name === "string" && typeof each.id === "string") : [],
    labels: Array.isArray(given.labels) ? given.labels.filter((each) => typeof each === "string") : [],
  };

  const matches: Match[] = [];
  for (let at = 0; at < ctx.words.length; ) {
    let match = matchAt(ctx, at);
    if (match && !readDates && (match.kind === "date" || match.kind === "time")) match = null;
    if (match) {
      matches.push(match);
      at = match.last + 1;
    } else {
      at++;
    }
  }
  settleDeferred(ctx, matches, quotes.length);

  // One date, one time, one priority, one project: the last one written.
  const winners = new Map<Match["kind"], Match>();
  for (const kind of ["date", "time", "priority", "project"] as const) {
    const found = matches.filter((match) => match.ok && match.kind === kind);
    const winner = found[found.length - 1];
    if (winner) winners.set(kind, winner);
    for (const match of found) {
      if (match === winner) continue;
      match.ok = false;
      match.hint = onlyLast(kind, match.shown);
    }
  }

  const dateWin = winners.get("date");
  const timeWin = winners.get("time");
  const priorityWin = winners.get("priority");
  const projectWin = winners.get("project");
  if (timeWin && !ctx.caps.timesOfDay) timeWin.hint = noTimes(ctx.sourceName, timeWin.shown);
  if (priorityWin && !ctx.caps.priorities) priorityWin.hint = noPriorities(ctx.sourceName, priorityWin.shown);

  // A time alone is today, also when the source keeps the day only.
  const day = dateWin?.day ?? (timeWin ? today : null);
  const clock = timeWin && ctx.caps.timesOfDay ? (timeWin.time ?? null) : null;
  // Each label once, as first typed; Notion and Obsidian compare them without case.
  const labels: string[] = [];
  const seen = new Set<string>();
  for (const match of matches) {
    if (!match.ok || match.kind !== "label" || match.label === undefined || seen.has(match.label.toLowerCase())) continue;
    seen.add(match.label.toLowerCase());
    labels.push(match.label);
  }

  const hints: string[] = [];
  const said = new Set<string>();
  const say = (hint: string | null | undefined) => {
    if (hint && !said.has(hint)) {
      said.add(hint);
      hints.push(hint);
    }
  };
  for (const match of [...matches].sort((a, b) => a.start - b.start)) say(match.hint);
  if (day !== null && clock !== null) {
    const change = clockChange(day, clock, zone);
    if (change) say(clockHint(change, day, clock));
  }

  const tokens: ParsedToken[] = [];
  const cuts: Cut[] = [];
  for (const match of matches) {
    if (!match.ok) continue;
    tokens.push({ kind: match.kind, start: match.start, end: match.end, text: text.slice(match.start, match.end) });
    cuts.push({ start: match.start, end: match.end, role: "part" });
  }
  for (const quote of quotes) {
    tokens.push({ kind: "quoted", start: quote.start, end: quote.end, text: text.slice(quote.start, quote.end) });
    cuts.push({ start: quote.start, end: quote.start + 1, role: "open" }, { start: quote.end - 1, end: quote.end, role: "close" });
  }
  tokens.sort((a, b) => a.start - b.start);

  return {
    title: titleOf(text, cuts),
    day,
    time: clock ? clockText(clock) : null,
    due: day === null ? null : dueInput(day, clock, null),
    priority: priorityWin && ctx.caps.priorities && priorityWin.level !== undefined ? ((5 - priorityWin.level) as 1 | 2 | 3 | 4) : null,
    projectId: projectWin?.project?.id ?? null,
    projectName: projectWin?.project?.name ?? null,
    labels,
    tokens,
    hints,
  };
}
