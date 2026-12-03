import { afterAll, describe, expect, it } from "vitest";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { configText, isReleaseBuild, REMAP_FILE, remapPairs, tomlString, writeAtomic } from "./remap-config.mjs";

// Fake environments only: no real folder or user name appears here.
const W = path.win32;

/** Reads back the strings of a rustflags array the way a TOML parser would. */
function rustflagsOf(text) {
  const m = text.match(/^rustflags = \[\n([\s\S]*?)\n\]$/m);
  if (!m) return null;
  return m[1].split("\n").map((line) => {
    const s = line.trim().replace(/,$/, "");
    expect(s.startsWith('"') && s.endsWith('"')).toBe(true);
    return JSON.parse(s); // a TOML basic string with these escapes is also valid JSON
  });
}

describe("isReleaseBuild", () => {
  it("follows TAURI_ENV_DEBUG as the Tauri CLI sets it for beforeBuildCommand", () => {
    expect(isReleaseBuild("build", {})).toBe(true); // tauri build: the variable is not set
    expect(isReleaseBuild("build", { TAURI_ENV_DEBUG: "true" })).toBe(false); // tauri build --debug
    expect(isReleaseBuild("build", { TAURI_ENV_DEBUG: "false" })).toBe(true);
  });
  it("never remaps a dev run", () => {
    expect(isReleaseBuild("dev", {})).toBe(false);
    expect(isReleaseBuild("dev", { TAURI_ENV_DEBUG: "true" })).toBe(false);
  });
});

describe("remapPairs", () => {
  it("derives CARGO_HOME and RUSTUP_HOME from a user folder with a space", () => {
    expect(remapPairs({ USERPROFILE: "C:\\Users\\Jane Q" }, W)).toEqual([
      ["C:\\Users\\Jane Q", "/home"],
      ["C:\\Users\\Jane Q\\.cargo", "/cargo"],
      ["C:\\Users\\Jane Q\\.rustup", "/rustup"],
    ]);
  });
  it("puts the longest prefix last, because rustc applies the last match", () => {
    const pairs = remapPairs({ USERPROFILE: "C:\\Users\\dev", CARGO_HOME: "C:\\Users\\dev\\tools\\cargo-home" }, W);
    const lengths = pairs.map(([from]) => from.length);
    expect([...lengths].sort((a, b) => a - b)).toEqual(lengths);
    expect(pairs.at(-1)).toEqual(["C:\\Users\\dev\\tools\\cargo-home", "/cargo"]);
  });
  it("keeps a CARGO_HOME outside the user folder", () => {
    const pairs = remapPairs({ USERPROFILE: "C:\\Users\\dev", CARGO_HOME: "E:\\cargo", RUSTUP_HOME: "E:\\rust\\rustup\\" }, W);
    expect(pairs).toContainEqual(["E:\\cargo", "/cargo"]);
    expect(pairs).toContainEqual(["E:\\rust\\rustup", "/rustup"]);
    expect(pairs).toContainEqual(["C:\\Users\\dev", "/home"]);
    expect(pairs).toHaveLength(3);
  });
  it("skips empty values and bare drive roots", () => {
    expect(remapPairs({}, W)).toEqual([]);
    expect(remapPairs({ USERPROFILE: "", CARGO_HOME: "  " }, W)).toEqual([]);
    expect(remapPairs({ CARGO_HOME: "D:\\", RUSTUP_HOME: "D:\\rustup" }, W)).toEqual([["D:\\rustup", "/rustup"]]);
  });
  it("does not list the same folder twice", () => {
    const pairs = remapPairs({ USERPROFILE: "C:\\Users\\dev", CARGO_HOME: "c:\\users\\DEV" }, W);
    expect(pairs.map(([, to]) => to)).toEqual(["/cargo", "/rustup"]);
  });
});

describe("tomlString", () => {
  it("escapes backslashes, quotes and control characters", () => {
    expect(tomlString("C:\\Users\\Jane Q")).toBe('"C:\\\\Users\\\\Jane Q"');
    expect(tomlString('a"b')).toBe('"a\\"b"');
    expect(tomlString("tab\there\u007f")).toBe('"tab\\u0009here\\u007F"');
    expect(tomlString("Ștefan Zoë")).toBe('"Ștefan Zoë"');
  });
});

describe("configText", () => {
  const pairs = remapPairs({ USERPROFILE: "C:\\Users\\O'Neil Ștefan", CARGO_HOME: "E:\\a=b\\cargo" }, W);

  it("holds one rustflags item per prefix for a release build, spaces kept whole", () => {
    const text = configText(pairs, true);
    expect(text).toContain("[build]\nrustflags = [\n");
    expect(rustflagsOf(text)).toEqual([
      "--remap-path-prefix=E:\\a=b\\cargo=/cargo",
      "--remap-path-prefix=C:\\Users\\O'Neil Ștefan=/home",
      "--remap-path-prefix=C:\\Users\\O'Neil Ștefan\\.rustup=/rustup",
    ]);
  });
  it("holds no rustflags otherwise, only comments", () => {
    for (const text of [configText(pairs, false), configText([], true)]) {
      expect(text).not.toMatch(/^\s*(\[build\]|rustflags\s*=)/m);
      expect(text.split("\n").filter((l) => l.trim() !== "").every((l) => l.startsWith("#"))).toBe(true);
    }
  });
});

describe("writeAtomic", () => {
  const dir = mkdtempSync(path.join(os.tmpdir(), "remap-config-"));
  afterAll(() => rmSync(dir, { recursive: true, force: true }));

  it("makes the folder, writes the file and leaves no temporary file", () => {
    const file = path.join(dir, "target", "tickpane-remap.toml");
    expect(writeAtomic(file, "# one\n")).toBe(true);
    expect(readFileSync(file, "utf8")).toBe("# one\n");
    expect(writeAtomic(file, "# one\n")).toBe(false); // unchanged: not rewritten
    expect(writeAtomic(file, "# two\n")).toBe(true);
    expect(readFileSync(file, "utf8")).toBe("# two\n");
    expect(readdirSync(path.dirname(file))).toEqual(["tickpane-remap.toml"]);
  });
});

describe("REMAP_FILE", () => {
  it("is src-tauri/target/tickpane-remap.toml beside this script's folder", () => {
    const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
    expect(path.relative(checkout, REMAP_FILE).split(path.sep)).toEqual(["src-tauri", "target", "tickpane-remap.toml"]);
  });
});
