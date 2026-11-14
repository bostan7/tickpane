import { describe, expect, it } from "vitest";
import { afterCompleting, listKey, nextRow, type KeyPlace, type Press } from "./keys";

const press = (key: string, held: Partial<Press> = {}): Press => ({
  key,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...held,
});

describe("listKey", () => {
  it("moves between tasks with the arrow keys, Home and End", () => {
    expect(listKey(press("ArrowDown"), "row", true)).toEqual({ kind: "move", to: "next" });
    expect(listKey(press("ArrowUp"), "row", false)).toEqual({ kind: "move", to: "previous" });
    expect(listKey(press("Home"), "control", false)).toEqual({ kind: "move", to: "first" });
    expect(listKey(press("End"), "control", true)).toEqual({ kind: "move", to: "last" });
  });

  it("completes the task the keyboard is on with Space or Enter", () => {
    expect(listKey(press(" "), "row", true)).toEqual({ kind: "complete" });
    expect(listKey(press("Enter"), "row", false)).toEqual({ kind: "complete" });
    // On a button, Space and Enter press the button instead, as they always have.
    expect(listKey(press(" "), "control", true)).toEqual({ kind: "none" });
    expect(listKey(press("Enter"), "control", true)).toEqual({ kind: "none" });
  });

  it("opens and closes the details of the task the keyboard is on", () => {
    expect(listKey(press("ArrowRight"), "row", true)).toEqual({ kind: "open" });
    expect(listKey(press("ArrowLeft"), "row", true)).toEqual({ kind: "close" });
    expect(listKey(press("ArrowRight"), "control", true)).toEqual({ kind: "none" });
  });

  it("brings back what was completed with Ctrl+Z", () => {
    expect(listKey(press("z", { ctrlKey: true }), "row", false)).toEqual({ kind: "undo" });
    expect(listKey(press("Z", { ctrlKey: true }), "elsewhere", true)).toEqual({ kind: "undo" });
    expect(listKey(press("z", { ctrlKey: true, shiftKey: true }), "row", true)).toEqual({ kind: "none" });
  });

  it("leaves the keys alone where they type or do something of their own", () => {
    for (const key of ["ArrowDown", " ", "Enter", "Home", "ArrowRight"]) {
      expect(listKey(press(key), "own", true)).toEqual({ kind: "none" });
    }
    expect(listKey(press("z", { ctrlKey: true }), "own", true)).toEqual({ kind: "none" });
  });

  it("works from anywhere on the page only while the widget is peeking", () => {
    const anywhere: KeyPlace = "elsewhere";
    expect(listKey(press("ArrowDown"), anywhere, true)).toEqual({ kind: "move", to: "next" });
    // Not peeking, the widget may be behind other windows: nothing happens unseen.
    expect(listKey(press("ArrowDown"), anywhere, false)).toEqual({ kind: "none" });
    // Ctrl+Z only takes back what the Undo bar offers, which was done in the widget moments ago:
    // after a drag or a click on the focus card the keyboard is on no row.
    expect(listKey(press("z", { ctrlKey: true }), anywhere, false)).toEqual({ kind: "undo" });
    // Space with nothing chosen completes nothing, peeking or not.
    expect(listKey(press(" "), anywhere, true)).toEqual({ kind: "none" });
  });

  it("does nothing with modifier keys held, or with other keys", () => {
    expect(listKey(press("ArrowDown", { shiftKey: true }), "row", true)).toEqual({ kind: "none" });
    // Alt+Down is the nudge now (below); Alt with anything else held, or on another key, does nothing.
    expect(listKey(press("ArrowDown", { altKey: true, shiftKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("Home", { altKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press(" ", { ctrlKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("a"), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("Escape"), "row", true)).toEqual({ kind: "none" });
  });
});

describe("nextRow", () => {
  it("steps through the rows and stops at either end", () => {
    expect(nextRow(0, 3, "next")).toBe(1);
    expect(nextRow(2, 3, "next")).toBe(2);
    expect(nextRow(1, 3, "previous")).toBe(0);
    expect(nextRow(0, 3, "previous")).toBe(0);
    expect(nextRow(1, 3, "first")).toBe(0);
    expect(nextRow(0, 3, "last")).toBe(2);
  });

  it("starts at the first row going on and at the last going back", () => {
    expect(nextRow(-1, 3, "next")).toBe(0);
    expect(nextRow(-1, 3, "previous")).toBe(2);
    expect(nextRow(-1, 0, "next")).toBe(-1);
  });
});

describe("afterCompleting", () => {
  it("goes to the row after, or before the last one", () => {
    expect(afterCompleting([0, 0, 0], 0)).toBe(1);
    expect(afterCompleting([0, 0, 0], 2)).toBe(1);
    expect(afterCompleting([0], 0)).toBe(-1);
    expect(afterCompleting([0, 0, 0], -1)).toBe(-1);
  });

  it("skips the subtasks that leave with the completed task", () => {
    // An opened task with two subtasks, one with a subtask of its own, then another task.
    const rows = [0, 1, 2, 1, 0];
    expect(afterCompleting(rows, 0)).toBe(4);
    expect(afterCompleting(rows, 1)).toBe(3);
    expect(afterCompleting(rows, 2)).toBe(3);
    expect(afterCompleting(rows, 3)).toBe(4);
    // The last task, opened: the one before it is all that is left.
    expect(afterCompleting([0, 0, 1, 1], 1)).toBe(0);
  });
});

describe("listKey: search, move and focus keys", () => {
  const places: KeyPlace[] = ["row", "control", "own", "elsewhere"];
  const modes = ["list", "search"] as const;

  it("opens the search with Ctrl+F from every place, peeking or not", () => {
    for (const place of places) {
      for (const peeking of [true, false]) {
        for (const mode of modes) {
          expect(listKey(press("f", { ctrlKey: true }), place, peeking, mode)).toEqual({ kind: "search" });
          expect(listKey(press("F", { ctrlKey: true }), place, peeking, mode)).toEqual({ kind: "search" });
        }
      }
    }
    expect(listKey(press("f", { ctrlKey: true, shiftKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("f", { ctrlKey: true, altKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("f", { metaKey: true }), "row", true)).toEqual({ kind: "none" });
  });

  it("opens a search result in the views with Enter, while Space still completes", () => {
    expect(listKey(press("Enter"), "row", true, "search")).toEqual({ kind: "openInView" });
    expect(listKey(press("Enter"), "row", false, "search")).toEqual({ kind: "openInView" });
    expect(listKey(press(" "), "row", true, "search")).toEqual({ kind: "complete" });
    expect(listKey(press("Enter"), "control", true, "search")).toEqual({ kind: "none" });
    expect(listKey(press("Enter"), "own", true, "search")).toEqual({ kind: "none" });
    expect(listKey(press("Enter"), "elsewhere", true, "search")).toEqual({ kind: "none" });
  });

  it("completes with Enter in the list mode, which is the default", () => {
    expect(listKey(press("Enter"), "row", true)).toEqual({ kind: "complete" });
    expect(listKey(press("Enter"), "row", true, "list")).toEqual({ kind: "complete" });
  });

  it("picks a day with D and focuses with F, on a row only", () => {
    for (const mode of modes) {
      expect(listKey(press("d"), "row", true, mode)).toEqual({ kind: "pickDay" });
      expect(listKey(press("D"), "row", false, mode)).toEqual({ kind: "pickDay" });
      expect(listKey(press("f"), "row", true, mode)).toEqual({ kind: "focus" });
      expect(listKey(press("F"), "row", false, mode)).toEqual({ kind: "focus" });
    }
    for (const place of ["control", "own", "elsewhere"] as const) {
      for (const key of ["d", "D", "f", "F"]) expect(listKey(press(key), place, true)).toEqual({ kind: "none" });
    }
  });

  it("leaves D and F with a modifier alone", () => {
    for (const held of [{ altKey: true }, { shiftKey: true }, { metaKey: true }]) {
      expect(listKey(press("d", held), "row", true)).toEqual({ kind: "none" });
      expect(listKey(press("f", held), "row", true)).toEqual({ kind: "none" });
    }
    expect(listKey(press("d", { ctrlKey: true }), "row", true)).toEqual({ kind: "none" });
  });

  it("nudges a task a day with Alt+Down and Alt+Up, on a row only", () => {
    for (const mode of modes) {
      expect(listKey(press("ArrowDown", { altKey: true }), "row", true, mode)).toEqual({ kind: "nudge", by: 1 });
      expect(listKey(press("ArrowUp", { altKey: true }), "row", false, mode)).toEqual({ kind: "nudge", by: -1 });
    }
    for (const place of ["control", "own", "elsewhere"] as const) {
      expect(listKey(press("ArrowDown", { altKey: true }), place, true)).toEqual({ kind: "none" });
      expect(listKey(press("ArrowUp", { altKey: true }), place, true)).toEqual({ kind: "none" });
    }
    expect(listKey(press("ArrowDown", { altKey: true, ctrlKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("ArrowDown", { altKey: true, metaKey: true }), "row", true)).toEqual({ kind: "none" });
  });

  it("keeps every old key as it was in both modes", () => {
    for (const mode of modes) {
      expect(listKey(press("ArrowDown"), "row", true, mode)).toEqual({ kind: "move", to: "next" });
      expect(listKey(press("ArrowUp"), "control", false, mode)).toEqual({ kind: "move", to: "previous" });
      expect(listKey(press("Home"), "row", false, mode)).toEqual({ kind: "move", to: "first" });
      expect(listKey(press("End"), "row", false, mode)).toEqual({ kind: "move", to: "last" });
      expect(listKey(press(" "), "row", true, mode)).toEqual({ kind: "complete" });
      expect(listKey(press("ArrowRight"), "row", true, mode)).toEqual({ kind: "open" });
      expect(listKey(press("ArrowLeft"), "row", true, mode)).toEqual({ kind: "close" });
      expect(listKey(press("z", { ctrlKey: true }), "row", false, mode)).toEqual({ kind: "undo" });
      expect(listKey(press("ArrowDown"), "own", true, mode)).toEqual({ kind: "none" });
      expect(listKey(press("ArrowDown"), "elsewhere", false, mode)).toEqual({ kind: "none" });
    }
  });
});
