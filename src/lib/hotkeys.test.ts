import { describe, expect, it } from "vitest";
import type { HotkeyStatus } from "./backend";
import { HOTKEY_WORDS, hotkeyWarning, keyName, readKeyPress, type KeyPress } from "./hotkeys";

const working = (combination: string): HotkeyStatus => ({ combination, state: "active", problem: null });

describe("what the footer says about the hotkeys", () => {
  it("says nothing while both work or are off", () => {
    expect(hotkeyWarning(working("Ctrl+Alt+T"), working("Ctrl+Alt+W"))).toBeNull();
    expect(hotkeyWarning({ combination: "", state: "off", problem: null }, working("Ctrl+Alt+W"))).toBeNull();
  });

  it("names the hotkey that does not work and what still does", () => {
    const taken: HotkeyStatus = { combination: "Ctrl+Alt+W", state: "taken", problem: "Ctrl+Alt+W is in use by another program, so it does not bring the widget to the front." };
    const warning = hotkeyWarning(working("Ctrl+Alt+T"), taken);
    expect(warning?.label).toBe("Ctrl+Alt+W unavailable");
    expect(warning?.detail).toContain("“Show in front” in the tray menu still brings the widget to the front.");

    const clash: HotkeyStatus = { combination: "Ctrl+Alt+T", state: "invalid", problem: "The peek hotkey “Ctrl+Alt+T” in the settings is the quick add hotkey already, so it does nothing." };
    expect(hotkeyWarning(working("Ctrl+Alt+T"), clash)?.label).toBe("Peek hotkey can't be used");
  });

  it("puts both in one line when neither works", () => {
    const quickAdd: HotkeyStatus = { combination: "Ctrl+Alt+T", state: "taken", problem: "Ctrl+Alt+T is taken." };
    const peek: HotkeyStatus = { combination: "Ctrl+Alt+W", state: "taken", problem: "Ctrl+Alt+W is taken." };
    const warning = hotkeyWarning(quickAdd, peek);
    expect(warning?.label).toBe("Hotkeys unavailable");
    expect(warning?.detail).toContain("Ctrl+Alt+T is taken.");
    expect(warning?.detail).toContain("Ctrl+Alt+W is taken.");
  });

  it("starts the two hotkeys on different combinations", () => {
    expect(HOTKEY_WORDS.quickAdd.default).toBe("Ctrl+Alt+T");
    expect(HOTKEY_WORDS.peek.default).toBe("Ctrl+Alt+W");
  });
});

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
