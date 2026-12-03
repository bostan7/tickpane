import { describe, expect, it } from "vitest";
import { countBytes, needlesFrom, parseArgs, redact, scanBuffer } from "./scan-build.mjs";

// Fake environments and buffers only.
const env = { USERPROFILE: "C:\\Users\\Jane Q", USERNAME: "Jane Q" };

function total(counts) {
  return counts.reduce((sum, c) => sum + c.utf8 + c.utf16le, 0);
}

describe("needlesFrom", () => {
  it("takes the user folder and user name from the environment", () => {
    const needles = needlesFrom(env);
    expect(needles.map((n) => n.kind)).toEqual(["user folder", "user name"]);
    expect(needles[0].variants).toContain("C:\\Users\\Jane Q");
    expect(needles[0].variants).toContain("C:/Users/Jane Q");
    expect(needles[0].variants).toContain("C:\\\\Users\\\\Jane Q");
  });
  it("adds extra needles and skips missing variables", () => {
    expect(needlesFrom({}, ["runneradmin"]).map((n) => n.kind)).toEqual(["extra needle 1"]);
    expect(needlesFrom({})).toEqual([]);
  });
});

describe("scanBuffer", () => {
  const needles = needlesFrom(env);

  it("counts nothing in a clean buffer", () => {
    const buf = Buffer.from("/cargo/registry/src/index.crates.io-0000/serde-1.0.0/src/de.rs\0/home/x\0");
    expect(total(scanBuffer(buf, needles))).toBe(0);
  });
  it("finds UTF-8 paths in any case and with either slash", () => {
    const buf = Buffer.concat([
      Buffer.from("\0\0C:\\Users\\Jane Q\\.cargo\\registry\\src\\a.rs\0"),
      Buffer.from("c:/users/jane q/AppData/Local/Temp/x\0"),
      Buffer.from("C:\\\\Users\\\\JANE Q\\\\x\0"),
    ]);
    const [folder, name] = scanBuffer(buf, needles);
    expect(folder.utf8).toBe(3);
    expect(folder.utf16le).toBe(0);
    expect(name.utf8).toBe(3);
  });
  it("finds UTF-16LE strings", () => {
    const buf = Buffer.concat([Buffer.alloc(7), Buffer.from("C:\\USERS\\jane q\\Desktop", "utf16le"), Buffer.alloc(3)]);
    const [folder, name] = scanBuffer(buf, needles);
    expect(folder.utf16le).toBe(1);
    expect(name.utf16le).toBe(1);
    expect(folder.utf8).toBe(0);
  });
  it("finds the user name alone", () => {
    const [folder, name] = scanBuffer(Buffer.from("built by jane q on a PC"), needles);
    expect(folder.utf8 + folder.utf16le).toBe(0);
    expect(name.utf8).toBe(1);
  });
  it("matches letters outside ASCII in either case", () => {
    const n = needlesFrom({ USERNAME: "Zoë" });
    expect(total(scanBuffer(Buffer.from("x ZOË y"), n))).toBe(1);
    expect(total(scanBuffer(Buffer.from("x zoë y", "utf16le"), n))).toBe(1);
  });
  it("does not scan needles too short to mean anything", () => {
    const [c] = scanBuffer(Buffer.from("a a a"), needlesFrom({ USERNAME: "a" }));
    expect(c.skipped).toBe(true);
  });
});

describe("countBytes", () => {
  it("counts non-overlapping hits", () => {
    expect(countBytes(Buffer.from("aaaa"), Buffer.from("aa"))).toBe(2);
    expect(countBytes(Buffer.from("abc"), Buffer.from(""))).toBe(0);
  });
});

describe("redact", () => {
  it("hides the needles in printed paths", () => {
    const out = redact("C:\\Users\\Jane Q\\AppData\\Local\\Temp\\t\\release\\tickpane.exe", needlesFrom(env));
    expect(out).toBe("<user folder>\\AppData\\Local\\Temp\\t\\release\\tickpane.exe");
    expect(out.toLowerCase()).not.toContain("jane");
  });
});

describe("parseArgs", () => {
  it("reads files, --needle and --needle-env", () => {
    expect(parseArgs(["a.exe", "--needle", "x1x", "--needle-env", "EXTRA", "b.exe"], { EXTRA: "y2y" })).toEqual({
      files: ["a.exe", "b.exe"],
      extra: ["x1x", "y2y"],
    });
  });
  it("refuses an empty --needle-env, unknown options and no files", () => {
    expect(parseArgs(["a.exe", "--needle-env", "NOPE"], {}).error).toMatch(/NOPE/);
    expect(parseArgs(["--bogus", "a.exe"], {}).error).toMatch(/unknown/);
    expect(parseArgs([], {}).error).toMatch(/no files/);
  });
});
