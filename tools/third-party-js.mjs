// Which npm packages end up in the built pages, for the third-party notices
// (tools/third-party-notices.mjs). The plugin in vite.config.ts calls these at
// the end of `vite build` (generateBundle) with the bundle it made, and writes
// the list to src-tauri/target/third-party-js.json: package names only,
// sorted, never a path.
//
// The list goes there and not into dist because Tauri embeds every file of
// dist in tickpane.exe, dotfiles too; this way the pages and the program stay
// exactly as they were.

import path from "node:path";

/** Where vite.config.ts writes the list, for the checkout's root folder. */
export function jsListFile(root) {
  return path.join(root, "src-tauri", "target", "third-party-js.json");
}

/**
 * Virtual modules (ids that start with \0) whose code a build tool's own
 * package puts into the pages: Vite's module preload polyfill and preload
 * helper (\0vite/...) and Rolldown's runtime helpers (\0rolldown/...).
 */
const VIRTUAL_MODULE_PACKAGES = Object.freeze([
  ["vite/", "vite"],
  ["rolldown/", "rolldown"],
]);

/** An npm package name: lower or (old packages) upper case, optionally scoped. */
const PACKAGE_NAME = /^(?:@[a-z0-9~-][a-z0-9._~-]*\/)?[a-z0-9~-][a-z0-9._~-]*$/i;

/** True for a valid npm package name (not `.pnpm`, `.vite` or a path). */
export function isPackageName(name) {
  return typeof name === "string" && name.length <= 214 && PACKAGE_NAME.test(name);
}

/**
 * The npm package a bundled module belongs to, or null for the app's own
 * modules and for virtual modules of unknown origin.
 *
 * - Windows or POSIX separators; a query or hash (`?svelte&type=style`) is
 *   dropped, as Vite's own cleanUrl does.
 * - The package is the folder after the LAST node_modules, so a nested copy
 *   (node_modules/a/node_modules/b/x.js) and pnpm's layout
 *   (node_modules/.pnpm/b@1.0.0/node_modules/b/x.js) both give "b".
 * - A scoped package keeps both parts: node_modules/@tauri-apps/api/core.js
 *   gives "@tauri-apps/api".
 */
export function packageNameFromModuleId(id) {
  if (typeof id !== "string" || id === "") return null;
  let rest = id;
  if (rest.startsWith("\0")) {
    rest = rest.slice(1);
    for (const [prefix, name] of VIRTUAL_MODULE_PACKAGES) {
      if (rest.startsWith(prefix)) return name;
    }
  }
  rest = rest.replace(/[?#].*$/s, "").replace(/\\/g, "/");
  const marker = "/node_modules/";
  const at = rest.lastIndexOf(marker);
  let inside;
  if (at !== -1) inside = rest.slice(at + marker.length);
  else if (rest.startsWith("node_modules/")) inside = rest.slice("node_modules/".length);
  else return null;
  const parts = inside.split("/");
  // A package folder and at least one file in it.
  const scoped = parts[0].startsWith("@");
  if (parts.length < (scoped ? 3 : 2)) return null;
  const name = scoped ? `${parts[0]}/${parts[1]}` : parts[0];
  return isPackageName(name) ? name : null;
}

const STYLE_FILE = /\.(css|less|sass|scss|styl|stylus|pcss|postcss|sss)$/i;
const STYLE_QUERY = /[?&]lang\.(css|less|sass|scss|styl|stylus|pcss|postcss|sss)(&|$)/i;

/** True for a style module (its CSS goes to a .css file, its JS is empty). */
export function isStyleModuleId(id) {
  if (typeof id !== "string") return false;
  const query = id.indexOf("?");
  const file = query === -1 ? id : id.slice(0, query);
  return STYLE_FILE.test(file) || (query !== -1 && STYLE_QUERY.test(id.slice(query)));
}

/**
 * True when a module's code is in the output: rendered code left after tree
 * shaking, or a style module (whose CSS is). Without rendering information
 * it counts as shipped.
 */
export function moduleShips(id, rendered) {
  if (!rendered || typeof rendered.renderedLength !== "number") return true;
  return rendered.renderedLength > 0 || isStyleModuleId(id);
}

function compareText(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * The npm packages in a Rollup or Rolldown bundle (what generateBundle gets):
 * every chunk's module ids, those whose code ships, mapped to packages,
 * sorted and without repeats.
 */
export function packagesInBundle(bundle) {
  const names = new Set();
  for (const file of Object.values(bundle ?? {})) {
    if (!file || file.type !== "chunk") continue;
    const ids = Array.isArray(file.moduleIds) ? file.moduleIds : Object.keys(file.modules ?? {});
    for (const id of ids) {
      if (!moduleShips(id, file.modules?.[id])) continue;
      const name = packageNameFromModuleId(id);
      if (name) names.add(name);
    }
  }
  return [...names].sort(compareText);
}

/** The list file's text: {"packages": [...]}, sorted, with a final newline. */
export function jsListText(names) {
  const sorted = [...new Set(names)].sort(compareText);
  return `${JSON.stringify({ packages: sorted }, null, 2)}\n`;
}

/** Reads the list file's text back; throws when it is not such a list. */
export function parseJsList(text) {
  let data;
  try {
    data = JSON.parse(text);
  } catch {
    throw new Error("the list of JavaScript packages is not JSON");
  }
  if (!data || !Array.isArray(data.packages) || !data.packages.every(isPackageName)) {
    throw new Error('the list of JavaScript packages is not {"packages": [names]}');
  }
  return [...new Set(data.packages)].sort(compareText);
}
