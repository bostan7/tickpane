#!/usr/bin/env node
// Builds Tickpane's website into a folder, ready for GitHub Pages:
//
//   node tools/build-site.mjs --out <folder> [--offline]
//
// The pages are in site/. This copies them, adds the pictures the site shares
// with the README (so the repo keeps one copy of each), and puts PRIVACY.md
// into privacy.html, so the policy has one source. GitHub's Markdown API turns
// that text into HTML, the way github.com shows it. --offline skips the call
// and keeps the page's short stand-in text, for a look at the site without a
// network.
//
// Then the result is checked: every file a page names is in the site, the
// sitemap lists real pages, and no page loads anything from another site.
//
// The out folder is emptied first, but only when an earlier run of this script
// made it (a run leaves a marker file there). Any other folder with files in
// it is refused, and so is a folder inside site/ or one that holds the repo.
//
// GITHUB_TOKEN, when set (GitHub Actions sets it, for the higher request
// limit), goes to api.github.com as the Authorization header and nowhere
// else. It is never printed.

import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const REPO = "bostan7/tickpane";
export const SITE_URL = "https://bostan7.github.io/tickpane/";
/** Pictures the site shares with the README: [path in the repo, path in the site]. */
export const SHARED = [
  ["docs/brand/social-preview.png", "social-preview.png"],
  ["docs/screenshots/widget.png", "shots/widget.png"],
  ["docs/gifs/open-task.gif", "shots/open-task.gif"],
  ["docs/gifs/done-today.gif", "shots/done-today.gif"],
  ["docs/gifs/skins.gif", "shots/skins.gif"],
];
/** The empty file a run leaves in its out folder, so a later run may empty it. */
export const MARKER = ".tickpane-site";

const MARKDOWN_API = "https://api.github.com/markdown";
const START = "<!-- privacy:start -->";
const END = "<!-- privacy:end -->";

export function parseArgs(argv) {
  const opts = { offline: false };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--offline") {
      opts.offline = true;
    } else if (argv[i] === "--out") {
      const v = argv[++i];
      if (v === undefined || v === "" || v.startsWith("--")) return { error: "--out needs a folder" };
      opts.out = v;
    } else {
      return { error: `unknown argument ${argv[i]}` };
    }
  }
  if (opts.out === undefined) return { error: "--out is required" };
  return opts;
}

/**
 * GitHub's Markdown API wraps every heading in a <div> with a link icon beside
 * it, and starts each id with "user-content-". This site shows no such icon,
 * and its empty link would be a tab stop nobody can see. So the heading takes
 * the id and the wrapper goes. If GitHub ever writes its headings another way,
 * this throws an Error with a sentence: better a build that stops than a page
 * that quietly gets the icons back.
 */
export function plainHeadings(html) {
  const plain = html
    .replace(
      /<div class="markdown-heading"[^>]*>\s*<h([1-6])[^>]*>([\s\S]*?)<\/h\1>\s*<a id="user-content-([^"]+)"[^>]*>[\s\S]*?<\/a>\s*<\/div>/g,
      (_all, level, text, id) => `<h${level} id="${id}">${text}</h${level}>`,
    )
    // Footnotes link to each other by these ids, so their links lose the prefix too.
    .replace(/\b(id="|href="#)user-content-/g, "$1");
  for (const [, names] of plain.matchAll(/\bclass="([^"]*)"/g)) {
    if (names.split(/\s+/).some((name) => name === "markdown-heading" || name === "anchor")) {
      throw new Error("GitHub's Markdown API writes its headings in a way this script does not know (see plainHeadings)");
    }
  }
  return plain;
}

/**
 * PRIVACY.md links to other files of the repository by their path. On the
 * website those paths lead nowhere, so they become links to the file on
 * GitHub. Links within the page (#...), https links and mailto links stay.
 * Anything else throws an Error with a sentence, so a mistake shows when the
 * site is built and not on the site.
 */
export function absoluteLinks(html, repo = REPO) {
  return html.replace(/\bhref="([^"]*)"/g, (all, href) => {
    if (href === "" || href.startsWith("#") || /^(?:https:\/\/|mailto:)/i.test(href)) return all;
    if (isRemote(href)) throw new Error(`the link ${href} is neither https nor a file of the repository`);
    const cut = href.search(/[?#]/);
    const file = (cut < 0 ? href : href.slice(0, cut)).replace(/^\.?\//, "");
    if (file.split("/").includes("..")) throw new Error(`the link ${href} leaves the repository`);
    return `href="https://github.com/${repo}/blob/main/${file}${cut < 0 ? "" : href.slice(cut)}"`;
  });
}

/** Puts the rendered policy into privacy.html, between its two marker comments. */
export function privacyPage(shell, body) {
  const start = shell.indexOf(START);
  const end = shell.indexOf(END);
  if (start < 0 || end < start) throw new Error("privacy.html has lost its privacy:start and privacy:end comments");
  if (!/<h1[\s>]/.test(body)) throw new Error("the rendered PRIVACY.md has no main heading");
  return `${shell.slice(0, start + START.length)}\n${body.trim()}\n    ${shell.slice(end)}`;
}

function isRemote(url) {
  return /^[a-z][a-z0-9+.-]*:/i.test(url) || url.startsWith("//");
}

/** The tags of a page with their attributes, without comments and script text. */
function tags(html) {
  const text = html.replace(/<!--[\s\S]*?-->/g, "").replace(/(<script\b[^>]*>)[\s\S]*?<\/script>/gi, "$1");
  const found = [];
  for (const tag of text.matchAll(/<([a-zA-Z][a-zA-Z0-9]*)\b((?:[^>"']|"[^"]*"|'[^']*')*)>/g)) {
    const attrs = {};
    // A value may stand in double quotes, in single quotes or in none.
    for (const attr of tag[2].matchAll(/([a-zA-Z_:][-a-zA-Z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/g)) {
      attrs[attr[1].toLowerCase()] = attr[2] ?? attr[3] ?? attr[4];
    }
    found.push({ name: tag[1].toLowerCase(), attrs });
  }
  return found;
}

/** What a tag makes the browser fetch (loads) and what it only points at (links). */
function urlsOf({ name, attrs }) {
  const loads = [];
  const links = [];
  for (const key of ["src", "poster"]) if (attrs[key] !== undefined) loads.push(attrs[key]);
  if (name === "object" && attrs.data !== undefined) loads.push(attrs.data);
  for (const part of (attrs.srcset ?? "").split(",")) {
    const url = part.trim().split(/\s+/)[0];
    if (url) loads.push(url);
  }
  if (attrs.href !== undefined) {
    const fetched = name === "link" && !/\b(?:canonical|alternate)\b/i.test(attrs.rel ?? "");
    (fetched ? loads : links).push(attrs.href);
  }
  return { loads, links };
}

/**
 * Everything a page would fetch from somewhere other than the site itself:
 * scripts, styles, pictures, clips, frames. The site promises to load nothing
 * from elsewhere, and its Content-Security-Policy would block it anyway.
 */
export function remoteLoads(html) {
  const found = [];
  for (const tag of tags(html)) found.push(...urlsOf(tag).loads.filter(isRemote));
  return found;
}

/**
 * The files of the site a page names, as { ref, file }: `ref` is what the page
 * says, `file` the path from the site's top folder, or null when the address
 * leads outside the site. `page` is the page's own path in the site, and
 * `base` the path the site is served under.
 */
export function localRefs(html, page = "index.html", base = new URL(SITE_URL).pathname) {
  const refs = [];
  const seen = new Set();
  for (const tag of tags(html)) {
    const { loads, links } = urlsOf(tag);
    for (const ref of [...loads, ...links]) {
      if (ref === "" || ref.startsWith("#") || isRemote(ref) || seen.has(ref)) continue;
      seen.add(ref);
      refs.push({ ref, file: fileOf(ref, page, base) });
    }
  }
  return refs;
}

function fileOf(ref, page, base) {
  let file = ref.replace(/[?#].*$/, "");
  if (file.startsWith("/")) {
    if (!file.startsWith(base)) return null;
    file = file.slice(base.length);
  } else {
    file = path.posix.join(path.posix.dirname(page), file);
  }
  if (file === "" || file === "." || file.endsWith("/")) file = path.posix.join(file, "index.html");
  file = path.posix.normalize(file);
  return file.startsWith("..") ? null : file;
}

/** Every file in a folder, as paths with forward slashes, without the marker. */
function listFiles(folder, prefix = "") {
  const found = [];
  for (const entry of readdirSync(path.join(folder, prefix), { withFileTypes: true })) {
    const name = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) found.push(...listFiles(folder, name));
    else if (name !== MARKER) found.push(name);
  }
  return found.sort();
}

/**
 * Checks a built site and returns its problems as sentences (none when it is
 * fine). Names are compared exactly: GitHub Pages tells Shots/a.png from
 * shots/a.png, though Windows does not.
 */
export function check(folder) {
  const problems = [];
  const files = listFiles(folder);
  for (const page of files.filter((file) => file.endsWith(".html"))) {
    const html = readFileSync(path.join(folder, page), "utf8");
    for (const url of remoteLoads(html)) problems.push(`${page} loads ${url}, which is not part of the site`);
    for (const { ref, file } of localRefs(html, page)) {
      if (file === null) problems.push(`${page} names ${ref}, which is outside the site`);
      else if (!files.includes(file)) problems.push(`${page} names ${ref}, which is not in the site`);
    }
  }
  if (files.includes("sitemap.xml")) {
    const xml = readFileSync(path.join(folder, "sitemap.xml"), "utf8");
    for (const [, url] of xml.matchAll(/<loc>\s*([^<\s]+)\s*<\/loc>/g)) {
      const rest = url.startsWith(SITE_URL) ? url.slice(SITE_URL.length) : null;
      const file = rest === null ? null : rest === "" || rest.endsWith("/") ? `${rest}index.html` : rest;
      if (file === null || !files.includes(file)) problems.push(`sitemap.xml lists ${url}, which is not a page of the site`);
    }
  }
  return problems;
}

/**
 * Asks GitHub's Markdown API for the HTML of a Markdown text. Each request is
 * given up after `timeoutMs`. When there is no answer, or the answer is a
 * server error (5xx), it asks once more after `pauseMs`; a refusal (such as
 * 403 for too many requests) would be the same again, so that is final. The
 * token, if any, is only ever put in the Authorization header. Errors say what
 * happened without it.
 */
export async function renderMarkdown(text, { token, fetchImpl = globalThis.fetch, timeoutMs = 30000, pauseMs = 2000 } = {}) {
  const headers = { Accept: "application/vnd.github+json", "Content-Type": "application/json" };
  if (token) headers.Authorization = `Bearer ${token}`;
  const body = JSON.stringify({ text, mode: "markdown" });
  let problem = "could not be reached";
  for (let attempt = 1; attempt <= 2; attempt++) {
    if (attempt > 1) await new Promise((resolve) => setTimeout(resolve, pauseMs));
    try {
      const answer = await fetchImpl(MARKDOWN_API, { method: "POST", headers, body, signal: AbortSignal.timeout(timeoutMs) });
      if (answer.ok) return await answer.text();
      problem = `answered ${answer.status}`;
      if (answer.status < 500) break;
    } catch {
      problem = "could not be reached";
    }
  }
  throw new Error(`GitHub's Markdown API ${problem} (--offline builds without it)`);
}

function inside(child, parent) {
  const rel = path.relative(parent, child);
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel));
}

/**
 * Builds the site from the repository at `root` into `out` and checks it.
 * Returns { files, bytes }. Throws an Error with a sentence when the folder is
 * refused, the policy cannot be rendered, or the check finds a problem.
 */
export async function build({ root, out, offline = false, token, fetchImpl = globalThis.fetch, log = () => {} }) {
  const site = path.join(root, "site");
  const target = path.resolve(out);
  if (inside(target, site)) throw new Error("the out folder cannot be site/ or a folder inside it");
  if (inside(root, target)) throw new Error("the out folder cannot be the repository's folder or one that holds it");

  if (existsSync(target)) {
    if (!statSync(target).isDirectory()) throw new Error(`${path.basename(target)} is not a folder`);
    const names = readdirSync(target);
    if (names.length > 0 && !names.includes(MARKER)) {
      throw new Error(`${path.basename(target)} holds files this script did not put there; give it an empty or a new folder`);
    }
    for (const name of names) rmSync(path.join(target, name), { recursive: true, force: true });
  }
  mkdirSync(target, { recursive: true });
  writeFileSync(path.join(target, MARKER), "");

  cpSync(site, target, { recursive: true });
  for (const [from, to] of SHARED) {
    mkdirSync(path.dirname(path.join(target, to)), { recursive: true });
    cpSync(path.join(root, from), path.join(target, to));
  }

  if (offline) {
    log("privacy.html keeps its stand-in text (--offline)");
  } else {
    const page = path.join(target, "privacy.html");
    const rendered = await renderMarkdown(readFileSync(path.join(root, "PRIVACY.md"), "utf8"), { token, fetchImpl });
    writeFileSync(page, privacyPage(readFileSync(page, "utf8"), absoluteLinks(plainHeadings(rendered))), "utf8");
  }

  const problems = check(target);
  if (problems.length > 0) throw new Error(`the built site has ${problems.length === 1 ? "a problem" : `${problems.length} problems`}:\n  ${problems.join("\n  ")}`);

  const files = listFiles(target);
  return { files: files.length, bytes: files.reduce((sum, file) => sum + statSync(path.join(target, file)).size, 0) };
}

async function main(argv, env = process.env) {
  const opts = parseArgs(argv);
  if (opts.error) {
    console.error(`build-site: ${opts.error}`);
    console.error("usage: node tools/build-site.mjs --out <folder> [--offline]");
    return 2;
  }
  try {
    const done = await build({
      root: path.resolve(path.dirname(fileURLToPath(import.meta.url)), ".."),
      out: opts.out,
      offline: opts.offline,
      token: env.GITHUB_TOKEN,
      log: (line) => console.log(`build-site: ${line}`),
    });
    console.log(`build-site: wrote ${done.files} files (${(done.bytes / 1048576).toFixed(1)} MB) to ${path.basename(path.resolve(opts.out))}`);
    return 0;
  } catch (e) {
    // A file system error names the whole path in its message: say the file only.
    console.error(`build-site: ${e.code && e.path ? `${e.code === "ENOENT" ? "cannot read" : e.code} ${path.basename(e.path)}` : e.message}`);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = await main(process.argv.slice(2));
}
