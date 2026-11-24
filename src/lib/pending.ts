// Changes made while the service could not be reached wait in a queue on the
// Rust side and are sent later. The words and rules the pages use for them
// live here, as pure functions, so they can be tested.

import type { PendingItem, PendingMark, SourceKind } from "./backend";
import { formatTime } from "./dates";
import { plainText } from "./todoist";

/** A task that has been added here but not yet at the service has an id made up by the backend. */
export const PENDING_PREFIX = "pending:";

export function isPendingId(id: string | null | undefined): boolean {
  return typeof id === "string" && id.startsWith(PENDING_PREFIX);
}

/** The footer's count: "2 waiting to send"; null (nothing shown) at 0. */
export function pendingLabel(count: number | null | undefined): string | null {
  if (!count || count < 1) return null;
  return `${count} waiting to send`;
}

/** Under the connect form, while changes made earlier still wait: they go to whichever account is connected. */
export function waitingForAccount(count: number): string {
  const changes = count === 1 ? "1 change made earlier is" : `${count} changes made earlier are`;
  return `${changes} waiting, and will be sent to the account you connect here.`;
}

/** The title of the small mark on a row with a change waiting. */
export function pendingMarkTitle(sourceName: string): string {
  return `Waiting to be sent to ${sourceName}`;
}

/** What to tell the user when an add could not reach the service and was kept. */
export function queuedAddMessage(sourceName: string): string {
  return `Saved. It is added when ${sourceName} can be reached.`;
}

/**
 * The mark that belongs to a task (or temporary task), if one does; the first
 * wins. With `source` (the task's, in merged data), only a mark of that source.
 */
export function markFor(marks: PendingMark[] | undefined, id: string, source?: SourceKind | null): PendingMark | null {
  return marks?.find((mark) => mark.id === id && (!source || !mark.source || mark.source === source)) ?? null;
}

/** What a row of the task list may do. A task still waiting to be added cannot be ticked, edited, moved or rescheduled. */
export function rowActions(id: string): { tick: boolean; edit: boolean } {
  const settled = !isPendingId(id);
  return { tick: settled, edit: settled };
}

/** A line under a pending row: "Waiting since 10:42 · could not reach Todoist". */
export function pendingWhen(item: PendingItem, sourceName: string, time: (at: number) => string = formatTime): string {
  const parts = [`Waiting since ${time(item.madeAt)}`];
  if (item.attempts > 0 || item.lastError !== null) parts.push(`could not reach ${sourceName}`);
  return parts.join(" · ");
}

/** "Tried 3 times"; null for the first try or none. */
export function pendingTries(item: PendingItem): string | null {
  return item.attempts > 1 ? `Tried ${item.attempts} times` : null;
}

/** The question to ask before discarding an item, or null when it can simply go. */
export function discardQuestion(item: PendingItem, sourceName: string): string | null {
  return item.kind === "add" && item.uncertain
    ? `It may have reached ${sourceName} already. Discard it here anyway?`
    : null;
}

/** What a row of the pending list shows. */
export interface PendingRow {
  id: string;
  label: string;
  when: string;
  tries: string | null;
  /** The service's own words for the last failure, for a tooltip; null when none. */
  detail: string | null;
  /** Asked before discarding; null when it goes at once. */
  question: string | null;
  /** The source whose queue holds it: what `discardPending` is sent with, and in multi mode the row's source mark. Null when the item does not say. */
  source: SourceKind | null;
  /** What that source is called, as `when` and `question` name it. */
  sourceName: string;
}

/**
 * The rows of the pending list, oldest first. `sourceName` names the source
 * the texts speak of: one name for one source, or, with several shown, a
 * function that names each item's own source (`sourceNameFor(ui, kind)`).
 */
export function pendingRows(
  items: PendingItem[],
  sourceName: string | ((source: SourceKind | null) => string),
  time: (at: number) => string = formatTime,
): PendingRow[] {
  return [...items]
    .sort((a, b) => a.madeAt - b.madeAt)
    .map((item) => {
      const source = item.source ?? null;
      const name = typeof sourceName === "string" ? sourceName : sourceName(source);
      return {
        id: item.id,
        // Task names can hold Markdown (Todoist's bold, links); the rows show plain text.
        label: plainText(item.label),
        when: pendingWhen(item, name, time),
        tries: pendingTries(item),
        detail: item.lastError,
        question: discardQuestion(item, name),
        source,
        sourceName: name,
      };
    });
}
