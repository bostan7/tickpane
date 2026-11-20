// Which press in the widget's list may become a drag to another day (see
// src/widget/drag.ts): one on the handle of a task row of the list (its text,
// never a subtask shown under an opened task) or of an event row (the event's
// line, which is a button and carries the handle only for an event Tickpane
// may change). A press on any other control, such as the tick, a row's
// buttons, a field, a menu, the editor or the calendar, never does. Kept apart
// from the page's own elements, so that the rule can be tested.

/** The little of an element the rule looks at; every DOM element has it. */
export interface PressNode {
  readonly tagName: string;
  readonly parentElement: PressNode | null;
  hasAttribute(name: string): boolean;
  getAttribute(name: string): string | null;
}

/** What a press drags: a task's row (`data-row`) or an event's (`data-event-key`). */
export interface PressedRow<T extends PressNode> {
  kind: "task" | "event";
  row: T;
}

/** The elements a press must not start on, by their tag. */
const CONTROL_TAGS = new Set(["BUTTON", "INPUT", "TEXTAREA", "SELECT", "A", "FORM"]);

/** A control of its own: a button, a link, a field, a form, a menu, or a part that has its own keys (the editor, the calendar). */
function isControl(node: PressNode): boolean {
  return CONTROL_TAGS.has(node.tagName.toUpperCase()) || node.getAttribute("role") === "menu" || node.getAttribute("data-keys") === "own";
}

/** The nearest of `from` and the elements around it that passes `test`, as `Element.closest` finds it. */
function closest<T extends PressNode>(from: T | null, test: (node: T) => boolean): T | null {
  for (let node = from; node !== null; node = node.parentElement as T | null) {
    if (test(node)) return node;
  }
  return null;
}

/**
 * The row a press on `target` would drag, or null when the press is not on a
 * drag handle in `list`. Inside a handle, any control the press is on stops
 * it, except the handle itself when it is a button with no control around it
 * (an event's line). A task's row must be one of the list's own (depth 0); a
 * row sliding out of the list (`data-leaving`) drags nothing.
 */
export function pressedRow<T extends PressNode>(target: T, list: T): PressedRow<T> | null {
  const handle = closest(target, (node) => node.hasAttribute("data-drag-handle"));
  if (handle === null || closest(handle, (node) => node === list) === null) return null;
  const control = closest(target, isControl);
  if (control !== null) {
    const handleIsButton = control === handle && handle.tagName.toUpperCase() === "BUTTON";
    if (!handleIsButton || closest(handle.parentElement as T | null, isControl) !== null) return null;
  }
  const row = closest(handle, (node) => node.hasAttribute("data-row") || node.hasAttribute("data-event-key"));
  if (row === null || closest(row, (node) => node.hasAttribute("data-leaving")) !== null) return null;
  if (row.hasAttribute("data-row")) return row.getAttribute("data-depth") === "0" ? { kind: "task", row } : null;
  return { kind: "event", row };
}
