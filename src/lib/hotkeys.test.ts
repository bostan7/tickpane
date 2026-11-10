import { describe, expect, it } from "vitest";
import { keyName, readKeyPress, type KeyPress } from "./hotkeys";

function press(keyCode: number, held: Partial<Omit<KeyPress, "keyCode">> = {}): KeyPress {
  return { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, keyCode, ...held };
}

const T = 84;

describe("the hotkey field", () => {
  it("reads a pressed combination the way the app writes it", () => {
    expect(readKeyPress(press(T, { ctrlKey: true, altKey: true }))).toEqual({ kind: "combination", text: "Ctrl+Alt+T" });
    expect(readKeyPress(press(89, { ctrlKey: true, shiftKey: true }))).toEqual({ kind: "combination", text: "Ctrl+Shift+Y" });
    expect(readKeyPress(press(32, { altKey: true }))).toEqual({ kind: "combination", text: "Alt+Space" });
    // Every modifier at once, in the order the app writes them.
    const all = { ctrlKey: true, altKey: true, shiftKey: true, metaKey: true };
    expect(readKeyPress(press(123, all))).toEqual({ kind: "combination", text: "Ctrl+Alt+Shift+Win+F12" });
  });

  it("goes by the key, not by the character the keys happen to type", () => {
    // AltGr+E types a euro sign on many keyboards; it is still the E key, and
    // AltGr is Ctrl+Alt to Windows.
    expect(readKeyPress(press(69, { ctrlKey: true, altKey: true }))).toEqual({ kind: "combination", text: "Ctrl+Alt+E" });
    expect(readKeyPress(press(55, { ctrlKey: true, shiftKey: true }))).toEqual({ kind: "combination", text: "Ctrl+Shift+7" });
  });

  it("waits while only modifier keys are down", () => {
    expect(readKeyPress(press(17, { ctrlKey: true }))).toEqual({ kind: "held", text: "Ctrl+" });
    expect(readKeyPress(press(18, { ctrlKey: true, altKey: true }))).toEqual({ kind: "held", text: "Ctrl+Alt+" });
    expect(readKeyPress(press(16, { ctrlKey: true, shiftKey: true }))).toEqual({ kind: "held", text: "Ctrl+Shift+" });
    expect(readKeyPress(press(91, { metaKey: true }))).toEqual({ kind: "held", text: "Win+" });
  });

  it("leaves ordinary typing to the field", () => {
    // Letters, capitals, Enter to apply, Backspace to correct, Tab to move on.
    for (const key of [T, 13, 8, 9, 27, 187]) expect(readKeyPress(press(key)), String(key)).toEqual({ kind: "typing" });
    expect(readKeyPress(press(T, { shiftKey: true }))).toEqual({ kind: "typing" });
    expect(readKeyPress(press(16, { shiftKey: true }))).toEqual({ kind: "typing" });
  });

  it("says so when the key cannot be part of a hotkey", () => {
    // Punctuation, the number pad and Esc have no name a hotkey can use.
    expect(readKeyPress(press(188, { ctrlKey: true }))).toEqual({ kind: "unusable", text: "Ctrl" });
    expect(readKeyPress(press(97, { ctrlKey: true, altKey: true }))).toEqual({ kind: "unusable", text: "Ctrl+Alt" });
    expect(readKeyPress(press(27, { altKey: true }))).toEqual({ kind: "unusable", text: "Alt" });
  });

  it("names the keys as the settings do", () => {
    expect(keyName(65)).toBe("A");
    expect(keyName(90)).toBe("Z");
    expect(keyName(48)).toBe("0");
    expect(keyName(112)).toBe("F1");
    expect(keyName(135)).toBe("F24");
    expect(keyName(136)).toBeNull();
    const named = [9, 13, 32, 33, 34, 35, 36, 37, 38, 39, 40, 45, 46].map(keyName);
    expect(named).toEqual(["Tab", "Enter", "Space", "PageUp", "PageDown", "End", "Home", "Left", "Up", "Right", "Down", "Insert", "Delete"]);
  });
});
