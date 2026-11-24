import { describe, expect, it } from "vitest";
import type { SourceInfo, SourceKind, SyncStatus } from "./backend";
import { cardOf, choosesDefault, isRejected, LAST_SHOWN_TEXT, offersSingleChoice, shownAfterDefault, shownAfterSwitch, showSwitch } from "./settings-sources";

const ALL: SourceKind[] = ["todoist", "notion", "googletasks", "markdown", "microsofttodo"];
const sources = ALL.map((kind) => ({ kind }));

const status = (over: Partial<SyncStatus>): SyncStatus =>
  ({ auth: "ok", phase: "idle", error: null, syncedAt: null, hasSnapshot: true, setup: null, ...over }) as SyncStatus;

const info = (over: Partial<SourceInfo>): SourceInfo =>
  ({ kind: "notion", name: "Notion", connected: true, active: true, setup: null, tokenEntry: "x", ...over }) as SourceInfo;

describe("showSwitch", () => {
  it("has none for a source that is not connected", () => {
    expect(showSwitch({ kind: "notion", connected: false }, ["todoist"]).visible).toBe(false);
  });
  it("is on for a shown source and off for another connected one", () => {
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist", "notion"]).on).toBe(true);
    expect(showSwitch({ kind: "notion", connected: true }, ["todoist"])).toMatchObject({ visible: true, on: false, disabled: false, why: null });
  });
  it("has none while only one source is connected, so that the section reads as with one source", () => {
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist"], 1).visible).toBe(false);
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist"], 2).visible).toBe(true);
  });
  it("gives a shown source that is not connected a switch while others are shown, so that it can be turned off", () => {
    // Its secret could not be read at start: it is still one of the shown ones.
    expect(showSwitch({ kind: "notion", connected: false }, ["todoist", "notion"], 1)).toMatchObject({ visible: true, on: true, disabled: false, offersDefault: false });
    // The connected one keeps its switch beside it, though it is the only connected source.
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist", "notion"], 1)).toMatchObject({ visible: true, on: true, offersDefault: true });
    // Alone, or not shown, it has its connect form and no switch, as before.
    expect(showSwitch({ kind: "notion", connected: false }, ["notion"], 0).visible).toBe(false);
    expect(showSwitch({ kind: "notion", connected: false }, ["todoist", "googletasks"], 2).visible).toBe(false);
    // Turning it off asks for the others alone.
    expect(shownAfterSwitch(sources, ["todoist", "notion"], "todoist", "notion", false)).toEqual({ kinds: ["todoist"], defaultSource: "todoist" });
  });
  it("offers \"New tasks go here\" only on a connected source that is one of several shown", () => {
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist"], 2).offersDefault).toBe(false);
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist", "notion"]).offersDefault).toBe(true);
    expect(showSwitch({ kind: "googletasks", connected: true }, ["todoist", "notion"]).offersDefault).toBe(false);
  });
  it("cannot switch off the last shown source, and says why", () => {
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist"])).toMatchObject({ disabled: true, why: LAST_SHOWN_TEXT });
    expect(showSwitch({ kind: "todoist", connected: true }, ["todoist", "notion"]).disabled).toBe(false);
  });
});

describe("shownAfterSwitch", () => {
  it("adds a source in the order of the sources and keeps the default", () => {
    expect(shownAfterSwitch(sources, ["notion"], "notion", "todoist", true)).toEqual({ kinds: ["todoist", "notion"], defaultSource: "notion" });
  });
  it("moves the default to the first one left when the default is switched off", () => {
    expect(shownAfterSwitch(sources, ["todoist", "notion", "markdown"], "todoist", "todoist", false)).toEqual({ kinds: ["notion", "markdown"], defaultSource: "notion" });
  });
  it("keeps the default when another source is switched off", () => {
    expect(shownAfterSwitch(sources, ["todoist", "notion"], "todoist", "notion", false)).toEqual({ kinds: ["todoist"], defaultSource: "todoist" });
  });
  it("asks for nothing when nothing changes or nothing would be left", () => {
    expect(shownAfterSwitch(sources, ["todoist"], "todoist", "todoist", true)).toBeNull();
    expect(shownAfterSwitch(sources, ["todoist"], "todoist", "notion", false)).toBeNull();
    expect(shownAfterSwitch(sources, ["todoist"], "todoist", "todoist", false)).toBeNull();
  });
});

describe("shownAfterDefault", () => {
  it("keeps the shown sources and changes the default", () => {
    expect(shownAfterDefault(["todoist", "notion"], "todoist", "notion")).toEqual({ kinds: ["todoist", "notion"], defaultSource: "notion" });
  });
  it("asks for nothing for the default itself or a source not shown", () => {
    expect(shownAfterDefault(["todoist", "notion"], "todoist", "todoist")).toBeNull();
    expect(shownAfterDefault(["todoist", "notion"], "todoist", "markdown")).toBeNull();
  });
});

describe("what is offered", () => {
  it("offers the default choice only with several sources shown, and the old choice only with one", () => {
    expect(choosesDefault(["todoist"])).toBe(false);
    expect(choosesDefault(["todoist", "notion"])).toBe(true);
    expect(offersSingleChoice([])).toBe(true);
    expect(offersSingleChoice(["todoist"])).toBe(true);
    expect(offersSingleChoice(["todoist", "notion"])).toBe(false);
  });
});

describe("the card of one source", () => {
  it("takes the setup sentence from the source's own status while shown", () => {
    expect(cardOf(info({ setup: "old" }), status({ setup: "Share the database." })).setup).toBe("Share the database.");
    expect(cardOf(info({ setup: "old" }), status({ setup: null })).setup).toBeNull();
  });
  it("is the source itself when it is not shown or has no status yet", () => {
    const hidden = info({ active: false, setup: "kept" });
    expect(cardOf(hidden, status({ setup: null }))).toBe(hidden);
    const shown = info({});
    expect(cardOf(shown, null)).toBe(shown);
  });
  it("is rejected only when shown, connected and its own status says so", () => {
    expect(isRejected(info({}), status({ auth: "invalid" }))).toBe(true);
    expect(isRejected(info({ active: false }), status({ auth: "invalid" }))).toBe(false);
    expect(isRejected(info({ connected: false }), status({ auth: "invalid" }))).toBe(false);
    expect(isRejected(info({}), status({ auth: "ok" }))).toBe(false);
    expect(isRejected(info({}), null)).toBe(false);
  });
});
