import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CalendarEvent } from "./backend";
import { PENDING_PREFIX } from "./pending";
import {
  DeferredDeletes,
  EVENT_DRAG_PREFIX,
  draggedEventKey,
  eventDragId,
  eventDropDay,
  stillHidden,
  visibleEvents,
  withKey,
  withoutKey,
} from "./widget-events";

function event(key: string): CalendarEvent {
  return {
    key,
    provider: "google",
    editable: true,
    calendarId: "cal",
    calendarName: "Personal",
    color: null,
    title: `Event ${key}`,
    start: { date: "2026-11-16", dateTime: null, timeZone: null },
    end: { date: "2026-11-17", dateTime: null, timeZone: null },
    allDay: true,
    location: null,
    description: null,
    recurring: false,
    tentative: false,
    hasLink: true,
  };
}

describe("event drag ids", () => {
  it("goes there and back for any key, the calendar's | included", () => {
    for (const key of ["cal|1", "me@example.com|abc_20261116T090000Z", "|", ""]) {
      expect(draggedEventKey(eventDragId(key))).toBe(key);
    }
  });

  it("is never a task's id", () => {
    for (const id of ["8274561234", "6X7rM2pHc9", "1c2b7d5e-0000-4000-8000-000000000000", "md-00ff00ff00ff00ff", `${PENDING_PREFIX}3`, "MDkwNjQ3NTU2"]) {
      expect(draggedEventKey(id)).toBeNull();
    }
    expect(EVENT_DRAG_PREFIX).not.toBe(PENDING_PREFIX);
  });
});

describe("eventDropDay", () => {
  it("takes a real day and nothing else; No date is no target for an event", () => {
    expect(eventDropDay("2026-11-17")).toBe("2026-11-17");
    expect(eventDropDay("none")).toBeUndefined();
    expect(eventDropDay("2026-02-30")).toBeUndefined();
    expect(eventDropDay("tomorrow")).toBeUndefined();
    expect(eventDropDay(null)).toBeUndefined();
    expect(eventDropDay(undefined)).toBeUndefined();
  });
});

describe("visibleEvents", () => {
  const events = [event("a"), event("b"), event("c")];

  it("leaves out the hidden ones, in order", () => {
    expect(visibleEvents(events, new Set(["b"])).map((each) => each.key)).toEqual(["a", "c"]);
    expect(visibleEvents(events, new Set(["a", "c", "x"])).map((each) => each.key)).toEqual(["b"]);
  });

  it("gives the same list back when nothing is hidden", () => {
    expect(visibleEvents(events, new Set())).toBe(events);
  });
});

describe("stillHidden", () => {
  const events = [event("a"), event("b")];
  const none = () => false;

  it("keeps a key the events still have, and drops one they no longer have", () => {
    expect([...stillHidden(new Set(["a", "gone"]), events, none)]).toEqual(["a"]);
  });

  it("keeps a key whose delete still waits, even when the events no longer have it", () => {
    expect([...stillHidden(new Set(["gone"]), events, (key) => key === "gone")]).toEqual(["gone"]);
    expect([...stillHidden(new Set(["gone"]), [], (key) => key === "gone")]).toEqual(["gone"]);
  });

  it("gives the same set back when nothing changes", () => {
    const hidden = new Set(["a", "b"]);
    expect(stillHidden(hidden, events, none)).toBe(hidden);
    const empty = new Set<string>();
    expect(stillHidden(empty, [], none)).toBe(empty);
  });
});

describe("withKey and withoutKey", () => {
  it("make new sets, and give the same one back when nothing changes", () => {
    const start = new Set(["a"]);
    const added = withKey(start, "b");
    expect([...added]).toEqual(["a", "b"]);
    expect([...start]).toEqual(["a"]);
    expect(withKey(added, "b")).toBe(added);
    const removed = withoutKey(added, "a");
    expect([...removed]).toEqual(["b"]);
    expect([...added]).toEqual(["a", "b"]);
    expect(withoutKey(removed, "a")).toBe(removed);
  });
});

describe("DeferredDeletes", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("sends a delete once its time has passed, and not before", () => {
    const deletes = new DeferredDeletes(5000);
    const send = vi.fn();
    expect(deletes.defer("a", send)).toBe(true);
    expect(deletes.waiting("a")).toBe(true);
    vi.advanceTimersByTime(4999);
    expect(send).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(send).toHaveBeenCalledTimes(1);
    expect(deletes.waiting("a")).toBe(false);
    // It is no longer waiting: there is nothing to take back.
    expect(deletes.cancel("a")).toBe(false);
  });

  it("sends nothing for a delete taken back in time", () => {
    const deletes = new DeferredDeletes(5000);
    const send = vi.fn();
    deletes.defer("a", send);
    vi.advanceTimersByTime(3000);
    expect(deletes.cancel("a")).toBe(true);
    vi.advanceTimersByTime(10_000);
    expect(send).not.toHaveBeenCalled();
    expect(deletes.waiting("a")).toBe(false);
  });

  it("keeps a timer for each event: a later delete neither holds back nor cancels an earlier one", () => {
    const deletes = new DeferredDeletes(5000);
    const first = vi.fn();
    const second = vi.fn();
    deletes.defer("a", first);
    vi.advanceTimersByTime(2000);
    deletes.defer("b", second);
    vi.advanceTimersByTime(3000);
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
    vi.advanceTimersByTime(2000);
    expect(second).toHaveBeenCalledTimes(1);
  });

  it("takes no second delete for an event whose delete waits", () => {
    const deletes = new DeferredDeletes(5000);
    const first = vi.fn();
    const again = vi.fn();
    deletes.defer("a", first);
    vi.advanceTimersByTime(4000);
    expect(deletes.defer("a", again)).toBe(false);
    vi.advanceTimersByTime(1000);
    expect(first).toHaveBeenCalledTimes(1);
    expect(again).not.toHaveBeenCalled();
  });

  it("sends nothing at all once dropped, as when the widget closes", () => {
    const deletes = new DeferredDeletes(5000);
    const send = vi.fn();
    deletes.defer("a", send);
    deletes.defer("b", send);
    deletes.dropAll();
    vi.advanceTimersByTime(60_000);
    expect(send).not.toHaveBeenCalled();
    expect(deletes.waiting("a") || deletes.waiting("b")).toBe(false);
  });
});
