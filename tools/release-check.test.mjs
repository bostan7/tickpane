import { afterAll, describe, expect, it } from "vitest";
import { generateKeyPairSync } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  cargoLockVersion,
  cargoTomlVersion,
  changelogSection,
  checkPubkey,
  checkRelease,
  readFiles,
} from "./release-check.mjs";

function pubkeyFor(keyId = Buffer.from("0102030405060708", "hex")) {
  const raw = generateKeyPairSync("ed25519").publicKey.export({ format: "der", type: "spki" }).subarray(12);
  const line = Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64");
  return Buffer.from(`untrusted comment: minisign public key: 0807060504030201\n${line}\n`).toString("base64");
}

const CHANGELOG = `# Changelog

All notable changes are listed here.

## [Unreleased]

## [1.0.0] - 2026-11-25

### Added
- Updates from GitHub releases.

## [0.19.0] - 2026-11-24

### Added
- Two sources at once.

[1.0.0]: https://example.invalid/compare/v0.19.0...v1.0.0
`;

function fixture(version = "1.0.0", overrides = {}) {
  const files = {
    "package.json": JSON.stringify({ name: "tickpane", version }),
    "package-lock.json": JSON.stringify({ name: "tickpane", version, lockfileVersion: 3, packages: { "": { name: "tickpane", version } } }),
    "src-tauri/Cargo.toml": `[package]\nname = "tickpane"\nversion = "${version}"\nedition = "2021"\n\n[dependencies]\nserde = { version = "1" }\n`,
    "src-tauri/Cargo.lock": `# generated\nversion = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.200"\n\n[[package]]\nname = "tickpane"\nversion = "${version}"\ndependencies = [\n "serde",\n]\n`,
    "src-tauri/tauri.conf.json": JSON.stringify({ version, plugins: { updater: { pubkey: pubkeyFor(), endpoints: [] } } }),
    "CHANGELOG.md": CHANGELOG,
  };
  return { ...files, ...overrides };
}

describe("checkRelease", () => {
  it("passes a consistent 1.0.0 with a key and a CHANGELOG section", () => {
    const r = checkRelease("v1.0.0", fixture());
    expect(r.errors).toEqual([]);
    expect(r.version).toBe("1.0.0");
    expect(r.keyId).toBe("0807060504030201");
    expect(r.notes).toBe("### Added\n- Updates from GitHub releases.");
  });

  it("refuses a tag that is not v + the version", () => {
    expect(checkRelease("1.0.0", fixture()).errors.join("\n")).toMatch(/expected "v1\.0\.0"/);
    expect(checkRelease("v1.0.1", fixture()).errors.join("\n")).toMatch(/does not match/);
  });

  it("names each file whose version differs", () => {
    const files = fixture("1.0.0", {
      "src-tauri/Cargo.lock": fixture("0.19.0")["src-tauri/Cargo.lock"],
      "package-lock.json": JSON.stringify({ version: "1.0.0", packages: { "": { version: "0.19.0" } } }),
    });
    const errors = checkRelease("v1.0.0", files).errors.join("\n");
    expect(errors).toMatch(/Cargo\.lock \(tickpane\): version 0\.19\.0/);
    expect(errors).toMatch(/packages\[""\]\.version\): version 0\.19\.0/);
  });

  it("refuses an empty or malformed updater key", () => {
    const empty = fixture("1.0.0", { "src-tauri/tauri.conf.json": JSON.stringify({ version: "1.0.0", plugins: { updater: { pubkey: "" } } }) });
    expect(checkRelease("v1.0.0", empty).errors.join("\n")).toMatch(/pubkey .* is empty/);
    const none = fixture("1.0.0", { "src-tauri/tauri.conf.json": JSON.stringify({ version: "1.0.0" }) });
    expect(checkRelease("v1.0.0", none).errors.join("\n")).toMatch(/is empty/);
  });

  it("refuses a CHANGELOG section without the release date", () => {
    const undated = fixture("1.0.0", { "CHANGELOG.md": "## [1.0.0] - Unreleased\n\n- x\n" });
    expect(checkRelease("v1.0.0", undated).errors.join("\n")).toMatch(/has no date; set it to the release day/);
    expect(checkRelease("v1.0.0", fixture("1.0.0", { "CHANGELOG.md": "## [1.0.0] - 2026-12-03\n\n- x\n" })).errors).toEqual([]);
  });

  it("refuses a missing or empty CHANGELOG section", () => {
    const missing = fixture("1.0.0", { "CHANGELOG.md": "# Changelog\n\n## [0.19.0] - 2026-11-24\n- x\n" });
    expect(checkRelease("v1.0.0", missing).errors.join("\n")).toMatch(/no section "## \[1\.0\.0\]/);
    const empty = fixture("1.0.0", { "CHANGELOG.md": "## [1.0.0] - 2026-11-25\n\n## [0.19.0]\n- x\n" });
    expect(checkRelease("v1.0.0", empty).errors.join("\n")).toMatch(/is empty/);
    const files = fixture();
    delete files["CHANGELOG.md"];
    expect(checkRelease("v1.0.0", files).errors.join("\n")).toMatch(/CHANGELOG\.md: not found/);
  });

  it("refuses broken JSON", () => {
    expect(checkRelease("v1.0.0", fixture("1.0.0", { "package.json": "{" })).errors.join("\n")).toMatch(/package\.json: not valid JSON/);
  });
});

describe("checkPubkey", () => {
  it("accepts a minisign Ed25519 public key", () => {
    expect(checkPubkey(pubkeyFor()).keyId).toBe("0807060504030201");
  });
  it("refuses other text", () => {
    expect(checkPubkey("not base64!").error).toMatch(/not base64/);
    expect(checkPubkey(Buffer.from("hello\nworld").toString("base64")).error).toMatch(/does not decode/);
    const shortKey = Buffer.from(`untrusted comment: x\n${Buffer.from("Edabc").toString("base64")}\n`).toString("base64");
    expect(checkPubkey(shortKey).error).toMatch(/42 bytes/);
    const notEd = Buffer.from(`untrusted comment: x\n${Buffer.alloc(42, 1).toString("base64")}\n`).toString("base64");
    expect(checkPubkey(notEd).error).toMatch(/not an Ed25519/);
  });
});

describe("file parsers", () => {
  it("reads the [package] version of Cargo.toml, not a dependency's", () => {
    expect(cargoTomlVersion('[dependencies]\nfoo = { version = "9" }\n[package]\nname = "x"\nversion = "1.2.3"\n')).toBe("1.2.3");
    expect(cargoTomlVersion('[dependencies]\nversion = "9"\n')).toBeNull();
  });
  it("reads the named package in Cargo.lock", () => {
    const lock = fixture("2.0.0")["src-tauri/Cargo.lock"];
    expect(cargoLockVersion(lock, "tickpane")).toBe("2.0.0");
    expect(cargoLockVersion(lock, "serde")).toBe("1.0.200");
    expect(cargoLockVersion(lock, "nope")).toBeNull();
  });
  it("cuts the CHANGELOG section at the next heading or the link list", () => {
    expect(changelogSection(CHANGELOG, "0.19.0")).toBe("### Added\n- Two sources at once.");
    expect(changelogSection("## 1.0.0\nText\r\n", "1.0.0")).toBe("Text");
    expect(changelogSection(CHANGELOG, "1.0")).toBeNull();
    expect(changelogSection("## [1.0.0-beta.1] - x\n- y\n", "1.0.0")).toBeNull();
  });
});

describe("readFiles", () => {
  const root = mkdtempSync(path.join(os.tmpdir(), "release-check-"));
  afterAll(() => rmSync(root, { recursive: true, force: true }));

  it("reads a checkout's files and leaves missing ones out", () => {
    const files = fixture();
    mkdirSync(path.join(root, "src-tauri"));
    for (const [name, text] of Object.entries(files)) if (name !== "CHANGELOG.md") writeFileSync(path.join(root, name), text);
    const read = readFiles(root);
    expect(Object.keys(read).sort()).toEqual(Object.keys(files).filter((n) => n !== "CHANGELOG.md").sort());
    expect(checkRelease("v1.0.0", read).errors).toEqual(["CHANGELOG.md: not found"]);
  });
});
