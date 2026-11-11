// What a key does in the widget's list: the arrow keys move between the
// tasks, Space or Enter completes the one the keyboard is on, the right and
// left arrows open and close its details, and Ctrl+Z brings back what was
// just completed. Pure, so the rules can be tested; Widget.svelte does the rest.

/** The parts of a keyboard event that matter here. */
export interface Press {
  key: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  /** The Windows key. */
  metaKey: boolean;
}

/**
 * Where the key was pressed:
 * - `row`: on a task row itself, which the arrow keys move between;
 * - `control`: on a button in the list, such as a row's tick or its buttons;
 * - `own`: somewhere that has its own use for the keys: a text field, the
 *   editor, the calendar, a menu;
 * - `elsewhere`: on the page with nothing in the list, or on nothing at all.
 */
export type KeyPlace = "row" | "control" | "own" | "elsewhere";

export type ListAction =
  | { kind: "move"; to: "next" | "previous" | "first" | "last" }
  | { kind: "complete" }
  | { kind: "open" }
  | { kind: "close" }
  | { kind: "undo" }
  | { kind: "none" };

const NONE: ListAction = { kind: "none" };

/**
 * What a key does. While the widget is peeking the keys work from anywhere
 * on the page, since it is in front and has just been given the keyboard.
 * Otherwise they work once the keyboard is in the list, because the widget
 * may then be behind other windows, where nothing should happen unseen.
 */
export function listKey(press: Press, place: KeyPlace, peeking: boolean): ListAction {
  if (place === "own") return NONE;
  const reached = place !== "elsewhere" || peeking;
  if (!reached) return NONE;

  const plain = !press.ctrlKey && !press.altKey && !press.metaKey && !press.shiftKey;
  if (press.ctrlKey && !press.altKey && !press.metaKey && !press.shiftKey && press.key.toLowerCase() === "z") {
    return { kind: "undo" };
  }
  if (!plain) return NONE;

  switch (press.key) {
    case "ArrowDown":
      return { kind: "move", to: "next" };
    case "ArrowUp":
      return { kind: "move", to: "previous" };
    case "Home":
      return { kind: "move", to: "first" };
    case "End":
      return { kind: "move", to: "last" };
    // On a button, these keys press the button, as they always do.
    case " ":
    case "Enter":
      return place === "row" ? { kind: "complete" } : NONE;
    case "ArrowRight":
      return place === "row" ? { kind: "open" } : NONE;
    case "ArrowLeft":
      return place === "row" ? { kind: "close" } : NONE;
    default:
      return NONE;
  }
}

/**
 * Which row the keyboard goes to, by position among `count` rows. `current`
 * is the position of the row it is on, or -1 when it is on none, in which
 * case going on starts at the first row and going back at the last.
 */
export function nextRow(current: number, count: number, to: "next" | "previous" | "first" | "last"): number {
  if (count === 0) return -1;
  switch (to) {
    case "first":
      return 0;
    case "last":
      return count - 1;
    case "next":
      return current < 0 ? 0 : Math.min(current + 1, count - 1);
    case "previous":
      return current < 0 ? count - 1 : Math.max(current - 1, 0);
  }
}

/**
 * Where the keyboard goes once the row at `index` is completed and leaves the
 * list, given how deep each row is: 0 for a task in the list, 1 for a subtask
 * shown under an opened task, 2 for one under that, and so on. The rows right
 * after it that are deeper are its own subtasks, which leave with it, so it
 * is the next row past them, or, with none, the row before. -1 for none.
 */
export function afterCompleting(depths: number[], index: number): number {
  if (index < 0 || index >= depths.length) return -1;
  let next = index + 1;
  while (next < depths.length && depths[next] > depths[index]) next++;
  return next < depths.length ? next : index - 1;
}
