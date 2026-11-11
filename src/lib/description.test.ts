import { describe, expect, it } from "vitest";
import { descriptionParts, descriptionText, type DescriptionPart } from "./description";

const text = (written: string): DescriptionPart => ({ kind: "text", text: written });
const link = (shown: string, url = shown): DescriptionPart => ({ kind: "link", text: shown, url });

describe("descriptionParts", () => {
  it("keeps plain text as it is, line breaks and all", () => {
    expect(descriptionParts("Bring the old passport.\nAnd two photos.")).toEqual([text("Bring the old passport.\nAnd two photos.")]);
    expect(descriptionParts("")).toEqual([]);
    expect(descriptionParts("   \n  ")).toEqual([]);
    // Windows line ends read like any other.
    expect(descriptionParts("one\r\ntwo")).toEqual([text("one\ntwo")]);
  });

  it("makes Markdown links clickable under their own text", () => {
    expect(descriptionParts("See the [contract](https://example.com/c) first.")).toEqual([
      text("See the "),
      link("contract", "https://example.com/c"),
      text(" first."),
    ]);
    // A title after the address, and marks inside the link text.
    expect(descriptionParts('[**Brief**](https://example.com/b "The brief")')).toEqual([link("Brief", "https://example.com/b")]);
  });

  it("makes bare web addresses clickable, without the punctuation after them", () => {
    expect(descriptionParts("Photos: https://example.com/photos/launch_2026 (shared folder).")).toEqual([
      text("Photos: "),
      link("https://example.com/photos/launch_2026"),
      text(" (shared folder)."),
    ]);
    expect(descriptionParts("Read https://example.com/a, then https://example.com/b.")).toEqual([
      text("Read "),
      link("https://example.com/a"),
      text(", then "),
      link("https://example.com/b"),
      text("."),
    ]);
    // A bracket the address opened belongs to it; one that closes the sentence does not.
    expect(descriptionParts("(see https://en.wikipedia.org/wiki/Foo_(bar))")).toEqual([
      text("(see "),
      link("https://en.wikipedia.org/wiki/Foo_(bar)"),
      text(")"),
    ]);
    expect(descriptionParts("<https://example.com/x>")).toEqual([link("https://example.com/x")]);
    expect(descriptionParts("HTTP://Example.com/Path")).toEqual([link("HTTP://Example.com/Path")]);
  });

  it("never makes a link of anything but a web address", () => {
    const parts = descriptionParts("Not links: [run me](javascript:alert(1)), file:///C:/Windows/win.ini, mailto:a@b.c and [app](todoist://today).");
    expect(parts.filter((part) => part.kind === "link")).toEqual([]);
    expect(descriptionText("Not links: [run me](javascript:alert(1)), file:///C:/Windows/win.ini, mailto:a@b.c and [app](todoist://today).")).toBe(
      "Not links: run me, file:///C:/Windows/win.ini, mailto:a@b.c and app.",
    );
  });

  it("shows HTML as the characters it is written with", () => {
    expect(descriptionParts("<b>not bold</b> <img src=x onerror=alert(1)>")).toEqual([text("<b>not bold</b> <img src=x onerror=alert(1)>")]);
  });

  it("takes the common Markdown marks off and leaves names alone", () => {
    expect(descriptionText("Check the **press kit** with _Maria_, ~~not~~ `today`.")).toBe("Check the press kit with Maria, not today.");
    expect(descriptionText("Keep snake_case_names and a_b_c and 2*3*4 as they are.")).toBe("Keep snake_case_names and a_b_c and 2*3*4 as they are.");
    // In an address, underscores are part of it; a mark right after it is not.
    expect(descriptionParts("https://example.com/a_b_c_d")).toEqual([link("https://example.com/a_b_c_d")]);
    expect(descriptionParts("https://example.com/x_*")).toEqual([link("https://example.com/x"), text("_*")]);
  });

  it("reads headings and lists the way they look", () => {
    expect(descriptionText("## Before launch\n- photos\n* press kit\n  + venue\n-not a list")).toBe(
      "Before launch\n• photos\n• press kit\n  • venue\n-not a list",
    );
    // Only at the start of a line: a dash after a link stays a dash.
    expect(descriptionParts("[a](https://example.com) - b")).toEqual([link("a", "https://example.com"), text(" - b")]);
  });

  it("keeps letters outside ASCII in an address for the backend to encode", () => {
    expect(descriptionParts("Unicode: https://ro.wikipedia.org/wiki/Bucureşti")).toEqual([
      text("Unicode: "),
      link("https://ro.wikipedia.org/wiki/Bucureşti"),
    ]);
  });

  it("leaves out the blank lines around the text", () => {
    expect(descriptionParts("\n\nFirst line\n\nSecond\n\n")).toEqual([text("First line\n\nSecond")]);
  });
});
