#!/usr/bin/env node
// Checks that a tag can be released, before anything is built:
//
//   node tools/release-check.mjs <tag> [--notes-out <file>]
//
// - the tag is "v" + the version, and the version is the same in package.json,
//   the root entries of package-lock.json, src-tauri/Cargo.toml, the tickpane
//   entry of src-tauri/Cargo.lock and src-tauri/tauri.conf.json;
// - plugins.updater.pubkey in tauri.conf.json is set and is a minisign public
//   key (base64 of "untrusted comment: ..." and a base64 line of 42 bytes
//   starting with "Ed"), the form `tauri signer generate` writes;
// - CHANGELOG.md has a section for the version, which --notes-out writes to a
//   file for the release notes and latest.json.
//
// Exit code 0 when all is well, 1 with a list of problems otherwise.

import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// No build metadata ("+..."), as tools/latest-json.mjs: the updater would not
// download a setup whose address holds its %2B.
const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

/** The version in the [package] table of a Cargo.toml, or null. */
export function cargoTomlVersion(text) {
  let inPackage = false;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith("[")) {
      inPackage = line === "[package]";
      continue;
    }
    if (!inPackage) continue;
    const m = line.match(/^version\s*=\s*"([^"]*)"/);
    if (m) return m[1];
  }
  return null;
}

/** The version of the named package in a Cargo.lock, or null. */
export function cargoLockVersion(text, name) {
  for (const block of text.split(/\r?\n(?=\[\[package\]\])/)) {
    const n = block.match(/^name\s*=\s*"([^"]*)"/m);
    if (!n || n[1] !== name) continue;
    const v = block.match(/^version\s*=\s*"([^"]*)"/m);
    return v ? v[1] : null;
  }
  return null;
}

/** Strict base64 to a Buffer, or null. */
export function decodeBase64(text) {
  const s = String(text).replace(/\s+/g, "");
  if (s === "" || s.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(s)) return null;
  return Buffer.from(s, "base64");
}

/**
 * Checks a Tauri updater public key (base64 of a minisign public key file).
 * Returns { keyId } (hex, as minisign shows it) or { error }.
 */
export function checkPubkey(pubkey) {
  if (typeof pubkey !== "string" || pubkey.trim() === "") {
    return { error: "plugins.updater.pubkey in src-tauri/tauri.conf.json is empty; put the public key there first" };
  }
  const outer = decodeBase64(pubkey);
  if (!outer) return { error: "plugins.updater.pubkey is not base64" };
  const lines = outer.toString("utf8").split(/\r?\n/).filter((l) => l.trim() !== "");
  if (lines.length < 2 || !lines[0].startsWith("untrusted comment:")) {
    return { error: 'plugins.updater.pubkey does not decode to a minisign public key ("untrusted comment: ..." and a key line)' };
  }
  const key = decodeBase64(lines[1]);
  if (!key || key.length !== 42) return { error: "plugins.updater.pubkey: the key line is not 42 bytes of base64" };
  if (key.subarray(0, 2).toString("latin1") !== "Ed") return { error: 'plugins.updater.pubkey: the key is not an Ed25519 minisign key ("Ed")' };
  return { keyId: Buffer.from(key.subarray(2, 10)).reverse().toString("hex").toUpperCase() };
}

/** The heading line of a version's section: "## [1.0.0] …" or "## 1.0.0 …". */
function headingFor(version) {
  const escaped = version.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^##\\s+(?:\\[v?${escaped}\\]|v?${escaped})(?:\\s|$)`);
}

/**
 * Whether the version's section heading carries a date (YYYY-MM-DD), as it
 * must once it is released: "## [1.0.0] - Unreleased" does not.
 */
export function changelogDated(text, version) {
  const heading = headingFor(version);
  const line = text.split(/\r?\n/).find((l) => heading.test(l));
  return line !== undefined && /\s\d{4}-\d{2}-\d{2}(?:\s|$)/.test(line);
}

/**
 * The body of a Keep a Changelog section, "## [1.0.0] - 2026-11-25" (the
 * date and brackets are optional), up to the next "## " heading or the link
 * definitions at the end. Returns null when there is no such section.
 */
export function changelogSection(text, version) {
  const lines = text.split(/\r?\n/);
  const heading = headingFor(version);
  const start = lines.findIndex((l) => heading.test(l));
  if (start === -1) return null;
  const body = [];
  for (const line of lines.slice(start + 1)) {
    if (/^##\s/.test(line) || /^\[[^\]]+\]:\s*\S/.test(line)) break;
    body.push(line);
  }
  return body.join("\n").trim();
}

/**
 * Checks everything. `files` holds the texts of the files (not paths).
 * Returns { version, errors: string[], keyId, notes }.
 */
export function checkRelease(tag, files) {
  const errors = [];
  const json = (name) => {
    try {
      return JSON.parse(files[name]);
    } catch (e) {
      errors.push(`${name}: not valid JSON (${e.message})`);
      return {};
    }
  };
  const pkg = json("package.json");
  const lock = json("package-lock.json");
  const conf = json("src-tauri/tauri.conf.json");

  const versions = {
    "package.json": pkg.version,
    "package-lock.json (version)": lock.version,
    'package-lock.json (packages[""].version)': lock.packages?.[""]?.version,
    "src-tauri/Cargo.toml": cargoTomlVersion(files["src-tauri/Cargo.toml"] ?? ""),
    "src-tauri/Cargo.lock (tickpane)": cargoLockVersion(files["src-tauri/Cargo.lock"] ?? "", "tickpane"),
    "src-tauri/tauri.conf.json": conf.version,
  };
  const version = versions["package.json"];
  for (const [where, v] of Object.entries(versions)) {
    if (typeof v !== "string" || v === "") errors.push(`${where}: no version found`);
    else if (v !== version) errors.push(`${where}: version ${v} differs from package.json's ${version}`);
  }
  if (typeof version === "string" && !SEMVER.test(version)) errors.push(`package.json: "${version}" is not a version like 1.2.3 (no "+" build data)`);
  if (typeof version === "string" && tag !== `v${version}`) errors.push(`tag "${tag}" does not match the version: expected "v${version}"`);

  const key = checkPubkey(conf.plugins?.updater?.pubkey);
  if (key.error) errors.push(key.error);

  let notes = null;
  if (typeof files["CHANGELOG.md"] !== "string") {
    errors.push("CHANGELOG.md: not found");
  } else if (typeof version === "string") {
    notes = changelogSection(files["CHANGELOG.md"], version);
    if (notes === null) errors.push(`CHANGELOG.md: no section "## [${version}] - <date>"`);
    else if (notes === "") errors.push(`CHANGELOG.md: the section for ${version} is empty`);
    if (notes !== null && !changelogDated(files["CHANGELOG.md"], version)) {
      errors.push(`CHANGELOG.md: the section for ${version} has no date; set it to the release day ("## [${version}] - YYYY-MM-DD")`);
    }
  }
  return { version, errors, keyId: key.keyId ?? null, notes };
}

export const FILES = [
  "package.json",
  "package-lock.json",
  "src-tauri/Cargo.toml",
  "src-tauri/Cargo.lock",
  "src-tauri/tauri.conf.json",
  "CHANGELOG.md",
];

/** Reads the files from a checkout; a missing one is left out. */
export function readFiles(root) {
  const files = {};
  for (const name of FILES) {
    try {
      files[name] = readFileSync(path.join(root, name), "utf8");
    } catch {
      // checkRelease reports what is missing.
    }
  }
  return files;
}

function main(argv) {
  const tag = argv[0];
  let notesOut = null;
  for (let i = 1; i < argv.length; i++) {
    if (argv[i] === "--notes-out" && argv[i + 1]) notesOut = argv[++i];
    else {
      console.error(`release-check: unknown argument ${argv[i]}`);
      return 2;
    }
  }
  if (!tag || tag.startsWith("--")) {
    console.error("usage: node tools/release-check.mjs <tag> [--notes-out <file>]");
    return 2;
  }
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const files = readFiles(root);
  for (const name of FILES) if (!(name in files) && name !== "CHANGELOG.md") console.error(`release-check: cannot read ${name}`);
  const result = checkRelease(tag, files);
  if (result.errors.length > 0) {
    console.error(`release-check: ${tag} cannot be released:`);
    for (const e of result.errors) console.error(`  - ${e}`);
    return 1;
  }
  if (notesOut) writeFileSync(notesOut, result.notes + "\n", "utf8");
  console.log(`release-check: ${tag} is ready (version ${result.version} in all five places, updater key ${result.keyId}, CHANGELOG section found)`);
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
