import { describe, expect, it } from "vitest";
import { shortPlace, showsChooser, testRunNote, THIS_PC_FALLBACK_PLACE, THIS_PC_LIMITS, thisPcNote, thisPcPlace, thisPcSentence } from "./local-start";

const ui = (thisPcFolder: string | null, inbox = "Tickpane.md") => ({ markdown: { thisPcFolder, options: { inbox } } });

describe("THIS_PC_LIMITS", () => {
  it("states the four limits in the contract's words", () => {
    expect(THIS_PC_LIMITS).toEqual([
      "Dates only, no times of day.",
      "Each file is a list. To move a task to another list, move its line in a text editor.",
      "Calendar events still need a Google or Microsoft sign-in.",
      "To see your tasks on your phone, keep the folder in OneDrive or Dropbox.",
    ]);
  });
});

describe("thisPcNote", () => {
  it("joins the folder and the default inbox", () => {
    expect(thisPcNote(ui("C:\\Users\\a\\Documents\\Tickpane"))).toBe("C:\\Users\\a\\Documents\\Tickpane\\Tickpane.md");
  });
  it("turns slashes of a nested inbox into backslashes", () => {
    expect(thisPcNote(ui("C:\\D\\Tickpane", "Inbox/Tasks.md"))).toBe("C:\\D\\Tickpane\\Inbox\\Tasks.md");
  });
  it("does not double a trailing backslash", () => {
    expect(thisPcNote(ui("C:\\D\\Tickpane\\"))).toBe("C:\\D\\Tickpane\\Tickpane.md");
  });
  it("is null without a folder", () => {
    expect(thisPcNote(ui(null))).toBeNull();
  });
});

describe("shortPlace", () => {
  it("keeps the last three parts", () => {
    expect(shortPlace("C:\\Users\\a\\Documents\\Tickpane\\Tickpane.md")).toBe("Documents\\Tickpane\\Tickpane.md");
  });
  it("keeps a short path whole", () => {
    expect(shortPlace("Tickpane\\Tickpane.md")).toBe("Tickpane\\Tickpane.md");
  });
  it("ignores a trailing backslash", () => {
    expect(shortPlace("C:\\Users\\a\\Documents\\Tickpane\\")).toBe("a\\Documents\\Tickpane");
  });
});

describe("thisPcPlace and sentences", () => {
  it("names the short place, or the plain fallback", () => {
    expect(thisPcPlace(ui("C:\\Users\\a\\Documents\\Tickpane"))).toBe("Documents\\Tickpane\\Tickpane.md");
    expect(thisPcPlace(ui(null))).toBe(THIS_PC_FALLBACK_PLACE);
    expect(THIS_PC_FALLBACK_PLACE).toBe("a Tickpane folder in your Documents folder");
  });
  it("writes the sentence of the contract", () => {
    expect(thisPcSentence("X")).toBe("Your tasks are kept in a file on this PC, X, that you can open in any text editor.");
    expect(testRunNote("C:\\r")).toBe("This test run makes the folder inside C:\\r.");
  });
});

describe("showsChooser", () => {
  it("shows only on the connect screen, while nothing was chosen and no account picked", () => {
    expect(showsChooser(true, "connect", false)).toBe(true);
    expect(showsChooser(false, "connect", false)).toBe(false);
    expect(showsChooser(true, "list", false)).toBe(false);
    expect(showsChooser(true, "connect", true)).toBe(false);
  });
});
