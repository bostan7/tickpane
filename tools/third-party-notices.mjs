#!/usr/bin/env node
// Writes THIRD-PARTY-NOTICES.md: the open-source code that ships in Tickpane,
// with the licence and notice texts its licences ask to go with the program.
//
//   node tools/third-party-notices.mjs
//
// src-tauri/tauri.conf.json runs it at the end of beforeBuildCommand, after
// `npm run build`. It writes src-tauri/target/notices/THIRD-PARTY-NOTICES.md,
// and bundle.resources installs everything in that folder into the install
// folder, so Setup puts THIRD-PARTY-NOTICES.md beside tickpane.exe. The release
// workflow also attaches the file to the draft release.
//
// What it credits is what ships:
// - Rust crates compiled into tickpane.exe. It reads `cargo metadata
//   --filter-platform x86_64-pc-windows-msvc` and walks resolve.nodes from the
//   tickpane package along normal dependencies for that platform (dep_kinds
//   kind null, with a cfg(...) condition evaluated for the target), leaving
//   out build and dev dependencies, proc-macro crates (and what only they
//   use) and Tickpane itself. cargo metadata merges into that graph the
//   features that build scripts and tests turn on (tauri-build's tauri-utils
//   features bring html5ever, schemars, proc-macro2 and more), so the walk is
//   then narrowed to the crates that `cargo tree -e normal,no-proc-macro
//   --target x86_64-pc-windows-msvc` lists, which resolves features as a
//   release build does. Every crate cargo tree lists must be one the walk
//   found, or the script stops. The Rust standard library gets a line of its
//   own.
// - JavaScript packages bundled into the pages, as vite.config.ts lists them
//   in src-tauri/target/third-party-js.json during `npm run build`
//   (tools/third-party-js.mjs), with their licence files from node_modules.
// - Short sections for WebView2 (from bundle.windows.webviewInstallMode in
//   tauri.conf.json) and for Setup itself (NSIS and Tauri's NSIS plugin).
// - Microsoft's WebView2 loader, in the WebView2 section: the crate
//   webview2-com-sys links it into tickpane.exe from Microsoft's WebView2 SDK,
//   but holds no copy of the SDK's licence, so none is found beside its
//   Cargo.toml. The licence is kept word for word in
//   tools/licences/webview2-sdk.txt, and the script stops when it is missing
//   while that crate ships.
//
// For each crate and package: name, version, licence (the SPDX expression,
// or the licence file it names) and repository, and the texts of the
// LICENSE*, LICENCE*, COPYING*, COPYRIGHT* and NOTICE* files beside its
// Cargo.toml or package.json (so Apache-2.0 NOTICE files come along), plus
// the file that license_file names. Identical texts appear once, with the
// crates and packages they cover. Crates without a licence file are listed
// with their SPDX id and repository, and counted in the summary it prints.
//
// Privacy: the file and what this script prints hold names, versions, URLs
// and licence texts, never a path on this PC (cargo's paths include the user
// folder). The script refuses to write a file that holds the checkout's
// folder, the user folder, CARGO_HOME or RUSTUP_HOME, and prints cargo's
// errors with those folders replaced by <names>.
//
// The output is sorted and carries no date, so the same Cargo.lock and
// node_modules give the same bytes. The file is rewritten only when its text
// changes (through a temporary file outside the installed folder).
//
// Exit code: 0 when written or unchanged, 1 on an error, 2 on a usage error.

import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { jsListFile, parseJsList } from "./third-party-js.mjs";

/** The checkout's root folder, found from this script, not the cwd. */
export const CHECKOUT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
export const NOTICES_NAME = "THIRD-PARTY-NOTICES.md";
/** bundle.resources in tauri.conf.json installs everything in this folder. */
export const NOTICES_DIR = path.join(CHECKOUT, "src-tauri", "target", "notices");
export const NOTICES_FILE = path.join(NOTICES_DIR, NOTICES_NAME);

/**
 * The platform the program is built for, with the cfg values
 * `rustc --print cfg --target x86_64-pc-windows-msvc` gives (Rust 1.89), which
 * is what cargo evaluates dependency conditions against.
 */
export const TARGET = Object.freeze({
  triple: "x86_64-pc-windows-msvc",
  flags: Object.freeze(["debug_assertions", "windows"]),
  values: Object.freeze({
    panic: ["unwind"],
    target_abi: [""],
    target_arch: ["x86_64"],
    target_endian: ["little"],
    target_env: ["msvc"],
    target_family: ["windows"],
    target_feature: ["cmpxchg16b", "fxsr", "sse", "sse2", "sse3"],
    target_has_atomic: ["8", "16", "32", "64", "128", "ptr"],
    target_os: ["windows"],
    target_pointer_width: ["64"],
    target_vendor: ["pc"],
  }),
});

/** The package the walk starts from. */
export const ROOT_PACKAGE = "tickpane";

const CARGO_ARGS = Object.freeze({
  metadata: ["metadata", "--format-version", "1", "--filter-platform", TARGET.triple, "--locked", "--manifest-path", "src-tauri/Cargo.toml"],
  tree: ["tree", "-e", "normal,no-proc-macro", "--target", TARGET.triple, "--prefix", "none", "--format", "{p}", "--locked", "--manifest-path", "src-tauri/Cargo.toml"],
});

// ---------- ordering ----------

/** Code-unit order: the same on every PC, whatever its language. */
export function compareText(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

/** Version order: numeric parts as numbers, the rest as text. */
export function compareVersions(a, b) {
  const pa = String(a).split(/[.+-]/);
  const pb = String(b).split(/[.+-]/);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    if (pa[i] === undefined) return -1;
    if (pb[i] === undefined) return 1;
    const na = /^\d+$/.test(pa[i]) ? Number(pa[i]) : null;
    const nb = /^\d+$/.test(pb[i]) ? Number(pb[i]) : null;
    const c = na !== null && nb !== null ? na - nb : compareText(pa[i], pb[i]);
    if (c !== 0) return Math.sign(c);
  }
  return compareText(String(a), String(b));
}

const KIND_ORDER = { crate: 0, npm: 1 };

/** Crates first, then npm packages; each by name, then version. */
export function compareComponents(a, b) {
  return (
    (KIND_ORDER[a.kind] ?? 9) - (KIND_ORDER[b.kind] ?? 9) ||
    compareText(a.name, b.name) ||
    compareVersions(a.version, b.version)
  );
}

// ---------- the platform conditions of dependencies ----------

function cfgTokens(expr) {
  const tokens = [];
  const pattern = /\s*(?:([A-Za-z_][A-Za-z0-9_]*)|"((?:[^"\\]|\\.)*)"|([(),=]))/y;
  let at = 0;
  while (at < expr.length) {
    if (/^\s*$/.test(expr.slice(at))) break;
    pattern.lastIndex = at;
    const m = pattern.exec(expr);
    if (!m) throw new Error(`cannot read the platform condition ${expr}`);
    at = pattern.lastIndex;
    if (m[1] !== undefined) tokens.push({ kind: "name", value: m[1] });
    else if (m[2] !== undefined) tokens.push({ kind: "string", value: m[2].replace(/\\(.)/g, "$1") });
    else tokens.push({ kind: m[3] });
  }
  return tokens;
}

/**
 * Evaluates a `cfg(...)` expression for a platform: all(), any(), not(),
 * names (`windows`) and `key = "value"` pairs. A name or value the platform
 * does not have is false, as in rustc. Throws on a malformed expression.
 */
export function evalCfg(expr, platform = TARGET) {
  const tokens = cfgTokens(expr);
  let i = 0;
  const fail = () => {
    throw new Error(`cannot read the platform condition ${expr}`);
  };
  const take = (kind) => {
    if (tokens[i]?.kind !== kind) fail();
    return tokens[i++];
  };
  const predicate = () => {
    const name = take("name").value;
    if (tokens[i]?.kind === "(") {
      if (!["all", "any", "not"].includes(name)) fail();
      take("(");
      const args = [];
      while (tokens[i]?.kind !== ")") {
        args.push(predicate());
        if (tokens[i]?.kind === ",") i++;
        else break;
      }
      take(")");
      if (name === "all") return args.every(Boolean);
      if (name === "any") return args.some(Boolean);
      if (args.length !== 1) fail();
      return !args[0];
    }
    if (tokens[i]?.kind === "=") {
      i++;
      const value = take("string").value;
      return (platform.values[name] ?? []).includes(value);
    }
    return platform.flags.includes(name);
  };
  if (take("name").value !== "cfg") fail();
  take("(");
  const result = predicate();
  take(")");
  if (i !== tokens.length) fail();
  return result;
}

/** True when a dep_kinds target holds for the platform: none (all), its triple, or a cfg(...) that holds. */
export function targetApplies(target, platform = TARGET) {
  if (target === null || target === undefined) return true;
  const text = String(target).trim();
  return text.startsWith("cfg(") ? evalCfg(text, platform) : text === platform.triple;
}

/** True when a resolve edge is a normal dependency (kind null) on the platform. */
export function isNormalForPlatform(dep, platform = TARGET) {
  if (!Array.isArray(dep.dep_kinds)) {
    throw new Error(`cargo metadata gave no dep_kinds for ${dep.name}; a newer cargo is needed`);
  }
  return dep.dep_kinds.some((k) => (k.kind === null || k.kind === undefined) && targetApplies(k.target, platform));
}

/** True for a procedural macro crate: it runs in the compiler and is not in the program. */
export function isProcMacro(pkg) {
  return (pkg.targets ?? []).some((t) => (t.kind ?? []).includes("proc-macro"));
}

// ---------- which crates ship ----------

/**
 * The crates compiled into the program, by cargo metadata: a walk of
 * resolve.nodes from the root package along normal dependencies for the
 * platform. Build and dev dependencies are not followed, proc-macro crates are
 * left out with what only they use, and the root itself is not listed.
 * Returns the package objects, sorted by name and version.
 */
export function walkShippedCrates(metadata, platform = TARGET, rootName = ROOT_PACKAGE) {
  const packages = new Map((metadata.packages ?? []).map((p) => [p.id, p]));
  const nodes = new Map((metadata.resolve?.nodes ?? []).map((n) => [n.id, n]));
  const rootId = (metadata.workspace_members ?? []).find((id) => packages.get(id)?.name === rootName);
  if (!rootId) throw new Error(`cargo metadata has no workspace package named ${rootName}`);
  const seen = new Set([rootId]);
  const queue = [rootId];
  const shipped = [];
  for (let next = 0; next < queue.length; next++) {
    const node = nodes.get(queue[next]);
    if (!node) throw new Error(`cargo metadata's resolve has no node for ${packages.get(queue[next])?.name ?? "a package"}`);
    for (const dep of node.deps ?? []) {
      if (seen.has(dep.pkg) || !isNormalForPlatform(dep, platform)) continue;
      const pkg = packages.get(dep.pkg);
      if (!pkg) throw new Error(`cargo metadata's resolve names a package it does not list (${dep.name})`);
      seen.add(dep.pkg);
      if (isProcMacro(pkg)) continue;
      shipped.push(pkg);
      queue.push(dep.pkg);
    }
  }
  return shipped.sort(compareComponents);
}

/** The "name version" keys in `cargo tree --prefix none --format {p}` output. */
export function parseCargoTree(text) {
  const keys = new Set();
  for (const line of String(text).split(/\r?\n/)) {
    const m = /^(\S+) v(\S+)/.exec(line.trim());
    if (m) keys.add(`${m[1]} ${m[2]}`);
  }
  return keys;
}

/**
 * Narrows the walked crates to those cargo tree lists. Throws when cargo tree
 * lists nothing, or a crate the walk did not find (the two would disagree
 * about what ships, so neither can be trusted).
 */
export function narrowToTree(crates, treeKeys, rootName = ROOT_PACKAGE) {
  const walked = new Set(crates.map((c) => `${c.name} ${c.version}`));
  const others = [...treeKeys].filter((k) => !k.startsWith(`${rootName} `));
  if (others.length === 0) throw new Error("cargo tree listed no dependencies");
  const unknown = others.filter((k) => !walked.has(k)).sort(compareText);
  if (unknown.length > 0) {
    throw new Error(`cargo tree lists crates that the walk of cargo metadata did not find: ${unknown.slice(0, 5).join(", ")}${unknown.length > 5 ? ", ..." : ""}`);
  }
  return {
    kept: crates.filter((c) => treeKeys.has(`${c.name} ${c.version}`)),
    left: crates.filter((c) => !treeKeys.has(`${c.name} ${c.version}`)),
  };
}

// ---------- licence files and texts ----------

/** Licence and notice files: LICENSE*, LICENCE*, COPYING*, COPYRIGHT*, NOTICE*, in any case. */
export const LICENCE_FILE = /^(licen[cs]e|copying|copyright|notice)/i;

/** The licence and notice files among a folder's entries ({ name, isFile }), sorted. */
export function licenceFileNames(entries) {
  return entries
    .filter((e) => e.isFile && LICENCE_FILE.test(e.name))
    .map((e) => e.name)
    .sort(compareText);
}

/**
 * A licence text as it is compared and shown: no byte order mark, LF line
 * ends, no spaces at line ends, no blank lines at either end.
 */
export function normalizeText(text) {
  return String(text)
    .replace(/^\uFEFF/, "")
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => line.replace(/[ \t\f\v]+$/, ""))
    .join("\n")
    .replace(/^\n+/, "")
    .replace(/\n+$/, "");
}

/** UTF-8 text, or Latin-1 when the bytes are not UTF-8; null for a binary file. */
export function decodeText(bytes) {
  if (bytes.includes(0)) return null;
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return bytes.toString("latin1");
  }
}

function isFileAt(file) {
  try {
    return statSync(file).isFile();
  } catch {
    return false;
  }
}

/**
 * The licence and notice texts of a crate or package folder: its licence
 * files and the file `licenseFile` names (only inside the folder). Returns
 * [{ file, text }] with the file's name relative to the folder, '/'-separated.
 */
export function readLicenceTexts(dir, licenseFile = null) {
  const entries = readdirSync(dir, { withFileTypes: true }).map((e) => ({
    name: e.name,
    isFile: e.isFile() || (e.isSymbolicLink() && isFileAt(path.join(dir, e.name))),
  }));
  const names = licenceFileNames(entries);
  if (typeof licenseFile === "string" && licenseFile.trim() !== "") {
    const full = path.resolve(dir, licenseFile.trim());
    const inside = path.relative(dir, full);
    if (inside !== "" && !inside.startsWith("..") && !path.isAbsolute(inside) && isFileAt(full)) {
      const name = inside.split(path.sep).join("/");
      if (!names.some((n) => n.toLowerCase() === name.toLowerCase())) names.push(name);
    }
  }
  const texts = [];
  for (const name of names) {
    const raw = decodeText(readFileSync(path.join(dir, ...name.split("/"))));
    if (raw === null) continue;
    const text = normalizeText(raw);
    if (text !== "") texts.push({ file: name, text });
  }
  return texts;
}

/**
 * Vite's LICENSE.md (made by the same tool as Rollup's) gives its own licence
 * and then, after this heading, the licences of the dependencies bundled into
 * Vite's own Node build. What Vite puts into the pages is its own code (the
 * module preload polyfill), so only the part before the heading applies.
 */
const BUNDLED_DEPENDENCIES_HEADING = /^#{1,6}[ \t]*Licenses of bundled dependencies[ \t]*$/m;

/** The part of an npm package's licence text that covers its own code. */
export function ownLicencePart(text) {
  const m = BUNDLED_DEPENDENCIES_HEADING.exec(text);
  return m ? normalizeText(text.slice(0, m.index)) : text;
}

/** A browsable repository address from a Cargo.toml or package.json value, or null. */
export function repositoryUrl(value) {
  const raw = typeof value === "string" ? value : value && typeof value.url === "string" ? value.url : null;
  if (!raw || raw.trim() === "") return null;
  let url = raw.trim();
  const shorthand = /^(?:github:)?([A-Za-z0-9-]+)\/([A-Za-z0-9._-]+)$/.exec(url);
  if (shorthand) return `https://github.com/${shorthand[1]}/${shorthand[2].replace(/\.git$/, "")}`;
  url = url
    .replace(/^git\+/, "")
    .replace(/^git:\/\//, "https://")
    .replace(/^ssh:\/\/git@/, "https://")
    .replace(/^git@([^:/]+):/, "https://$1/");
  return url.replace(/\/+$/, "").replace(/\.git$/, "");
}

/** The licence as shown: the SPDX expression, else the licence file it names. */
export function licenceLabel(license, licenseFile) {
  if (typeof license === "string" && license.trim() !== "") return license.trim();
  if (typeof licenseFile === "string" && licenseFile.trim() !== "") {
    const file = licenseFile.trim();
    // Never a full path: only the file's name when it is absolute.
    const absolute = path.win32.isAbsolute(file) || path.posix.isAbsolute(file);
    return `see ${absolute ? path.win32.basename(file) : file.replace(/\\/g, "/")}`;
  }
  return "not given";
}

/** An npm package.json licence field (a string, an object or an old array) as an expression. */
export function npmLicence(pkg) {
  const one = (l) => (typeof l === "string" ? l : l && typeof l.type === "string" ? l.type : null);
  if (pkg.license !== undefined) return one(pkg.license) ?? "not given";
  if (Array.isArray(pkg.licenses)) {
    const all = pkg.licenses.map(one).filter(Boolean);
    if (all.length) return all.join(" OR ");
  }
  return "not given";
}

/** A crate from cargo metadata as a component, with its licence texts. */
export function crateComponent(pkg) {
  return {
    kind: "crate",
    name: pkg.name,
    version: pkg.version,
    license: licenceLabel(pkg.license, pkg.license_file),
    repository: repositoryUrl(pkg.repository) ?? repositoryUrl(pkg.homepage),
    texts: readLicenceTexts(path.dirname(pkg.manifest_path), pkg.license_file),
  };
}

/** An npm package in node_modules as a component, with its licence texts. */
export function npmComponent(name, nodeModules) {
  const dir = path.join(nodeModules, ...name.split("/"));
  let pkg;
  try {
    pkg = JSON.parse(readFileSync(path.join(dir, "package.json"), "utf8"));
  } catch {
    throw new Error(`node_modules has no readable package.json for ${name}; run npm ci`);
  }
  return {
    kind: "npm",
    name,
    version: typeof pkg.version === "string" ? pkg.version : "unknown",
    license: npmLicence(pkg),
    repository: repositoryUrl(pkg.repository) ?? repositoryUrl(pkg.homepage),
    texts: readLicenceTexts(dir).map((t) => ({ file: t.file, text: ownLicencePart(t.text) })),
  };
}

// ---------- grouping ----------

/**
 * Groups identical texts: [{ text, users: [{ component, file }] }], each text
 * once, its users sorted, the groups in the order of their first user.
 */
export function groupTexts(components) {
  const byText = new Map();
  for (const component of components) {
    for (const { file, text } of component.texts) {
      if (!byText.has(text)) byText.set(text, { text, users: [] });
      byText.get(text).users.push({ component, file });
    }
  }
  const byUser = (a, b) => compareComponents(a.component, b.component) || compareText(a.file, b.file);
  const groups = [...byText.values()];
  for (const group of groups) group.users.sort(byUser);
  return groups.sort((a, b) => byUser(a.users[0], b.users[0]) || compareText(a.text, b.text));
}

// ---------- WebView2 and Setup ----------

/** The WebView2 install mode Setup uses: bundle.windows.webviewInstallMode.type, by default downloadBootstrapper. */
export function webviewMode(tauriConf) {
  const mode = tauriConf?.bundle?.windows?.webviewInstallMode;
  if (typeof mode === "string") return mode;
  return typeof mode?.type === "string" ? mode.type : "downloadBootstrapper";
}

/**
 * The WebView2 section's text for an install mode: whether Setup contains
 * Microsoft's bootstrapper (embedBootstrapper), its offline installer, the
 * runtime itself, or nothing of it.
 */
export function webviewText(mode) {
  const intro = "Tickpane shows its windows with Microsoft Edge WebView2, which is part of Windows 11.";
  const terms = (what) => `${what} Microsoft software under Microsoft's own licence terms.`;
  switch (mode) {
    case "downloadBootstrapper":
      return `${intro} Setup does not contain it: only if WebView2 is missing does Setup download Microsoft's WebView2 bootstrapper from Microsoft and run it. ${terms("WebView2 is")}`;
    case "embedBootstrapper":
      return `${intro} Setup contains Microsoft's WebView2 bootstrapper (MicrosoftEdgeWebview2Setup.exe) and runs it only if WebView2 is missing. ${terms("The bootstrapper and WebView2 are")}`;
    case "offlineInstaller":
      return `${intro} Setup contains Microsoft's WebView2 Runtime offline installer and runs it only if WebView2 is missing. ${terms("The installer and WebView2 are")}`;
    case "fixedRuntime":
      return `${intro} The install folder holds a fixed version of Microsoft's WebView2 Runtime, which Tickpane uses instead. ${terms("WebView2 is")}`;
    case "skip":
      return `${intro} Setup neither contains nor installs it. ${terms("WebView2 is")}`;
    default:
      return `${intro} Setup handles it in Tauri's "${mode}" mode. ${terms("WebView2 is")}`;
  }
}

/**
 * Microsoft's WebView2 loader, which finds WebView2 on the PC and starts it.
 * The crate links WebView2LoaderStatic.lib, from Microsoft's WebView2 SDK, into
 * tickpane.exe, and names only its own licence. The SDK's asks for its notice,
 * conditions and disclaimer to go with the program, so its text is kept here.
 */
export const WEBVIEW2_LOADER = Object.freeze({
  crate: "webview2-com-sys",
  /**
   * The SDK in each version of the crate that was looked at: its changelog and
   * the version of the WebView2Loader.dll in it say which. For another version,
   * compare the text with the licence of the SDK it holds, then add it here.
   */
  sdks: Object.freeze({ "0.38.2": "1.0.3650.58" }),
  /** The text of https://www.nuget.org/packages/Microsoft.Web.WebView2/<SDK version>/License. */
  licenceFile: path.join(CHECKOUT, "tools", "licences", "webview2-sdk.txt"),
});

/**
 * What the WebView2 section says of the loader: { text, licence }, or null when
 * the crate that links it is not among the components. Throws when it is and
 * `licence` is not the SDK's licence: the program must not ship without it.
 */
export function webviewLoader(crates, licence) {
  const crate = crates.find((c) => c.name === WEBVIEW2_LOADER.crate);
  if (!crate) return null;
  const text = normalizeText(licence ?? "");
  if (!/^Copyright \(C\) Microsoft Corporation\b/.test(text)) {
    throw new Error(`${WEBVIEW2_LOADER.crate} links Microsoft's WebView2 loader into tickpane.exe, and the licence it needs (tools/licences/webview2-sdk.txt) is missing`);
  }
  const sdk = WEBVIEW2_LOADER.sdks[crate.version];
  return {
    text:
      "tickpane.exe contains Microsoft's WebView2 loader (WebView2LoaderStatic.lib), the part of " +
      `the WebView2 SDK${sdk ? ` ${sdk}` : ""} (https://www.nuget.org/packages/Microsoft.Web.WebView2) ` +
      `that finds WebView2 on the PC. It comes with the crate ${crate.name} ${crate.version} and is ` +
      "under the SDK's own licence:",
    licence: text,
  };
}

/**
 * The Setup section's text. `cli` is { version, license } of @tauri-apps/cli,
 * or null. NSIS's licences are those of its COPYING file (NSIS 3.11, the
 * version the Tauri CLI downloads); the plugin's licence is not stated here
 * because no copy of it comes with the plugin.
 */
export function installerText(setupName, cli) {
  const bundler = cli
    ? `Tauri's bundler (the Tauri CLI ${cli.version}, ${cli.license}, https://github.com/tauri-apps/tauri)`
    : "Tauri's bundler (https://github.com/tauri-apps/tauri)";
  return (
    `Setup (${setupName}) is made by ${bundler} from its NSIS template. ` +
    "It is an NSIS installer (Nullsoft Scriptable Install System, https://nsis.sourceforge.io): " +
    "NSIS is under the zlib/libpng licence, except its LZMA decompression code, which is under the " +
    "Common Public License 1.0 with an exception from its authors; NSIS's source code is available " +
    "at that address. Setup also uses Tauri's nsis_tauri_utils plugin " +
    "(https://github.com/tauri-apps/nsis-tauri-utils)."
  );
}

/** The Rust standard library's line: it is compiled into every Rust program. */
export const RUST_STD_TEXT =
  "The Rust standard library is compiled into tickpane.exe as well: Apache-2.0 OR MIT, " +
  "https://github.com/rust-lang/rust (its detailed copyright notices come with every Rust " +
  "toolchain, in share/doc/rust/COPYRIGHT-library.html).";

// ---------- Markdown ----------

/** A paragraph broken into lines of at most `width` characters, at spaces (a longer word gets a line of its own). */
export function wrap(text, width = 78) {
  const lines = [];
  let line = "";
  for (const word of String(text).split(/\s+/).filter(Boolean)) {
    if (line === "") line = word;
    else if (line.length + 1 + word.length <= width) line += ` ${word}`;
    else {
      lines.push(line);
      line = word;
    }
  }
  if (line !== "") lines.push(line);
  return lines.join("\n");
}

/**
 * A list item "- head item, item, ..." broken into lines of at most `width`
 * characters between items (continuation lines indented by two spaces).
 */
export function listItem(head, items, width = 78) {
  const lines = [];
  let line = `- ${head}`;
  items.forEach((item, i) => {
    const piece = i < items.length - 1 ? `${item},` : item;
    if (line.length + 1 + piece.length <= width) line += ` ${piece}`;
    else {
      lines.push(line);
      line = `  ${piece}`;
    }
  });
  lines.push(line);
  return lines.join("\n");
}

/** A Markdown table cell: one line, pipes escaped. */
export function cell(value) {
  return String(value ?? "").replace(/\s+/g, " ").trim().replace(/\|/g, "\\|");
}

/** A fence longer than any run of backticks in the text. */
export function fenceFor(text) {
  const longest = Math.max(0, ...(String(text).match(/`+/g) ?? []).map((run) => run.length));
  return "`".repeat(Math.max(3, longest + 1));
}

function label(component) {
  return `${component.name} ${component.version}${component.kind === "npm" ? " (npm)" : ""}`;
}

function table(header, rows) {
  return [`| ${header.join(" | ")} |`, `| ${header.map(() => "---").join(" | ")} |`, ...rows.map((r) => `| ${r.map(cell).join(" | ")} |`)];
}

/**
 * The notices file's text. model: { productName, version, crates, packages,
 * webviewMode, loaderLicence, cli }, where crates and packages are components
 * ({ kind, name, version, license, repository, texts }) and loaderLicence is
 * the text of WEBVIEW2_LOADER.licenceFile.
 */
export function renderNotices(model) {
  const crates = [...model.crates].sort(compareComponents);
  const packages = [...model.packages].sort(compareComponents);
  const groups = groupTexts([...crates, ...packages]);
  const numbers = new Map();
  groups.forEach((group, index) => {
    for (const { component } of group.users) {
      if (!numbers.has(component)) numbers.set(component, new Set());
      numbers.get(component).add(index + 1);
    }
  });
  const textsOf = (c) => (numbers.has(c) ? [...numbers.get(c)].sort((a, b) => a - b).join(", ") : "none");
  const row = (c) => [c.name, c.version, c.license, c.repository ?? "not given", textsOf(c)];
  const missing = [...crates, ...packages].filter((c) => c.texts.length === 0);
  const setupName = `${model.productName}_${model.version}_x64-setup.exe`;

  const out = [
    "# Third-party notices",
    "",
    wrap(
      `${model.productName} ${model.version} contains open-source software made by others. This file ` +
        "lists it, with the licence and notice texts that its licences ask to go with the program. " +
        "It is written when Tickpane is built (tools/third-party-notices.mjs in the source code); " +
        "do not edit it by hand.",
    ),
    "",
    "Tickpane itself is under the MIT licence: https://github.com/bostan7/tickpane",
    "",
    `- Rust crates compiled into tickpane.exe: ${crates.length}, and the Rust standard library`,
    `- JavaScript packages bundled into its pages: ${packages.length}`,
    `- Licence and notice texts, each given once: ${groups.length}`,
    "",
    "## Rust crates in tickpane.exe",
    "",
    wrap(
      "The licence is the crate's own SPDX expression. Texts are the numbers of its licence and " +
        'notice texts under "Licence and notice texts" below.',
    ),
    "",
    ...table(["Crate", "Version", "Licence", "Repository", "Texts"], crates.map(row)),
    "",
    wrap(RUST_STD_TEXT),
    "",
    "## JavaScript packages in the pages",
    "",
    ...table(["Package", "Version", "Licence", "Repository", "Texts"], packages.map(row)),
    "",
  ];
  if (missing.length > 0) {
    out.push(
      "## Without a licence file",
      "",
      wrap(
        "These hold no licence or notice file in the package that was built. Their licence is " +
          "given by its SPDX id, and its text is in the project's repository.",
      ),
      "",
      ...table(
        ["Name", "Version", "Licence", "Repository"],
        missing.map((c) => [c.kind === "npm" ? `${c.name} (npm)` : c.name, c.version, c.license, c.repository ?? "not given"]),
      ),
      "",
    );
  }
  out.push("## Microsoft Edge WebView2", "", wrap(webviewText(model.webviewMode)), "");
  const loader = webviewLoader(crates, model.loaderLicence);
  if (loader) {
    const fence = fenceFor(loader.licence);
    out.push(wrap(loader.text), "", `${fence}text`, loader.licence, fence, "");
  }
  out.push(
    "## Setup",
    "",
    wrap(installerText(setupName, model.cli)),
    "",
    "## Licence and notice texts",
    "",
  );
  groups.forEach((group, index) => {
    const byFile = new Map();
    for (const { component, file } of group.users) {
      if (!byFile.has(file)) byFile.set(file, []);
      byFile.get(file).push(label(component));
    }
    const fence = fenceFor(group.text);
    out.push(`### Text ${index + 1}`, "");
    for (const file of [...byFile.keys()].sort(compareText)) out.push(listItem(`${file}:`, byFile.get(file)));
    out.push("", `${fence}text`, group.text, fence, "");
  });
  return `${out.join("\n").replace(/\n+$/, "")}\n`;
}

// ---------- privacy ----------

function pathVariants(folder) {
  const trimmed = folder.replace(/[\\/]+$/, "");
  const slashed = trimmed.replace(/\\/g, "/");
  const set = new Set([trimmed, slashed, trimmed.replace(/\//g, "\\"), trimmed.replace(/[\\/]/g, "\\\\")]);
  try {
    set.add(encodeURI(slashed));
  } catch {
    // A lone surrogate: the plain forms are enough.
  }
  return [...set].filter((v) => v.length >= 3);
}

/**
 * The folders that must never appear in the output or in what is printed:
 * [{ label, variants }], longest first. From the environment and the
 * checkout, never from the repo.
 */
export function localRoots(env, checkout = CHECKOUT, p = path.win32) {
  const list = [];
  const add = (label, folder) => {
    if (typeof folder === "string" && folder.trim() !== "" && p.isAbsolute(folder.trim())) {
      list.push({ label, variants: pathVariants(p.resolve(folder.trim())) });
    }
  };
  const home = env.USERPROFILE || env.HOME;
  add("<checkout>", checkout);
  add("<user folder>", home);
  add("<cargo home>", env.CARGO_HOME || (home ? p.join(home, ".cargo") : null));
  add("<rustup home>", env.RUSTUP_HOME || (home ? p.join(home, ".rustup") : null));
  for (const name of ["LOCALAPPDATA", "APPDATA", "TEMP", "TMP"]) add(`<${name}>`, env[name]);
  return list;
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** The labels of the local folders found in a text (case ignored), plus any C:\Users\ style path. */
export function findLocalPaths(text, roots) {
  const found = new Set();
  const lower = String(text).toLowerCase();
  for (const root of roots) {
    if (root.variants.some((v) => lower.includes(v.toLowerCase()))) found.add(root.label);
  }
  if (/\b[A-Za-z]:[\\/]+Users[\\/]/i.test(text)) found.add("a path in a user folder");
  return [...found].sort(compareText);
}

/** A text with the local folders replaced by their labels (for printing errors). */
export function redactLocalPaths(text, roots) {
  const all = roots
    .flatMap((r) => r.variants.map((v) => ({ v, label: r.label })))
    .sort((a, b) => b.v.length - a.v.length);
  let out = String(text);
  for (const { v, label } of all) out = out.replace(new RegExp(escapeRegExp(v), "gi"), label);
  return out.replace(/\b[A-Za-z]:[\\/]+Users[\\/]+[^\\/\s"']+/gi, "<a user folder>");
}

// ---------- files ----------

/** Entries of the notices folder other than the notices file (Setup would install them too). */
export function unexpectedEntries(names) {
  return names.filter((n) => n !== NOTICES_NAME).sort(compareText);
}

/**
 * Writes the file only when its text changed, through a temporary file in
 * tempDir (outside the installed folder) and a rename. Returns true when written.
 */
export function writeIfChanged(file, text, tempDir) {
  mkdirSync(path.dirname(file), { recursive: true });
  try {
    if (readFileSync(file, "utf8") === text) return false;
  } catch {
    // Missing or unreadable: write it.
  }
  mkdirSync(tempDir, { recursive: true });
  const temp = path.join(tempDir, `${path.basename(file)}.${process.pid}.tmp`);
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

// ---------- the run ----------

function runCargo(args, env) {
  const cargo = env.CARGO || "cargo";
  try {
    return execFileSync(cargo, args, {
      cwd: CHECKOUT,
      encoding: "utf8",
      maxBuffer: 256 * 1024 * 1024,
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
    });
  } catch (e) {
    if (e.code === "ENOENT") throw new Error("cargo was not found; put the Rust toolchain's bin folder on PATH");
    const said = String(e.stderr ?? "").trim().split(/\r?\n/).slice(-8).join("\n");
    throw new Error(`cargo ${args[0]} failed (exit ${e.status ?? "?"})${said ? `:\n${said}` : ""}`);
  }
}

function readJson(file, what) {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    throw new Error(`cannot read ${what}`);
  }
}

function main(argv, env) {
  if (argv.length > 0) {
    console.error("usage: node tools/third-party-notices.mjs");
    return 2;
  }
  const roots = localRoots(env, CHECKOUT, path);
  try {
    const metadata = JSON.parse(runCargo(CARGO_ARGS.metadata, env));
    const walked = walkShippedCrates(metadata, TARGET);
    const { kept, left } = narrowToTree(walked, parseCargoTree(runCargo(CARGO_ARGS.tree, env)));
    const crates = kept.map(crateComponent);

    let listText;
    try {
      listText = readFileSync(jsListFile(CHECKOUT), "utf8");
    } catch {
      throw new Error("src-tauri/target/third-party-js.json is missing; run npm run build first (vite.config.ts writes it)");
    }
    const nodeModules = path.join(CHECKOUT, "node_modules");
    const packages = parseJsList(listText).map((name) => npmComponent(name, nodeModules));

    const conf = readJson(path.join(CHECKOUT, "src-tauri", "tauri.conf.json"), "src-tauri/tauri.conf.json");
    let cli = null;
    try {
      const pkg = JSON.parse(readFileSync(path.join(nodeModules, "@tauri-apps", "cli", "package.json"), "utf8"));
      cli = { version: pkg.version, license: npmLicence(pkg) };
    } catch {
      // Not installed: the Setup section names the bundler without a version.
    }
    let loaderLicence = null;
    try {
      loaderLicence = readFileSync(WEBVIEW2_LOADER.licenceFile, "utf8");
    } catch {
      // webviewLoader says so when the crate that needs it ships.
    }
    const rootPkg = metadata.packages.find((p) => metadata.workspace_members.includes(p.id) && p.name === ROOT_PACKAGE);
    const text = renderNotices({
      productName: typeof conf.productName === "string" ? conf.productName : "Tickpane",
      version: conf.version ?? rootPkg?.version ?? "unknown",
      crates,
      packages,
      webviewMode: webviewMode(conf),
      loaderLicence,
      cli,
    });

    const found = findLocalPaths(text, roots);
    if (found.length > 0) throw new Error(`the notices would contain ${found.join(", ")}; nothing was written`);
    mkdirSync(NOTICES_DIR, { recursive: true });
    const extra = unexpectedEntries(readdirSync(NOTICES_DIR));
    if (extra.length > 0) {
      throw new Error(`src-tauri/target/notices also holds ${extra.join(", ")}, which Setup would install; remove it`);
    }
    const written = writeIfChanged(NOTICES_FILE, text, path.dirname(NOTICES_DIR));

    const groups = groupTexts([...crates, ...packages]).length;
    const noFile = [...crates, ...packages].filter((c) => c.texts.length === 0);
    console.log(
      `third-party-notices: ${crates.length} Rust crates, ${packages.length} JavaScript packages, ${groups} distinct licence and notice texts` +
        ` (${left.length} more crates that cargo metadata reaches only through build-time features left out, as cargo tree has them)`,
    );
    console.log(
      noFile.length === 0
        ? "third-party-notices: every crate and package has a licence file"
        : `third-party-notices: ${noFile.length} without a licence file, listed by SPDX id and repository: ${noFile.map(label).join(", ")}`,
    );
    console.log(`third-party-notices: ${written ? "wrote" : "unchanged:"} src-tauri/target/notices/${NOTICES_NAME} (${Buffer.byteLength(text)} bytes)`);
    return 0;
  } catch (e) {
    console.error(`third-party-notices: ${redactLocalPaths(e.message, roots)}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2), process.env);
}
