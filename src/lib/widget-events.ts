// What the widget page keeps while calendar events are changed from it: the
// id a dragged event goes by, which days an event can be dropped on, the
// events hidden while their delete waits for its Undo time, and those waiting
// deletes, each with a timer of its own. The writes themselves are the
// backend's (src/lib/backend.ts); the edits are src/lib/event-edits.ts.

import type { CalendarEvent } from "./backend";
import type { Day } from "./dates";
import { dropDayOf } from "./moves";

/**
 * What a dragged event's id starts with. No task's id does: the services'
 * own ids have no colon, the Markdown notes' start "md-" and those waiting
 * to be added "pending:".
 */
export const EVENT_DRAG_PREFIX = "event:";

/** The id a drag of the event `key` goes by, which no task's id can be. */
export function eventDragId(key: string): string {
  return `${EVENT_DRAG_PREFIX}${key}`;
}

/** The event key a drag's id stands for, or null when it is a task's. */
export function draggedEventKey(id: string): string | null {
  return id.startsWith(EVENT_DRAG_PREFIX) ? id.slice(EVENT_DRAG_PREFIX.length) : null;
}

/** The day an event dropped on a target (its `data-drop-day`) goes to; undefined when none: "No date" takes no event. */
export function eventDropDay(target: string | null | undefined): Day | undefined {
  const day = dropDayOf(target);
  return day === null ? undefined : day;
}

/** The events to show: all but those whose delete is waiting or under way. The same list when nothing is hidden. */
export function visibleEvents(events: readonly CalendarEvent[], hidden: ReadonlySet<string>): readonly CalendarEvent[] {
  return hidden.size === 0 ? events : events.filter((event) => !hidden.has(event.key));
}

/**
 * What stays hidden once the calendar's events are `events`: a key whose
 * delete still waits for its Undo time stays; any other only while the events
 * still have it (once gone, deleted here or elsewhere, there is nothing to
 * hide). The same set when nothing changes, so that nothing is redrawn.
 */
export function stillHidden(hidden: ReadonlySet<string>, events: readonly CalendarEvent[], waiting: (key: string) => boolean): ReadonlySet<string> {
  if (hidden.size === 0) return hidden;
  const present = new Set(events.map((event) => event.key));
  const kept = [...hidden].filter((key) => waiting(key) || present.has(key));
  return kept.length === hidden.size ? hidden : new Set(kept);
}

/** `set` with `key` in it, as a new set. */
export function withKey(set: ReadonlySet<string>, key: string): ReadonlySet<string> {
  return set.has(key) ? set : new Set([...set, key]);
}

/** `set` without `key`, as a new set. */
export function withoutKey(set: ReadonlySet<string>, key: string): ReadonlySet<string> {
  if (!set.has(key)) return set;
  const next = new Set(set);
  next.delete(key);
  return next;
}

/**
 * Deletes that wait for their Undo time before they are sent, one timer for
 * each event, so that a later action taking the Undo bar does not hold back or
 * cancel an earlier delete. Nothing is sent for a delete that is cancelled
 * (Undo) or dropped (the widget closing) before its time.
 */
export class DeferredDeletes {
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();

  constructor(private readonly delay: number) {}

  /** Calls `send` for `key` once the delay has passed, unless it is cancelled first. False, and nothing new, when one already waits for `key`. */
  defer(key: string, send: () => void): boolean {
    if (this.timers.has(key)) return false;
    this.timers.set(
      key,
      setTimeout(() => {
        this.timers.delete(key);
        send();
      }, this.delay),
    );
    return true;
  }

  /** Takes back the delete of `key`: true when it was still waiting, and so is never sent. */
  cancel(key: string): boolean {
    const timer = this.timers.get(key);
    if (timer === undefined) return false;
    clearTimeout(timer);
    this.timers.delete(key);
    return true;
  }

  /** A delete of `key` waits for its time. */
  waiting(key: string): boolean {
    return this.timers.has(key);
  }

  /** Forgets every waiting delete without sending any: the widget is closing. */
  dropAll(): void {
    for (const timer of this.timers.values()) clearTimeout(timer);
    this.timers.clear();
  }
}
