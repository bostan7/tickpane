import { describe, expect, it } from "vitest";

// vitest runs in node, but the project has no Node typings: declare the little that is used.
// @ts-expect-error no @types/node in this project
import * as fs from "node:fs";
// @ts-expect-error no @types/node in this project
import * as path from "node:path";
// @ts-expect-error no @types/node in this project
import { fileURLToPath } from "node:url";

const node = { fs, path } as unknown as {
  fs: {
    readFileSync(file: string, encoding: "utf8"): string;
    readdirSync(dir: string): string[];
    statSync(file: string): { isDirectory(): boolean };
  };
  path: { join(...parts: string[]): string; dirname(file: string): string };
};
const here: string = node.path.dirname((fileURLToPath as (url: string) => string)(import.meta.url));
const src = node.path.join(here, "..");
const read = (file: string): string => node.fs.readFileSync(file, "utf8");

function svelteFiles(dir: string): string[] {
  return node.fs.readdirSync(dir).flatMap((name) => {
    const file = node.path.join(dir, name);
    return node.fs.statSync(file).isDirectory() ? svelteFiles(file) : file.endsWith(".svelte") ? [file] : [];
  });
}

const appCss = read(node.path.join(src, "app.css"));
const table = read(node.path.join(here, "skin-variables.json"));

const NAMED = [
  "white", "black", "red", "green", "blue", "yellow", "orange", "purple", "pink", "gray", "grey",
  "silver", "maroon", "olive", "lime", "aqua", "teal", "navy", "fuchsia", "cyan", "magenta",
  "brown", "gold", "coral", "crimson", "indigo", "violet", "tomato", "salmon", "khaki",
];

/** Literal colours found in a piece of source: hex, rgb()/hsl() with numbers, named colours. */
function literalColours(source: string): string[] {
  const text = source.replace(/\/\*[\s\S]*?\*\//g, "").replace(/<!--[\s\S]*?-->/g, "");
  const found: string[] = [];
  for (const m of text.matchAll(/#[0-9a-fA-F]{3,8}\b/g)) {
    // Skip things like "#app" or "#4" ids: a colour is 3, 4, 6 or 8 hex digits.
    if ([4, 5, 7, 9].includes(m[0].length)) found.push(m[0]);
  }
  for (const m of text.matchAll(/\b(?:rgba?|hsla?)\(\s*[0-9.]/g)) found.push(m[0]);
  const named = new RegExp(
    String.raw`(?:color|background(?:-color)?|border(?:-[a-z]+)?|outline(?:-color)?|fill|stroke|box-shadow|text-shadow)\s*[:=][^;{}]*?\b(${NAMED.join("|")})\b`,
    "gi",
  );
  for (const m of text.matchAll(named)) found.push(m[1]);
  return found;
}

/** Splits app.css into the first `:root { … }` block and everything else. */
function splitRoot(css: string): { root: string; rest: string } {
  const start = css.indexOf(":root");
  const open = css.indexOf("{", start);
  let depth = 0;
  for (let i = open; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0) {
      return { root: css.slice(start, i + 1), rest: css.slice(0, start) + css.slice(i + 1) };
    }
  }
  throw new Error("app.css: no closing brace for :root");
}

describe("no literal colours outside :root", () => {
  for (const file of svelteFiles(src)) {
    it(file.slice(src.length + 1), () => {
      expect(literalColours(read(file))).toEqual([]);
    });
  }

  it("app.css outside :root", () => {
    expect(literalColours(splitRoot(appCss).rest)).toEqual([]);
  });

  it("the detector finds what it should", () => {
    expect(literalColours("a { color: #fff; }")).toEqual(["#fff"]);
    expect(literalColours("a { background: rgba(0, 0, 0, 0.2); }")).toHaveLength(1);
    expect(literalColours("a { border: 1px solid white; }")).toEqual(["white"]);
    expect(literalColours("a { background: rgba(var(--solid), 0.9); color: transparent; }")).toEqual([]);
  });
});

describe("skin variables", () => {
  const parsed = JSON.parse(table) as Record<string, Record<string, { vars: string[] }> | { vars: string[] }>;
  const names = new Set<string>();
  for (const section of Object.values(parsed)) {
    const entries = "vars" in section ? [section as { vars: string[] }] : Object.values(section);
    for (const entry of entries) for (const v of entry.vars) names.add(v);
  }
  const css = appCss;
  const { root } = splitRoot(css);

  it("names some variables", () => {
    expect(names.size).toBeGreaterThan(30);
  });

  for (const name of names) {
    if (name === "--font-skin") continue;
    it(`${name} is defined in :root`, () => {
      expect(root).toMatch(new RegExp(String.raw`${name}\s*:`));
    });
  }

  it("--font-skin is used and not defined", () => {
    expect(css).toMatch(/var\(--font-skin,/);
    expect(css).not.toMatch(/--font-skin\s*:/);
  });
});
