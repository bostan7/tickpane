#!/usr/bin/env node
// Writes src-tauri/target/tickpane-remap.toml, the cargo config file that
// src-tauri/tauri.conf.json's build.runner hands to cargo
// (`cargo build|run --config target/tickpane-remap.toml ...`, run in src-tauri).
//
//   node tools/remap-config.mjs build    (first part of beforeBuildCommand)
//   node tools/remap-config.mjs dev      (first part of beforeDevCommand)
//
// For a release build it holds
//   [build]
//   rustflags = ["--remap-path-prefix=<folder>=<neutral name>", ...]
// for CARGO_HOME (default %USERPROFILE%\.cargo), RUSTUP_HOME (default
// %USERPROFILE%\.rustup) and USERPROFILE, so the program carries /cargo,
// /rustup and /home instead of the user folder and the Windows user name.
// For a debug build and for `tauri dev` it holds no rustflags, so those builds
// keep sharing one build cache with plain `cargo test` (which reads no such
// file). Every path comes from the environment at build time; nothing in the
// repo names a user folder.
//
// Release or debug: the Tauri CLI 2.11 sets TAURI_ENV_DEBUG=true for the
// before-commands of `tauri build --debug` and leaves it unset for `tauri
// build`. A dev run is never remapped, whatever the variable says.
//
// RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS in the environment take the place of
// config rustflags in cargo: with either set, nothing is remapped (this
// script warns). The file is written (atomically) every time, because cargo
// fails when a --config file is missing; `cargo clean` removes it, and the
// next Tauri build writes it again.

import { mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

/** Where the file goes: src-tauri/target, found from this script, not the cwd. */
export const REMAP_FILE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "target", "tickpane-remap.toml");

/** The neutral name each prefix becomes in the program. */
export const NEUTRAL = Object.freeze({ cargoHome: "/cargo", rustupHome: "/rustup", userProfile: "/home" });

/** True for the before-command of a release build (`tauri build` without --debug). */
export function isReleaseBuild(mode, env) {
  if (mode !== "build") return false;
  return env.TAURI_ENV_DEBUG !== "true";
}

/** An absolute folder without trailing separators, or null (empty, or a bare drive root). */
function cleanFolder(value, p) {
  if (typeof value !== "string" || value.trim() === "") return null;
  const folder = p.resolve(value.trim()).replace(/[\\/]+$/, "");
  const root = p.parse(folder + p.sep).root;
  if (folder.length + 1 <= root.length || folder === root) return null;
  return folder;
}

/**
 * The [from, to] pairs to remap, in the order rustc needs. rustc applies the
 * LAST matching --remap-path-prefix, so the shortest prefix comes first and
 * the longest (most specific) last: a crate under CARGO_HOME becomes
 * /cargo\..., not /home\.cargo\...
 */
export function remapPairs(env, p = path.win32) {
  const home = cleanFolder(env.USERPROFILE, p);
  const cargoHome = cleanFolder(env.CARGO_HOME, p) ?? (home ? p.join(home, ".cargo") : null);
  const rustupHome = cleanFolder(env.RUSTUP_HOME, p) ?? (home ? p.join(home, ".rustup") : null);
  const pairs = [];
  const seen = new Set();
  for (const [from, to] of [
    [cargoHome, NEUTRAL.cargoHome],
    [rustupHome, NEUTRAL.rustupHome],
    [home, NEUTRAL.userProfile],
  ]) {
    if (!from) continue;
    const key = p === path.win32 ? from.toLowerCase() : from;
    if (seen.has(key)) continue;
    seen.add(key);
    pairs.push([from, to]);
  }
  // A stable sort keeps the list order for prefixes of equal length.
  return pairs.sort((a, b) => a[0].length - b[0].length);
}

/** A TOML basic string: quotes, backslashes and control characters escaped. */
export function tomlString(text) {
  let out = '"';
  for (const ch of String(text)) {
    const code = ch.codePointAt(0);
    if (ch === '"') out += '\\"';
    else if (ch === "\\") out += "\\\\";
    else if (code < 0x20 || code === 0x7f) out += `\\u${code.toString(16).padStart(4, "0").toUpperCase()}`;
    else out += ch;
  }
  return out + '"';
}

/** The file's text: rustflags for a release build, a comment only otherwise. */
export function configText(pairs, release) {
  const head = [
    "# Written by tools/remap-config.mjs before every Tauri build or dev run; do not edit.",
    "# src-tauri/tauri.conf.json build.runner passes it to cargo with --config.",
  ];
  if (!release || pairs.length === 0) {
    return [...head, "# Not a release build: no rustflags, so the build cache stays shared with cargo test.", ""].join("\n");
  }
  const flags = pairs.map(([from, to]) => `  ${tomlString(`--remap-path-prefix=${from}=${to}`)},`);
  return [
    ...head,
    "# Release build: the build machine's folders become neutral names in the program.",
    "# RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS in the environment would take the place of these.",
    "[build]",
    "rustflags = [",
    ...flags,
    "]",
    "",
  ].join("\n");
}

/** Writes through a temporary file and a rename, so cargo never reads half a file. */
export function writeAtomic(file, text) {
  mkdirSync(path.dirname(file), { recursive: true });
  try {
    if (readFileSync(file, "utf8") === text) return false;
  } catch {
    // Missing or unreadable: write it.
  }
  const temp = `${file}.${process.pid}.tmp`;
  writeFileSync(temp, text, "utf8");
  for (let attempt = 1; ; attempt++) {
    try {
      renameSync(temp, file);
      return true;
    } catch (e) {
      if (attempt >= 20 || !["EPERM", "EBUSY", "EACCES"].includes(e.code)) {
        rmSync(temp, { force: true });
        throw e;
      }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 50);
    }
  }
}

function main(argv, env) {
  const mode = argv[0];
  if (mode !== "build" && mode !== "dev") {
    console.error("usage: node tools/remap-config.mjs build|dev");
    return 2;
  }
  const release = isReleaseBuild(mode, env);
  const pairs = release ? remapPairs(env) : [];
  writeAtomic(REMAP_FILE, configText(pairs, release));
  if (!release) {
    console.log(`remap-config: ${mode === "dev" ? "dev run" : "debug build"}; no path remapping`);
  } else {
    console.log(`remap-config: release build; ${pairs.length} path prefix(es) (CARGO_HOME, RUSTUP_HOME, USERPROFILE) become /cargo, /rustup, /home`);
    for (const name of ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"]) {
      if (env[name] !== undefined) {
        console.warn(`remap-config: warning: ${name} is set, so cargo ignores the config file's rustflags and this build is NOT remapped`);
      }
    }
  }
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2), process.env);
}
