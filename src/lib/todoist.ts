// Todoist objects as the backend forwards them. Field names follow the Todoist
// API (snake_case), unlike the rest of the app. Every source's tasks come in
// these shapes; `source` says whose they are, set by the page as it merges the
// shown sources (src/lib/lanes.ts), and never part of an id.

import type { PendingMark, SourceKind } from "./backend";

export interface Due {
  /** `YYYY-MM-DD`, or a date-time when the task has a time of day. */
  date: string;
  datetime?: string | null;
  /** Set when the time is fixed to a time zone rather than "floating". */
  timezone?: string | null;
  /** The text the date was entered as, such as "every monday". */
  string: string;
  /** The language `string` is in. */
  lang?: string | null;
  is_recurring: boolean;
}

/** A due date to give a task. Todoist fills in whatever is left out. */
export interface DueInput {
  /**
   * `YYYY-MM-DD` for a whole day, `YYYY-MM-DDTHH:MM:SS` for a wall-clock time,
   * or the same ending in `Z` for a fixed instant in UTC.
   */
  date: string;
  /** Kept when the time is fixed to a time zone. */
  timezone?: string | null;
  /**
   * For a repeating task: the rule as it was typed. Sent back with `lang` and
   * `is_recurring`, so that moving one occurrence does not stop the repeating.
   */
  string?: string;
  lang?: string;
  is_recurring?: boolean;
}

export interface Task {
  id: string;
  content: string;
  description: string;
  project_id: string | null;
  section_id: string | null;
  parent_id: string | null;
  child_order: number;
  day_order: number;
  /** 1 (normal) to 4 (urgent). The Todoist apps show 4 as "P1". */
  priority: number;
  due: Due | null;
  labels: string[];
  /** The source it belongs to, which every action on it is sent to. */
  source?: SourceKind;
}

export interface Project {
  id: string;
  name: string;
  /** A Todoist colour name such as `berry_red`. */
  color: string;
  parent_id: string | null;
  child_order: number;
  inbox_project: boolean;
  source?: SourceKind;
}

export interface Section {
  id: string;
  project_id: string | null;
  name: string;
  section_order: number;
  source?: SourceKind;
}

export interface Label {
  id: string;
  name: string;
  color: string;
  source?: SourceKind;
}

export interface SavedFilter {
  id: string;
  name: string;
  query: string;
  item_order: number;
  source?: SourceKind;
}

/** A task the user ticked off that Todoist has not confirmed as done yet. */
export interface ClosingTask {
  id: string;
  /** Todoist has not been told yet, so Undo still works. */
  undoable: boolean;
  source?: SourceKind;
}

/** A completion made here that the service has confirmed. */
export interface ClosedTask {
  id: string;
  /** When, in Unix ms: a repeating task has one for each time it was done. */
  at: number;
  source?: SourceKind;
}

/** The open tasks and everything needed to show them. */
export interface TaskData {
  tasks: Task[];
  projects: Project[];
  sections: Section[];
  labels: Label[];
  filters: SavedFilter[];
  /** Still in `tasks`, but on their way out: the lists leave them out. */
  closing: ClosingTask[];
  /** Completions made here that went through, in the last two days; absent from an older payload. */
  closed?: ClosedTask[];
  /** Changes made while the service could not be reached, already laid over `tasks`; absent from an older payload. */
  pending?: PendingMark[];
  /** Counts up with each reading the engine makes; absent from an older payload. */
  seq?: number;
  /** The source these are of; absent from data merged from several sources. */
  source?: SourceKind;
}

export const EMPTY_DATA: TaskData = { tasks: [], projects: [], sections: [], labels: [], filters: [], closing: [] };

/**
 * Whether `next` should take the place of `current`. A large payload can reach
 * the page after a smaller one the engine made later (it takes longer to send),
 * so one older than what is on show is dropped. Without numbers, the last one wins.
 */
export function isNewerData(current: TaskData, next: TaskData): boolean {
  return current.seq === undefined || next.seq === undefined || next.seq >= current.seq;
}

// Todoist's fixed colour palette, by the names the API uses.
const COLORS: Record<string, string> = {
  berry_red: "#b8256f",
  red: "#db4035",
  orange: "#ff9933",
  yellow: "#fad000",
  olive_green: "#afb83b",
  lime_green: "#7ecc49",
  green: "#299438",
  mint_green: "#6accbc",
  teal: "#158fad",
  sky_blue: "#14aaf5",
  light_blue: "#96c3eb",
  blue: "#4073ff",
  grape: "#884dff",
  violet: "#af38eb",
  lavender: "#eb96eb",
  magenta: "#e05194",
  salmon: "#ff8d85",
  charcoal: "#808080",
  grey: "#b8b8b8",
  taupe: "#ccac93",
};

export function colorOf(name: string | null | undefined): string {
  return COLORS[name ?? ""] ?? COLORS.charcoal;
}

/** 1 for P1 (urgent) through 4 for P4 (normal), numbered the way the Todoist apps do. */
export function priorityLevel(task: Pick<Task, "priority">): 1 | 2 | 3 | 4 {
  const stored = Math.min(4, Math.max(1, Math.round(task.priority)));
  return (5 - stored) as 1 | 2 | 3 | 4;
}

/** The other way round: what Todoist stores for the apps' P1 to P4. */
export function storedPriority(level: 1 | 2 | 3 | 4): number {
  return 5 - level;
}

/** A leading "* " marks a task that cannot be completed, which Todoist uses as a heading. */
export function isCompletable(task: Pick<Task, "content">): boolean {
  return !task.content.startsWith("* ");
}

/** Task names may contain Markdown; show them as plain text. */
export function plainText(markdown: string): string {
  return (
    markdown
      // A leading "* " marks a task that cannot be completed (used as a heading).
      .replace(/^\* /, "")
      // [text](url) -> text
      .replace(/\[([^\]]+)\]\([^)\s]+(?:\s+"[^"]*")?\)/g, "$1")
      // **bold** and __bold__, then *italic* and _italic_. The delimiters must hug
      // the text and not sit inside a word, so snake_case names are left alone.
      .replace(/(^|[^\w*])(\*\*|__)(?=\S)(.+?)(?<=\S)\2(?![\w*])/g, "$1$3")
      .replace(/(^|[^\w*])(\*|_)(?=\S)(.+?)(?<=\S)\2(?![\w*])/g, "$1$3")
      .replace(/`([^`]+)`/g, "$1")
      .trim()
  );
}
