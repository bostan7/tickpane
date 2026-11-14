// Finding tasks by what the user types: words are matched without regard to
// case or accents (so "scoala" finds "ȘCOALĂ"), every word must be found
// somewhere in the task, and the places where they are found are given as
// ranges of the original text so that the page can highlight them. Pure
// functions, so the rules can be tested.

/** A stretch of a text, as UTF-16 offsets into the original, end exclusive. */
export interface Range {
  start: number;
  end: number;
}

/** Letters that do not decompose into a base letter and a mark, folded by hand. */
const SPECIAL: Record<string, string> = { ß: "ss", ł: "l", đ: "d", ø: "o", æ: "ae", œ: "oe", ı: "i" };

/**
 * The text with case and accents folded, one code point at a time, so that
 * `map` says exactly where in the original each folded character came from.
 * A letter can fold to two characters (ß to "ss"); both then map to the
 * letter. `map` has one extra entry, the length of the original, for the end.
 */
export function fold(text: string): { folded: string; map: number[] } {
  let folded = "";
  const map: number[] = [];
  let offset = 0;
  for (const point of text) {
    let piece = point.normalize("NFD").toLowerCase();
    piece = piece.replace(/[ßłđøæœı]/gu, (letter) => SPECIAL[letter]).replace(/\p{M}/gu, "");
    for (let index = 0; index < piece.length; index++) map.push(offset);
    folded += piece;
    offset += point.length;
  }
  map.push(offset);
  return { folded, map };
}

/** The most words of a query that are looked for. */
const MAX_TERMS = 8;

/** The words of a query, folded, empty ones and repeats left out, at most 8. */
export function terms(query: string): string[] {
  const words = fold(query).folded.split(/\s+/u).filter((word) => word !== "");
  return [...new Set(words)].slice(0, MAX_TERMS);
}

/** Folded start positions of every place `term` is found in `folded`. */
function occurrences(folded: string, term: string): number[] {
  const found: number[] = [];
  if (term === "") return found;
  for (let at = folded.indexOf(term); at !== -1; at = folded.indexOf(term, at + 1)) found.push(at);
  return found;
}

/** Sorts ranges and joins those that overlap or touch. */
function merge(ranges: Range[]): Range[] {
  const sorted = [...ranges].sort((a, b) => a.start - b.start || a.end - b.end);
  const merged: Range[] = [];
  for (const range of sorted) {
    const last = merged[merged.length - 1];
    if (last && range.start <= last.end) last.end = Math.max(last.end, range.end);
    else merged.push({ ...range });
  }
  return merged;
}

/** Every place any of the terms is found in `text`, sorted and merged. */
export function findAll(text: string, wanted: string[]): Range[] {
  if (text === "" || wanted.length === 0) return [];
  const { folded, map } = fold(text);
  const ranges: Range[] = [];
  for (const term of wanted) {
    for (const at of occurrences(folded, term)) {
      const start = map[at];
      // The end is the end of the letter the last folded character came from: after any other folded characters of that same letter.
      let last = at + term.length;
      while (last < folded.length && map[last] === map[last - 1]) last++;
      ranges.push({ start, end: map[last] });
    }
  }
  return merge(ranges);
}

export interface Searchable {
  name: string;
  /** Null when descriptions are not searched. */
  description: string | null;
  project: string | null;
  labels: string[];
}

export interface Match {
  /** Higher is a better match. */
  score: number;
  name: Range[];
  description: Range[];
  project: Range[];
  /** One list of ranges for each label, in the order of `labels`. */
  labels: Range[][];
}

const isWordChar = (character: string) => /[\p{L}\p{N}]/u.test(character);

/**
 * A term as it is looked for in labels: without the # or @ that tags and
 * labels are written with (an Obsidian #tag, a Todoist @label), which the
 * labels themselves do not hold. "#errand" finds the label "errand". In the
 * other fields the term is looked for as typed, so "#tag" still finds an
 * inline tag that stays in a name.
 */
export function labelTerm(term: string): string {
  return /^[#@]./u.test(term) ? term.slice(1) : term;
}

/**
 * How well one term matches: 4 when a word of the name starts with it, 3 when
 * it is inside the name, 2 in the project or a label, 1 in the description;
 * 0 when it is nowhere.
 */
function termScore(term: string, folded: { name: string; description: string | null; project: string | null; labels: string[] }): number {
  const inName = occurrences(folded.name, term);
  if (inName.some((at) => at === 0 || !isWordChar(folded.name[at - 1]))) return 4;
  if (inName.length > 0) return 3;
  const inLabels = labelTerm(term);
  if ((folded.project !== null && folded.project.includes(term)) || folded.labels.some((label) => label.includes(inLabels))) return 2;
  if (folded.description !== null && folded.description.includes(term)) return 1;
  return 0;
}

/** Null unless every term is found in at least one field. */
export function matchTask(fields: Searchable, wanted: string[]): Match | null {
  if (wanted.length === 0) return null;
  const folded = {
    name: fold(fields.name).folded,
    description: fields.description === null ? null : fold(fields.description).folded,
    project: fields.project === null ? null : fold(fields.project).folded,
    labels: fields.labels.map((label) => fold(label).folded),
  };
  let score = 0;
  for (const term of wanted) {
    const best = termScore(term, folded);
    if (best === 0) return null;
    score += best;
  }
  return {
    score,
    name: findAll(fields.name, wanted),
    description: fields.description === null ? [] : findAll(fields.description, wanted),
    project: fields.project === null ? [] : findAll(fields.project, wanted),
    labels: fields.labels.map((label) => findAll(label, wanted.map(labelTerm))),
  };
}

export interface Snippet {
  text: string;
  marks: Range[];
}

/**
 * About `width` characters of `text` around its first mark, with "…" where
 * the text is cut, and the marks moved to match (marks that fall outside the
 * piece are dropped, those that stick out are cut).
 */
export function snippet(text: string, marks: Range[], width = 80): Snippet {
  if (marks.length === 0 || text.length <= width) return { text, marks: marks.map((mark) => ({ ...mark })) };

  const first = marks[0];
  let from = Math.max(0, first.start - Math.floor(width / 3));
  let to = Math.min(text.length, from + width);
  from = Math.max(0, to - width);
  // Never cut in the middle of a character that takes two UTF-16 units.
  if (from > 0 && /[\uDC00-\uDFFF]/.test(text[from])) from++;
  if (to < text.length && /[\uD800-\uDBFF]/.test(text[to - 1])) to--;

  const lead = from > 0 ? "…" : "";
  const shifted: Range[] = [];
  for (const mark of marks) {
    const start = Math.max(mark.start, from);
    const end = Math.min(mark.end, to);
    if (start < end) shifted.push({ start: start - from + lead.length, end: end - from + lead.length });
  }
  return { text: `${lead}${text.slice(from, to)}${to < text.length ? "…" : ""}`, marks: shifted };
}
