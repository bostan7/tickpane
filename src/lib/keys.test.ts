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
    expect(listKey(press("z", { ctrlKey: true }), anywhere, false)).toEqual({ kind: "none" });
    // Space with nothing chosen completes nothing, peeking or not.
    expect(listKey(press(" "), anywhere, true)).toEqual({ kind: "none" });
  });

  it("does nothing with modifier keys held, or with other keys", () => {
    expect(listKey(press("ArrowDown", { shiftKey: true }), "row", true)).toEqual({ kind: "none" });
    expect(listKey(press("ArrowDown", { altKey: true }), "row", true)).toEqual({ kind: "none" });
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
