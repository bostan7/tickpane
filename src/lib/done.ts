// "Done today": which of the completions the backend lists fall on today (the
// same today as the Today view's: the PC's own day), and how the widget words
// them. Pure functions, so the rules can be tested.

import type { DoneToday, SourceKind } from "./backend";
import { dayOf, formatTime } from "./dates";
import { plainText } from "./todoist";

/** One completion, as the list shows it. */
export interface DoneRow {
  key: string;
  id: string;
  /** The task's name as plain text. */
  name: string;
  /** When it was completed, written the way the lists write a time. */
  time: string;
  projectId: string | null;
  repeats: boolean;
  /** Why Restore is not offered, as a sentence; null when it is. */
  noRestore: string | null;
  /**
   * The source it was completed in (null when the list does not say): what
   * Restore is sent with, whose projects `projectId` is among, and, in multi
   * mode, the row's source mark and its "In Notion" texts.
   */
  source: SourceKind | null;
}

/** Today's completions, newest first; none while there is no list yet. From several sources, merged first (`mergeDone`). */
export function doneRows(done: DoneToday | null, now: Date): DoneRow[] {
  if (!done) return [];
  const today = dayOf(now);
  return done.items
    .filter((entry) => dayOf(new Date(entry.completedAt)) === today)
    .sort((a, b) => b.completedAt - a.completedAt)
    .map((entry) => ({
      key: entry.key,
      id: entry.id,
      name: plainText(entry.content) || "A task",
      time: formatTime(entry.completedAt),
      projectId: entry.projectId,
      repeats: entry.repeats,
      noRestore: entry.noRestore,
      source: entry.source ?? done.sourceKind ?? null,
    }));
}

/** "1 done today", "3 done today". */
export function doneLabel(count: number): string {
  return `${count} done today`;
}

/**
 * What to say under the list about where it comes from: nothing when it is
 * Todoist's own, up to date. For one source's list; with several shown,
 * `doneNoteOf` in src/lib/lanes.ts says it for each.
 */
export function doneNote(done: DoneToday | null, time: (at: number) => string = formatTime): string | null {
  if (!done || (done.problem === null && done.staleSince === null)) return null;
  if (done.source === "widget") return `Only the tasks completed in this widget are listed. ${done.problem ?? ""}`.trim();
  if (done.staleSince !== null) return `As of ${time(done.staleSince)}. ${done.problem ?? ""}`.trim();
  return done.problem;
}
