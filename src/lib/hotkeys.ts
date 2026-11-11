// Turning the keys someone presses into the way a hotkey is written
// ("Ctrl+Alt+T"), for the fields on the settings screen, and what is said
// about the two hotkeys (quick add, peek). Whether a combination can be used
// is decided by `parse` in src-tauri/src/hotkey.rs and by Windows; the names
// here are the ones `parse` reads.

import type { HotkeyAction, HotkeyStatus } from "./backend";

/** What the settings screen says about each hotkey. */
export interface HotkeyWords {
  /** The combination a new installation starts with. Kept in step with DEFAULT and PEEK_DEFAULT in src-tauri/src/hotkey.rs. */
  default: string;
  /** What it does, to follow its name: "Ctrl+Alt+T opens quick add from anywhere." */
  does: string;
  /** What still works while it does not. */
  without: string;
}

export const HOTKEY_WORDS: Record<HotkeyAction, HotkeyWords> = {
  quickAdd: {
    default: "Ctrl+Alt+T",
    does: "opens quick add from anywhere",
    without: "“Add a task…” in the tray menu still opens quick add.",
  },
  peek: {
    default: "Ctrl+Alt+W",
    does: "brings the widget in front of your windows; Esc, a click elsewhere or the same keys send it back",
    without: "“Show in front” in the tray menu still brings the widget to the front.",
  },
};

/**
 * What the widget's footer says while a hotkey does not work: a few words,
 * and the whole story for the tooltip. Null while both work or are off.
 */
export function hotkeyWarning(quickAdd: HotkeyStatus, peek: HotkeyStatus): { label: string; detail: string } | null {
  const warnings: { label: string; detail: string }[] = [];
  if (quickAdd.problem) {
    const label = quickAdd.state === "invalid" ? "Hotkey not understood" : `${quickAdd.combination} unavailable`;
    warnings.push({ label, detail: `${quickAdd.problem} You can still add a task from the tray menu.` });
  }
  if (peek.problem) {
    const label = peek.state === "invalid" ? "Peek hotkey can't be used" : `${peek.combination} unavailable`;
    warnings.push({ label, detail: `${peek.problem} ${HOTKEY_WORDS.peek.without}` });
  }
  if (warnings.length < 2) return warnings[0] ?? null;
  return { label: "Hotkeys unavailable", detail: warnings.map((each) => each.detail).join(" ") };
}

/** The parts of a keyboard event that say which combination was pressed. */
export interface KeyPress {
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  /** The Windows key. */
  metaKey: boolean;
  /**
   * The Windows virtual-key code. It is what a hotkey is registered with, and
   * unlike the character it does not change with the modifier keys held.
   */
  keyCode: number;
}

export type KeyReading =
  /** Ordinary typing: the field should get the key. */
  | { kind: "typing" }
  /** Only modifier keys so far, such as "Ctrl+Alt+". */
  | { kind: "held"; text: string }
  /** A whole combination, such as "Ctrl+Alt+T". */
  | { kind: "combination"; text: string }
  /** Modifier keys with a key that no hotkey can use; `text` is the modifiers. */
  | { kind: "unusable"; text: string };

// Shift, Ctrl, Alt, both Windows keys, and AltGr where it has a code of its own.
const MODIFIER_KEYS = new Set([16, 17, 18, 91, 92, 225]);

const NAMED_KEYS: Record<number, string> = {
  9: "Tab",
  13: "Enter",
  32: "Space",
  33: "PageUp",
  34: "PageDown",
  35: "End",
  36: "Home",
  37: "Left",
  38: "Up",
  39: "Right",
  40: "Down",
  45: "Insert",
  46: "Delete",
};

/** The name a key goes by in a hotkey, or null for a key that cannot be part of one. */
export function keyName(keyCode: number): string | null {
  // Letters and digits: the key code is the character.
  if ((keyCode >= 65 && keyCode <= 90) || (keyCode >= 48 && keyCode <= 57)) return String.fromCharCode(keyCode);
  // F1 to F24.
  if (keyCode >= 112 && keyCode <= 135) return `F${keyCode - 111}`;
  return NAMED_KEYS[keyCode] ?? null;
}

/**
 * What a key press in the hotkey field means. A key pressed with Ctrl, Alt or
 * the Windows key is a combination being shown to the field; anything else,
 * Shift and a letter included, is typing.
 */
export function readKeyPress(press: KeyPress): KeyReading {
  const leads = press.ctrlKey || press.altKey || press.metaKey;
  if (!leads) return { kind: "typing" };

  // In the order the app writes them.
  const modifiers = [press.ctrlKey && "Ctrl", press.altKey && "Alt", press.shiftKey && "Shift", press.metaKey && "Win"]
    .filter((name) => name !== false)
    .join("+");
  if (MODIFIER_KEYS.has(press.keyCode)) return { kind: "held", text: `${modifiers}+` };
  const key = keyName(press.keyCode);
  return key === null ? { kind: "unusable", text: modifiers } : { kind: "combination", text: `${modifiers}+${key}` };
}
