// Turning the keys someone presses into the way a hotkey is written
// ("Ctrl+Alt+T"), for the field on the settings screen. Whether a combination
// can be used is decided by `parse` in src-tauri/src/hotkey.rs and by Windows;
// the names here are the ones `parse` reads.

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
