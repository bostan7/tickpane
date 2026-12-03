#!/usr/bin/env node
// Writes the updater's latest.json for a release:
//
//   node tools/latest-json.mjs --version <v> --tag <tag> --repo <owner/name>
//        --setup <Tickpane_<v>_x64-setup.exe> --sig <that file>.sig
//        [--notes-file <file>] [--pub-date <RFC 3339>] --out <latest.json>
//
// Both platform keys the updater looks up on Windows (windows-x86_64-nsis,
// then windows-x86_64) point at the NSIS setup on the release's download URL,
// with the .sig file's text as the signature. The version must match the tag
// ("v" + version) and the setup's file name, so a manifest can never announce
// a version its setup does not carry.

import { readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

// No build metadata ("+..."): its "+" would be %2B in the setup's address,
// which the updater's download check (src-tauri/src/updates.rs) refuses.
const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const REPO = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;
export const PLATFORM_KEYS = ["windows-x86_64-nsis", "windows-x86_64"];

/** RFC 3339 in UTC without fractions, e.g. 2026-11-25T10:00:00Z. */
export function rfc3339(date) {
  return date.toISOString().replace(/\.\d{3}Z$/, "Z");
}

/**
 * Builds the manifest object. Throws an Error with a sentence on bad input.
 * `signature` is the .sig file's text; `setupName` the setup's file name.
 */
export function buildLatestJson({ version, tag, repo, setupName, sigName, signature, notes = "", pubDate }) {
  if (!SEMVER.test(version ?? "")) throw new Error(`"${version}" is not a version like 1.2.3 (no "v", no "+" build data)`);
  if (tag !== `v${version}`) throw new Error(`the version ${version} does not match the tag "${tag}" (expected "v${version}")`);
  if (!REPO.test(repo ?? "")) throw new Error(`"${repo}" is not a repository like owner/name`);
  if (!setupName || !setupName.toLowerCase().endsWith("-setup.exe")) throw new Error("the setup must be the NSIS setup (*-setup.exe)");
  if (!setupName.includes(`_${version}_`)) throw new Error(`the setup ${setupName} is not the setup of version ${version}`);
  if (sigName !== undefined && sigName !== `${setupName}.sig`) throw new Error(`the signature file ${sigName} does not belong to ${setupName}`);
  const sig = String(signature ?? "").trim();
  if (sig === "" || !/^[A-Za-z0-9+/]+={0,2}$/.test(sig)) throw new Error("the .sig file is empty or not base64");
  if (!RFC3339.test(pubDate ?? "")) throw new Error(`"${pubDate}" is not an RFC 3339 date`);
  const url = `https://github.com/${repo}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(setupName)}`;
  const platforms = {};
  for (const key of PLATFORM_KEYS) platforms[key] = { signature: sig, url };
  return { version, notes: String(notes).trim(), pub_date: pubDate, platforms };
}

export function parseArgs(argv) {
  const known = ["version", "tag", "repo", "setup", "sig", "notes-file", "pub-date", "out"];
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const name = argv[i].startsWith("--") ? argv[i].slice(2) : null;
    if (!name || !known.includes(name)) return { error: `unknown argument ${argv[i]}` };
    const v = argv[++i];
    if (v === undefined) return { error: `--${name} needs a value` };
    opts[name] = v;
  }
  for (const required of ["version", "tag", "repo", "setup", "sig", "out"]) {
    if (opts[required] === undefined) return { error: `--${required} is required` };
  }
  return opts;
}

function main(argv) {
  const opts = parseArgs(argv);
  if (opts.error) {
    console.error(`latest-json: ${opts.error}`);
    console.error(
      "usage: node tools/latest-json.mjs --version <v> --tag <tag> --repo <owner/name> --setup <setup.exe> --sig <setup.exe.sig> [--notes-file <f>] [--pub-date <RFC 3339>] --out <latest.json>",
    );
    return 2;
  }
  try {
    const manifest = buildLatestJson({
      version: opts.version,
      tag: opts.tag,
      repo: opts.repo,
      setupName: path.basename(opts.setup),
      sigName: path.basename(opts.sig),
      signature: readFileSync(opts.sig, "utf8"),
      notes: opts["notes-file"] ? readFileSync(opts["notes-file"], "utf8") : "",
      pubDate: opts["pub-date"] ?? rfc3339(new Date()),
    });
    if (!statSync(opts.setup).isFile()) throw new Error(`${path.basename(opts.setup)} is not a file`);
    writeFileSync(opts.out, JSON.stringify(manifest, null, 2) + "\n", "utf8");
    console.log(`latest-json: wrote ${path.basename(opts.out)} for ${manifest.version} -> ${manifest.platforms[PLATFORM_KEYS[0]].url}`);
    return 0;
  } catch (e) {
    console.error(`latest-json: ${e.code === "ENOENT" ? `cannot read ${path.basename(e.path ?? "")}` : e.message}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
