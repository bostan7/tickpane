// Dragging a task or a calendar event to another day, with pointer events
// rather than HTML drag and drop: the widget window keeps Tauri's own
// file-drop handler, which on Windows stops HTML drag and drop inside the web
// view. A press with the left mouse button or a pen on the text of a task row,
// or on the line of an event row that may be changed, becomes a drag once the
// pointer has moved a few pixels; touch keeps scrolling. While it lasts, the
// list has the pointer, scrolls by itself near its edges, and tells the widget
// which drop target (an element with `data-drop-day`) is under the pointer.
// Esc, losing the pointer or the window losing the keyboard cancels it. The
// rules (which press, how far, how fast) are in src/lib/drag-press.ts and
// src/lib/moves.ts.

import { pressedRow } from "../lib/drag-press";
import { autoScrollStep, dragBegins, type DropTarget } from "../lib/moves";

/** On `<html>` while a task or an event is dragged: the cursor, and no hover bars on the rows. */
export const DRAGGING_CLASS = "dragging-task";

export interface DragHandlers {
  /**
   * What a press on this row would drag, as an id the widget makes for it, or
   * null when it may not be dragged. `kind` says whether the row is a task's
   * (`data-row`) or an event's (`data-event-key`).
   */
  pick(row: HTMLElement, kind: "task" | "event"): string | null;
  /** The press has become a drag, at (x, y) in the window. */
  begin(id: string, x: number, y: number): void;
  /** The pointer is at (x, y), over the drop target `target`, or over none. */
  move(x: number, y: number, target: DropTarget | null): void;
  /** What `pick` named was let go over a drop target (its `data-drop-day`). Called before `end`. */
  drop(id: string, target: string): void;
  /** The drag is over, dropped or not. */
  end(): void;
}

interface Press {
  pointerId: number;
  /** What `pick` named. */
  id: string;
  startX: number;
  startY: number;
  x: number;
  y: number;
  /** It has moved far enough to be a drag. */
  dragging: boolean;
  frame: number;
}

/** Follows presses in `list`. Returns what stops it, which also cancels a drag under way. */
export function attachDrag(list: HTMLElement, handlers: DragHandlers): () => void {
  let press: Press | null = null;
  /** Takes away the listener that swallows the click after a drag, while there is one. */
  let swallowing: (() => void) | null = null;
  /** Takes away the wait for the release of a button whose drag was cancelled, while there is one. */
  let waiting: (() => void) | null = null;

  const targetAt = (x: number, y: number): DropTarget | null => {
    const element = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-drop-day]");
    const day = element?.dataset.dropDay;
    return element && day !== undefined ? { day, strip: element.closest("[data-drop-strip]") !== null } : null;
  };

  function onPointerDown(event: PointerEvent) {
    // A press whose release never came (let go outside the window, say) is over.
    if (press?.dragging) cancel();
    else release();
    if (event.button !== 0 || event.pointerType === "touch" || !event.isPrimary) return;
    if (!(event.target instanceof Element)) return;
    // Only on a drag handle, never on the tick, a row's buttons, a field or a menu (src/lib/drag-press.ts).
    const pressed = pressedRow<Element>(event.target, list);
    if (!pressed || !(pressed.row instanceof HTMLElement)) return;
    const id = handlers.pick(pressed.row, pressed.kind);
    if (id === null) return;
    press = { pointerId: event.pointerId, id, startX: event.clientX, startY: event.clientY, x: event.clientX, y: event.clientY, dragging: false, frame: 0 };
    window.addEventListener("pointermove", onPointerMove, true);
    window.addEventListener("pointerup", onPointerUp, true);
    window.addEventListener("pointercancel", onPointerCancel, true);
  }

  function onPointerMove(event: PointerEvent) {
    if (!press || event.pointerId !== press.pointerId) return;
    press.x = event.clientX;
    press.y = event.clientY;
    if (!press.dragging) {
      // The button was let go where its release was not seen: it was only a press.
      if ((event.buttons & 1) === 0) {
        release();
        return;
      }
      if (!dragBegins(press.x - press.startX, press.y - press.startY)) return;
      begin(press);
      return;
    }
    event.preventDefault();
    handlers.move(press.x, press.y, targetAt(press.x, press.y));
  }

  function begin(current: Press) {
    try {
      list.setPointerCapture(current.pointerId);
    } catch {
      // The pointer is gone already: there is nothing to drag.
      release();
      return;
    }
    current.dragging = true;
    list.addEventListener("lostpointercapture", onLostCapture);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("blur", cancel);
    document.documentElement.classList.add(DRAGGING_CLASS);
    handlers.begin(current.id, current.x, current.y);
    handlers.move(current.x, current.y, targetAt(current.x, current.y));
    current.frame = requestAnimationFrame(scroll);
  }

  // Near the top or the bottom of the list, the list scrolls a little every
  // frame, and what is under the pointer is looked at again. Over the strip of
  // targets at the top it stays still, so that a target there can be reached.
  function scroll() {
    if (!press?.dragging) return;
    const box = list.getBoundingClientRect();
    const strip = list.querySelector("[data-drop-strip]")?.getBoundingClientRect();
    const top = strip ? strip.bottom : box.top;
    const overStrip = strip !== undefined && press.y >= box.top && press.y < strip.bottom;
    const step = overStrip ? 0 : autoScrollStep(press.y, top, box.bottom);
    if (step !== 0) {
      const before = list.scrollTop;
      list.scrollTop += step;
      if (list.scrollTop !== before) handlers.move(press.x, press.y, targetAt(press.x, press.y));
    }
    press.frame = requestAnimationFrame(scroll);
  }

  function onPointerUp(event: PointerEvent) {
    if (!press || event.pointerId !== press.pointerId) return;
    const { dragging, id } = press;
    const target = dragging ? targetAt(event.clientX, event.clientY) : null;
    release();
    if (!dragging) return;
    swallowClick();
    // In the strip or in the list, a drop on a day means the same.
    if (target !== null) handlers.drop(id, target.day);
    handlers.end();
  }

  function onPointerCancel(event: PointerEvent) {
    if (press && event.pointerId === press.pointerId) cancel();
  }

  function onLostCapture(event: PointerEvent) {
    if (press && event.pointerId === press.pointerId) cancel();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    // The Esc is the drag's alone: it does not also close the search or end a peek.
    event.preventDefault();
    event.stopPropagation();
    cancel();
  }

  /** Ends a drag without a drop. The button may still be down: its release then clicks nothing. */
  function cancel() {
    if (!press) return;
    const { dragging, pointerId } = press;
    release();
    if (!dragging) return;
    stopWaiting();
    const afterRelease = (event: PointerEvent) => {
      if (event.pointerId !== pointerId) return;
      stopWaiting();
      swallowClick();
    };
    window.addEventListener("pointerup", afterRelease, true);
    // A pointer that was lost has no release to wait for.
    const timer = setTimeout(stopWaiting, 10_000);
    waiting = () => {
      window.removeEventListener("pointerup", afterRelease, true);
      clearTimeout(timer);
    };
    handlers.end();
  }

  function stopWaiting() {
    waiting?.();
    waiting = null;
  }

  /** Forgets the press and undoes everything a drag set up. */
  function release() {
    if (!press) return;
    const { pointerId, frame } = press;
    press = null;
    cancelAnimationFrame(frame);
    window.removeEventListener("pointermove", onPointerMove, true);
    window.removeEventListener("pointerup", onPointerUp, true);
    window.removeEventListener("pointercancel", onPointerCancel, true);
    window.removeEventListener("keydown", onKeyDown, true);
    window.removeEventListener("blur", cancel);
    // Taken off first, so that letting the pointer go here is not taken for losing it.
    list.removeEventListener("lostpointercapture", onLostCapture);
    if (list.hasPointerCapture(pointerId)) list.releasePointerCapture(pointerId);
    document.documentElement.classList.remove(DRAGGING_CLASS);
  }

  // The release that ends a drag is followed by a click, on whatever the
  // press and the release have in common: it must not open, edit or tick
  // anything. A release with no click after it leaves nothing waiting.
  function swallowClick() {
    stopSwallowing();
    const swallow = (event: MouseEvent) => {
      event.preventDefault();
      event.stopPropagation();
      stopSwallowing();
    };
    window.addEventListener("click", swallow, true);
    const timer = setTimeout(stopSwallowing, 100);
    swallowing = () => {
      window.removeEventListener("click", swallow, true);
      clearTimeout(timer);
    };
  }

  function stopSwallowing() {
    swallowing?.();
    swallowing = null;
  }

  list.addEventListener("pointerdown", onPointerDown);
  return () => {
    list.removeEventListener("pointerdown", onPointerDown);
    const dragging = press?.dragging ?? false;
    release();
    stopWaiting();
    stopSwallowing();
    if (dragging) handlers.end();
  };
}
