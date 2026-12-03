#!/usr/bin/env node
// Counts how often the user folder and the Windows user name appear in built
// files, so a release program can be proved free of them.
//
//   node tools/scan-build.mjs <file>... [--needle <text>]... [--needle-env <NAME>]...
//
// The needles come from the environment at run time (USERPROFILE, USERNAME),
// never from the repo. Extra needles can be given as text (--needle, which
// shows them on the command line) or by the name of a variable that holds
// them (--needle-env, which keeps them out of the command line and the log).
// Matching ignores ASCII case and looks at UTF-8 and UTF-16LE. The output has
// counts per needle kind only, never a needle itself, and file paths are
// printed with the needles replaced, so the log stays clean.
//
// Exit code: 0 when every count is 0, 1 on any hit, 2 on a usage error or an
// unreadable file.

import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

/** Needles shorter than this are not scanned: they would match by chance. */
export const MIN_NEEDLE_LENGTH = 3;

/**
 * The needles to look for, from an environment and extra values.
 * Returns [{ kind, variants: string[] }]. A path needle also gets its
 * forward-slash and doubled-backslash spellings.
 */
export function needlesFrom(env, extra = []) {
  const needles = [];
  const folder = env.USERPROFILE;
  if (folder) {
    const trimmed = folder.replace(/[\\/]+$/, "");
    needles.push({ kind: "user folder", variants: pathVariants(trimmed) });
  }
  if (env.USERNAME) needles.push({ kind: "user name", variants: [env.USERNAME] });
  extra.forEach((value, i) => {
    if (value) needles.push({ kind: `extra needle ${i + 1}`, variants: pathVariants(value) });
  });
  return needles;
}

function pathVariants(text) {
  const set = new Set([text]);
  if (text.includes("\\") || text.includes("/")) {
    set.add(text.replace(/\\/g, "/"));
    set.add(text.replace(/\//g, "\\"));
    set.add(text.replace(/[\\/]/g, "\\\\"));
  }
  return [...set];
}

/** Lower-cases ASCII letters byte by byte (works for UTF-8 and UTF-16LE alike). */
export function foldAscii(buf) {
  const out = Buffer.from(buf);
  for (let i = 0; i < out.length; i++) {
    const b = out[i];
    if (b >= 0x41 && b <= 0x5a) out[i] = b + 0x20;
  }
  return out;
}

/** Non-overlapping occurrences of `needle` in `haystack` (both Buffers). */
export function countBytes(haystack, needle) {
  if (needle.length === 0) return 0;
  let count = 0;
  let at = haystack.indexOf(needle, 0);
  while (at !== -1) {
    count++;
    at = haystack.indexOf(needle, at + needle.length);
  }
  return count;
}

/**
 * Counts one needle (all its variants) in a folded haystack, per encoding.
 * The variants are folded the same way as the haystack, and their lower-
 * and upper-case forms are tried too for letters outside ASCII.
 */
export function countNeedle(folded, needle) {
  const result = { utf8: 0, utf16le: 0 };
  for (const encoding of ["utf8", "utf16le"]) {
    const seen = new Set();
    for (const variant of needle.variants) {
      for (const form of new Set([variant, variant.toLowerCase(), variant.toUpperCase()])) {
        const bytes = foldAscii(Buffer.from(form, encoding));
        const key = bytes.toString("hex");
        if (seen.has(key)) continue;
        seen.add(key);
        result[encoding] += countBytes(folded, bytes);
      }
    }
  }
  return result;
}

/** Scans one buffer for every needle. Returns [{ kind, utf8, utf16le, skipped }]. */
export function scanBuffer(buf, needles) {
  const folded = foldAscii(buf);
  return needles.map((needle) => {
    const shortest = Math.min(...needle.variants.map((v) => v.length));
    if (shortest < MIN_NEEDLE_LENGTH) return { kind: needle.kind, utf8: 0, utf16le: 0, skipped: true };
    return { kind: needle.kind, ...countNeedle(folded, needle), skipped: false };
  });
}

/** Replaces the needles in a text (for printing paths), longest first. */
export function redact(text, needles) {
  const all = needles
    .flatMap((n) => n.variants.map((v) => ({ v, label: `<${n.kind}>` })))
    .filter(({ v }) => v.length >= MIN_NEEDLE_LENGTH)
    .sort((a, b) => b.v.length - a.v.length);
  let out = text;
  for (const { v, label } of all) {
    const escaped = v.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    out = out.replace(new RegExp(escaped, "gi"), label);
  }
  return out;
}

/** Parses the command line. Returns { files, extra } or { error }. */
export function parseArgs(argv, env) {
  const files = [];
  const extra = [];
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--needle" || arg === "--needle-env") {
      const value = argv[++i];
      if (value === undefined) return { error: `${arg} needs a value` };
      if (arg === "--needle") extra.push(value);
      else if (env[value]) extra.push(env[value]);
      else return { error: `--needle-env: the variable ${value} is empty or not set` };
    } else if (arg.startsWith("--")) {
      return { error: `unknown option ${arg}` };
    } else {
      files.push(arg);
    }
  }
  if (files.length === 0) return { error: "no files given" };
  return { files, extra };
}

function main(argv, env) {
  const parsed = parseArgs(argv, env);
  if (parsed.error) {
    console.error(`scan-build: ${parsed.error}`);
    console.error("usage: node tools/scan-build.mjs <file>... [--needle <text>]... [--needle-env <NAME>]...");
    return 2;
  }
  const needles = needlesFrom(env, parsed.extra);
  if (needles.length === 0) {
    console.error("scan-build: USERPROFILE and USERNAME are not set and no extra needle was given; nothing to look for");
    return 2;
  }
  let hits = 0;
  for (const file of parsed.files) {
    const shown = redact(file, needles);
    let buf;
    try {
      buf = readFileSync(file);
    } catch (e) {
      console.error(`scan-build: cannot read ${shown}: ${e.code ?? e.message}`);
      return 2;
    }
    const counts = scanBuffer(buf, needles);
    const parts = counts.map((c) =>
      c.skipped
        ? `${c.kind}: not scanned (shorter than ${MIN_NEEDLE_LENGTH} characters)`
        : `${c.kind}: ${c.utf8 + c.utf16le} (UTF-8 ${c.utf8}, UTF-16LE ${c.utf16le})`,
    );
    const total = counts.reduce((sum, c) => sum + c.utf8 + c.utf16le, 0);
    hits += total;
    console.log(`${shown} (${buf.length} bytes): ${parts.join("; ")}`);
  }
  console.log(hits === 0 ? "scan-build: clean (0 hits)" : `scan-build: FOUND ${hits} hit(s)`);
  return hits === 0 ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2), process.env);
}
