// What the widget's search box and the "show it in the list" step need beyond
// search.ts and views.ts: a text cut into marked and unmarked pieces, what the
// box says, and which views to look in for a task. Pure functions, so the
// rules can be tested; Widget.svelte, SearchBox.svelte and Highlight.svelte do the rest.

import type { SourceKind } from "./backend";
import type { Range } from "./search";
import { terms } from "./search";
import type { Project, Task } from "./todoist";
import type { SearchFields, View } from "./views";

export interface MarkPart {
  text: string;
  marked: boolean;
}

/**
 * `text` cut at the edges of `marks`, so that each piece can be shown marked
 * or not. Marks are expected sorted and apart, as search.ts gives them; any
 * that overlap, run past the text or are empty are clipped or left out.
 */
export function markParts(text: string, marks: Range[]): MarkPart[] {
  const parts: MarkPart[] = [];
  let at = 0;
  for (const mark of marks) {
    const start = Math.max(at, Math.min(mark.start, text.length));
    const end = Math.min(text.length, mark.end);
    if (end <= start) continue;
    if (start > at) parts.push({ text: text.slice(at, start), marked: false });
    parts.push({ text: text.slice(start, end), marked: true });
    at = end;
  }
  if (at < text.length || parts.length === 0) parts.push({ text: text.slice(at), marked: false });
  return parts;
}

/** "a", "a and b", "a, b and c". */
function joined(words: string[]): string {
  if (words.length <= 1) return words.join("");
  return `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`;
}

/**
 * The search field's tooltip: what is searched, in the source's own words.
 * Google Tasks has notes and lists, Notion has tags, and Markdown notes have
 * notes (the files a task is in) and tags.
 */
export function searchTitle(kind: SourceKind, fields: SearchFields): string {
  const words = ["names"];
  if (fields.descriptions) words.push(kind === "googletasks" || kind === "microsofttodo" ? "notes" : "descriptions");
  if (fields.projects) words.push(kind === "googletasks" || kind === "microsofttodo" ? "lists" : kind === "markdown" ? "notes" : "projects");
  if (fields.labels) words.push(kind === "notion" || kind === "markdown" ? "tags" : "labels");
  return `Searches ${joined(words)}`;
}

/** What the search box says under its field while nothing has been typed. */
export const SEARCH_HINT = "Enter opens the first · ↓ goes to the list · Esc closes";

/**
 * The line under the search field: the hint while the query has no words,
 * else how many tasks match, and that only the first `shown` are listed.
 */
export function searchStatus(query: string, shown: number, total: number): string {
  if (terms(query).length === 0) return SEARCH_HINT;
  if (total === 0) return "No tasks match";
  if (total > shown) return `Showing ${shown} of ${total}. Type more to narrow it.`;
  return total === 1 ? "1 task" : `${total} tasks`;
}

/**
 * The views to look in, in order, to show a task the user wants to see (a
 * search result, the focus task, a reminder): the view on screen, Today,
 * Upcoming, the task's own project where the source has projects and the
 * project is known, then every project. On the Timeline, Today is left out:
 * the Timeline lists what Today lists, and a task it lists stays on it.
 */
export function placeCandidates(current: View, task: Pick<Task, "project_id"> | null | undefined, projects: Pick<Project, "id">[], hasProjects: boolean): View[] {
  const candidates: View[] = [current, ...(current.kind === "day" ? [] : [{ kind: "today" } as View]), { kind: "upcoming" }];
  const projectId = task?.project_id ?? null;
  if (hasProjects && projectId !== null && projects.some((each) => each.id === projectId)) {
    candidates.push({ kind: "project", projectId });
  }
  candidates.push({ kind: "projects" });
  // The view on screen is looked at first; a second look at the same view finds nothing new.
  return candidates.filter((view, index) => candidates.findIndex((other) => sameView(other, view)) === index);
}

/** Whether two views show the same thing. */
export function sameView(a: View, b: View): boolean {
  if (a.kind !== b.kind) return false;
  if (a.kind === "project" && b.kind === "project") return a.projectId === b.projectId;
  if (a.kind === "filter" && b.kind === "filter") return a.query === b.query;
  return true;
}
