import { describe, expect, it } from "vitest";
import { pressedRow, type PressNode } from "./drag-press";

/** A stand-in for an element: its tag, its attributes and its children, which get it as their parent. */
class Node implements PressNode {
  parentElement: Node | null = null;
  readonly tagName: string;
  private readonly attributes: Record<string, string>;

  constructor(tag: string, attributes: Record<string, string> = {}, children: Node[] = []) {
    this.tagName = tag.toUpperCase();
    this.attributes = attributes;
    for (const child of children) child.parentElement = this;
  }

  hasAttribute(name: string): boolean {
    return name in this.attributes;
  }

  getAttribute(name: string): string | null {
    return this.attributes[name] ?? null;
  }
}

const el = (tag: string, attributes: Record<string, string> = {}, ...children: Node[]) => new Node(tag, attributes, children);

/** A task row as TaskRow.svelte draws it: the tick, the text that is the handle, the row's buttons. */
function taskRow(attributes: Record<string, string> = {}, handle = true) {
  const title = el("p", { class: "content" });
  const tickPath = el("path");
  const tick = el("button", { class: "tick" }, el("svg", {}, tickPath));
  const text = el("div", handle ? { class: "text", "data-drag-handle": "" } : { class: "text" }, title);
  const actionIcon = el("svg");
  const action = el("button", { class: "action" }, actionIcon);
  const row = el("li", { "data-row": "", "data-depth": "0", "data-task-id": "7", ...attributes }, el("div", { class: "line" }, tick, text, el("div", { class: "actions" }, action)));
  return { row, title, text, tick, tickPath, action, actionIcon };
}

/** An event row as EventRow.svelte draws it: the line, a button that is the handle for an editable event. */
function eventRow(handle = true) {
  const title = el("span", { class: "title" });
  const line = el("button", handle ? { class: "line", "data-drag-handle": "" } : { class: "line" }, el("span", { class: "chip" }), title);
  const edit = el("button", { class: "open" });
  const field = el("input");
  const row = el("li", { class: "event", "data-event-key": "cal|1" }, line, el("div", { class: "details" }, el("form", {}, field), edit));
  return { row, line, title, edit, field };
}

const listOf = (...rows: Node[]) => el("section", { class: "body" }, el("ul", { class: "rows" }, ...rows));

describe("pressedRow", () => {
  it("drags a task from a press on its text, as before", () => {
    const task = taskRow();
    const list = listOf(task.row);
    expect(pressedRow(task.title, list)).toEqual({ kind: "task", row: task.row });
    expect(pressedRow(task.text, list)).toEqual({ kind: "task", row: task.row });
  });

  it("never drags a task from its tick or its buttons", () => {
    const task = taskRow();
    const list = listOf(task.row);
    expect(pressedRow(task.tick, list)).toBeNull();
    expect(pressedRow(task.tickPath, list)).toBeNull();
    expect(pressedRow(task.action, list)).toBeNull();
    expect(pressedRow(task.actionIcon, list)).toBeNull();
  });

  it("drags nothing from a row without a handle (a task waiting to be added)", () => {
    const task = taskRow({}, false);
    expect(pressedRow(task.title, listOf(task.row))).toBeNull();
  });

  it("drags only the list's own rows, not a subtask nor a row sliding out", () => {
    const subtask = taskRow({ "data-depth": "1" });
    expect(pressedRow(subtask.title, listOf(subtask.row))).toBeNull();
    const leaving = taskRow({ "data-leaving": "" });
    expect(pressedRow(leaving.title, listOf(leaving.row))).toBeNull();
    const inLeaving = taskRow();
    const list = listOf(el("li", { "data-row": "", "data-depth": "0", "data-leaving": "" }, el("div", {}, inLeaving.row)));
    expect(pressedRow(inLeaving.title, list)).toBeNull();
  });

  it("drags nothing outside the list, or from a handle without a row", () => {
    const task = taskRow();
    listOf(task.row);
    expect(pressedRow(task.title, el("section"))).toBeNull();
    const loose = el("span");
    const list = listOf(el("div", { "data-drag-handle": "" }, loose));
    expect(pressedRow(loose, list)).toBeNull();
  });

  it("drags nothing from a handle inside a control of its own: a field, the editor, a menu", () => {
    const wrappers: [string, Record<string, string>][] = [
      ["form", {}],
      ["div", { "data-keys": "own" }],
      ["div", { role: "menu" }],
      ["a", {}],
      ["textarea", {}],
    ];
    for (const [tag, attributes] of wrappers) {
      const task = taskRow();
      const list = listOf(el(tag, attributes, task.row));
      expect(pressedRow(task.title, list)).toBeNull();
    }
    // Around the press, inside the handle, as well.
    const field = el("input");
    const list = listOf(el("li", { "data-row": "", "data-depth": "0" }, el("div", { "data-drag-handle": "" }, field)));
    expect(pressedRow(field, list)).toBeNull();
  });

  it("drags an event from a press on its line, the button that is its handle", () => {
    const event = eventRow();
    const list = listOf(event.row);
    expect(pressedRow(event.line, list)).toEqual({ kind: "event", row: event.row });
    expect(pressedRow(event.title, list)).toEqual({ kind: "event", row: event.row });
  });

  it("drags no event that has no handle (one Tickpane may not change)", () => {
    const event = eventRow(false);
    expect(pressedRow(event.title, listOf(event.row))).toBeNull();
  });

  it("never drags an event from its details' buttons or fields", () => {
    const event = eventRow();
    const list = listOf(event.row);
    expect(pressedRow(event.edit, list)).toBeNull();
    expect(pressedRow(event.field, list)).toBeNull();
  });

  it("takes a button as the handle only when no control is around it", () => {
    const inner = el("span");
    const handle = el("button", { "data-drag-handle": "" }, inner);
    const list = listOf(el("li", { "data-event-key": "cal|1" }, el("form", {}, handle)));
    expect(pressedRow(inner, list)).toBeNull();
  });

  it("refuses a button inside a handle that is not itself a button", () => {
    const icon = el("span");
    const button = el("button", {}, icon);
    const list = listOf(el("li", { "data-event-key": "cal|1" }, el("div", { "data-drag-handle": "" }, button)));
    expect(pressedRow(icon, list)).toBeNull();
    expect(pressedRow(button, list)).toBeNull();
  });

  it("reads the tags whatever their case, as SVG gives them", () => {
    const path = new Node("path");
    const svg = new Node("svg", {}, [path]);
    const list = listOf(el("li", { "data-row": "", "data-depth": "0" }, el("div", { "data-drag-handle": "" }, new Node("button", {}, [svg]))));
    expect(pressedRow(path, list)).toBeNull();
  });
});
