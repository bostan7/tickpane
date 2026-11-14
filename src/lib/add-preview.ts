// What the add box does with the typed text of a source that does not read it
// (Notion, Google Tasks, Markdown notes): what the live preview shows under the
// field, and which values go to `addTask`. Pure functions on top of the parser
// (`parse-add.ts`), so that the components stay thin and the rules are tested.

import type { AddExtra, Capabilities, SourceKind } from "./backend";
import { formatDayHeading, formatTime, type Day } from "./dates";
import { addBoxDue } from "./source";
import { parseAdd, type ParsedAdd } from "./parse-add";
import type { DueInput, Project } from "./todoist";

/** Said on Enter when the typed text has nothing left once the day, priority and so on are taken out. */
export const NAME_NEEDED = "Type a name for the task.";
/** The line that goes with the usual hint while there is nothing to preview. */
export const QUOTES_HINT = 'Put words in "quotes" to keep them as typed.';

/** One understood part of the typed text, as a chip. */
export interface Chip {
  kind: "day" | "time" | "priority" | "project" | "label";
  text: string;
  /** What it is, for a tooltip and a screen reader. */
  title: string;
  /** For a priority chip: 1 (P1, urgent) to 4, as the apps number it. */
  level?: 1 | 2 | 3 | 4;
  /** For a project chip: the project, for its colour. */
  project?: Project;
}

export interface AddInput {
  text: string;
  now: Date;
  /** Today, and the day weeks start on. */
  today: Day;
  weekStart: number;
  caps: Pick<Capabilities, "timesOfDay" | "priorities" | "labels" | "projects">;
  sourceKind: SourceKind;
  sourceName: string;
  projects: Project[];
  /** The label names the source knows. */
  labels: string[];
  /** The day and the time (as typed) chosen with the buttons under the field. */
  pickedDay: Day | null;
  pickedTime: string;
  /** The project the box would use without the text naming one: the list chosen, or null. */
  listId: string | null;
}

export interface AddPlan {
  /** The name of the task. */
  title: string;
  due: DueInput | null;
  /** The project the text named, else `AddInput.listId`. */
  projectId: string | null;
  /** 1 (normal) to 4 (urgent), only when the text had one. */
  priority: 1 | 2 | 3 | 4 | null;
  labels: string[];
  /** Why the task cannot be added as typed, as a sentence; null when it can. */
  problem: string | null;
  /** What was understood, in the order the preview shows it. */
  chips: Chip[];
  /** Sentences about what was left alone, and about the buttons winning. */
  hints: string[];
  /** "Adds “Dentist”": what the name will be, when parts were taken out of the text. */
  summary: string | null;
  /** The preview has nothing to say: show the usual hint line and the one about quotes. */
  idle: boolean;
  /** A day or a time was chosen with the buttons, so dates in the text are not read. */
  datesPicked: boolean;
}

/** The day as the preview's chip says it: "Tomorrow · Sat 14 Nov", with the year when it is not this year's. */
export function dayChipText(day: Day, today: Day): string {
  const text = formatDayHeading(day, today);
  return day.slice(0, 4) === today.slice(0, 4) ? text : `${text} ${day.slice(0, 4)}`;
}

/** A time of day as the chip says it, in the PC's way of writing time. */
export function timeChipText(time: string): string {
  const [hour, minute] = time.split(":").map(Number);
  if (!Number.isFinite(hour) || !Number.isFinite(minute)) return time;
  return formatTime(new Date(2000, 0, 1, hour, minute).getTime());
}

/** The words for a label chip: Markdown notes write them as tags. */
export const labelChipText = (label: string, kind: SourceKind): string => `${kind === "markdown" ? "#" : "@"}${label}`;

/** Works out what the typed text means and what the preview shows. */
export function planAdd(input: AddInput): AddPlan {
  const typed = input.text.trim();
  const datesPicked = input.pickedDay !== null || input.pickedTime.trim() !== "";
  const settings = {
    now: input.now,
    weekStart: input.weekStart,
    caps: input.caps,
    sourceKind: input.sourceKind,
    sourceName: input.sourceName,
    projects: input.projects,
    labels: input.labels,
  };
  // A day or a time chosen with the buttons wins: the words are then part of the name.
  const parsed: ParsedAdd = parseAdd(input.text, { ...settings, readDates: !datesPicked });

  const hints = [...parsed.hints];
  let due = parsed.due;
  let day = parsed.day;
  let time = parsed.time;
  let problem: string | null = null;
  if (datesPicked) {
    const chosen = addBoxDue(input.pickedDay, input.pickedTime, input.today, input.caps.timesOfDay);
    problem = chosen.problem;
    due = chosen.due;
    day = input.pickedDay ?? (due ? input.today : null);
    time = due ? timeOf(due.date) : null;
    // Said so that nobody wonders why "tomorrow" was not read.
    const ignored = parseAdd(input.text, settings).tokens.find((token) => token.kind === "date" || token.kind === "time");
    if (ignored) hints.unshift(`You chose a day or a time with the buttons, so “${ignored.text}” stays in the name.`);
  }

  const projectId = parsed.projectId ?? input.listId;
  const chips: Chip[] = [];
  if (day !== null) chips.push({ kind: "day", text: dayChipText(day, input.today), title: datesPicked ? "The day chosen with the buttons" : "Due" });
  if (time !== null) chips.push({ kind: "time", text: timeChipText(time), title: "At" });
  if (parsed.priority !== null) {
    const level = (5 - parsed.priority) as 1 | 2 | 3 | 4;
    chips.push({ kind: "priority", text: `P${level}`, title: `Priority ${level}`, level });
  }
  if (parsed.projectId !== null) {
    const project = input.projects.find((each) => each.id === parsed.projectId);
    if (project) chips.push({ kind: "project", text: project.name, title: "Project", project });
  }
  for (const label of parsed.labels) chips.push({ kind: "label", text: labelChipText(label, input.sourceKind), title: "Label" });

  if (typed !== "" && parsed.title === "" && problem === null) problem = NAME_NEEDED;
  const summary = parsed.title !== "" && parsed.title !== collapse(typed) ? `Adds “${parsed.title}”` : null;

  return {
    title: parsed.title,
    due,
    projectId,
    priority: parsed.priority,
    labels: parsed.labels,
    problem,
    chips,
    hints,
    summary,
    idle: chips.length === 0 && hints.length === 0 && summary === null,
    datesPicked,
  };
}

/** What goes to `addTask` besides the text and the due date: only what the text gave. */
export function addExtra(plan: Pick<AddPlan, "priority" | "labels">): AddExtra | undefined {
  const extra: AddExtra = {};
  if (plan.priority !== null) extra.priority = plan.priority;
  if (plan.labels.length > 0) extra.labels = plan.labels;
  return Object.keys(extra).length > 0 ? extra : undefined;
}

/** The lines of the note under the preview while it has nothing to say: the usual hint, then the one about quotes. */
export function idleLines(hint: string): string[] {
  return hint !== "" ? [hint, QUOTES_HINT] : [QUOTES_HINT];
}

function collapse(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}

/** "HH:MM" of a floating date-time such as "2026-11-14T15:00:00". */
function timeOf(datetime: string): string | null {
  const match = /T(\d{2}:\d{2})/.exec(datetime);
  return match ? match[1] : null;
}
