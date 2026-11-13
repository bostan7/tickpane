import { describe, expect, it } from "vitest";
import type { BackupPreview } from "./backend";
import {
  calendarsLine,
  changeLine,
  DIAGNOSTICS_HINT,
  errorText,
  hasAnythingToRestore,
  ignoredLine,
  notionMappingLine,
  originLine,
  previewLines,
  readableDate,
  savedText,
  skinLine,
} from "./backup";

const empty: BackupPreview = {
  file: "Tickpane backup.tickpane-backup.json",
  app: "0.12.0",
  exportedAt: "2026-11-12T09:30:15Z",
  changes: [],
  skins: [],
  notionMapping: "none",
  calendars: 0,
  ignored: [],
  sourceNote: null,
};

describe("diagnostics hint", () => {
  it("says what is held and what is not", () => {
    expect(DIAGNOSTICS_HINT).toBe(
      "A summary for a bug report: versions, the state of the sync and the queue, and recent errors — no tokens, task names or notes.",
    );
  });
});

describe("savedText", () => {
  it("names the file", () => expect(savedText("a.tickpane-backup.json")).toBe("Saved as a.tickpane-backup.json."));
  it("is nothing when cancelled", () => {
    expect(savedText(null)).toBeNull();
    expect(savedText("")).toBeNull();
    expect(savedText(undefined)).toBeNull();
  });
});

describe("errorText", () => {
  it("keeps a message", () => expect(errorText("The file is too big.")).toBe("The file is too big."));
  it("reads an Error", () => expect(errorText(new Error("boom"))).toBe("boom"));
  it("falls back", () => {
    expect(errorText(undefined)).toBe("Something went wrong. Try again.");
    expect(errorText("  ")).toBe("Something went wrong. Try again.");
    expect(errorText({})).toBe("Something went wrong. Try again.");
  });
});

describe("lines", () => {
  it("formats a change", () => expect(changeLine({ setting: "Glass opacity", from: "60", to: "35" })).toBe("Glass opacity: 60 → 35"));

  it("words the Notion mapping", () => {
    expect(notionMappingLine("none")).toBeNull();
    expect(notionMappingLine("same")).toBe("Notion mapping: unchanged");
    expect(notionMappingLine("new")).toBe("Notion mapping: replaced");
    expect(notionMappingLine("invalid")).toBe("Notion mapping: skipped, it could not be read");
  });

  it("words the skins", () => {
    expect(skinLine({ name: "Dusk", file: "dusk.tickpane-skin.json", ok: true, problem: null, replaces: false })).toBe("Dusk: installed");
    expect(skinLine({ name: "Dusk", file: "d", ok: true, problem: null, replaces: true })).toBe("Dusk: replaces the installed one");
    expect(skinLine({ name: "Bad", file: "b", ok: false, problem: "colour is not valid", replaces: false })).toBe("Bad: skipped, colour is not valid");
    expect(skinLine({ name: "Bad", file: "b", ok: false, problem: null, replaces: true })).toBe("Bad: skipped");
  });

  it("counts calendars", () => {
    expect(calendarsLine(0)).toBeNull();
    expect(calendarsLine(1)).toBe("1 calendar chosen for the widget");
    expect(calendarsLine(3)).toBe("3 calendars chosen for the widget");
  });

  it("lists what could not be read", () => {
    expect(ignoredLine([])).toBeNull();
    expect(ignoredLine(["Text size", "Width"])).toBe("Could not be read, kept as they are: Text size, Width");
  });

  it("reads dates", () => {
    expect(readableDate("2026-11-12T09:30:15Z")).toBe("2026-11-12 09:30");
    expect(readableDate("yesterday")).toBe("yesterday");
    expect(readableDate("")).toBe("");
  });

  it("names the origin", () => {
    expect(originLine(empty)).toBe("Tickpane backup.tickpane-backup.json, made by Tickpane 0.12.0 on 2026-11-12 09:30");
    expect(originLine({ file: "x.json", app: "", exportedAt: "" })).toBe("x.json, made by an unknown version");
  });
});

describe("previewLines and hasAnythingToRestore", () => {
  it("an empty preview has nothing", () => {
    expect(previewLines(empty)).toEqual([]);
    expect(hasAnythingToRestore(empty)).toBe(false);
  });

  it("lists changes, skins, mapping and calendars in order", () => {
    const preview: BackupPreview = {
      ...empty,
      changes: [{ setting: "Glass opacity", from: "60", to: "35" }],
      skins: [{ name: "Dusk", file: "d", ok: true, problem: null, replaces: false }],
      notionMapping: "new",
      calendars: 2,
    };
    expect(previewLines(preview)).toEqual([
      "Glass opacity: 60 → 35",
      "Dusk: installed",
      "Notion mapping: replaced",
      "2 calendars chosen for the widget",
    ]);
    expect(hasAnythingToRestore(preview)).toBe(true);
  });

  it("each kind of change counts", () => {
    expect(hasAnythingToRestore({ ...empty, changes: [{ setting: "a", from: "1", to: "2" }] })).toBe(true);
    expect(hasAnythingToRestore({ ...empty, skins: [{ name: "s", file: "f", ok: true, problem: null, replaces: true }] })).toBe(true);
    expect(hasAnythingToRestore({ ...empty, notionMapping: "new" })).toBe(true);
  });

  it("skipped skins, an unchanged or unreadable mapping and calendars alone are nothing to restore", () => {
    expect(hasAnythingToRestore({ ...empty, skins: [{ name: "s", file: "f", ok: false, problem: "bad", replaces: false }] })).toBe(false);
    expect(hasAnythingToRestore({ ...empty, notionMapping: "same" })).toBe(false);
    expect(hasAnythingToRestore({ ...empty, notionMapping: "invalid" })).toBe(false);
    expect(hasAnythingToRestore({ ...empty, calendars: 2, ignored: ["Width"] })).toBe(false);
  });
});
