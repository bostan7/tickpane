// Applies the skin in use to a page. A skin is only ever a set of CSS variable
// values: the names must be in src/lib/skin-variables.json and each value must
// have the exact form its kind allows. Anything else is dropped, so a bad file
// or a bad message cannot put other CSS on the page. Only setProperty and
// removeProperty are used: no innerHTML, no <style> built from strings.
import table from "./skin-variables.json";
import { onSkinChanged, skinLook } from "./backend";

type Kind = "color" | "rgb" | "percent" | "px" | "font" | "scheme";

/** The kind of every CSS variable a skin may set. */
const KIND_OF = new Map<string, Kind>();
/** The range of the variables whose kind has one (px), from the same table. */
const RANGE_OF = new Map<string, { min: number; max: number }>();

function walk(node: unknown) {
  if (typeof node !== "object" || node === null) return;
  const entry = node as { vars?: unknown; kind?: unknown; min?: unknown; max?: unknown };
  if (Array.isArray(entry.vars) && typeof entry.kind === "string") {
    for (const name of entry.vars) {
      if (typeof name !== "string") continue;
      KIND_OF.set(name, entry.kind as Kind);
      if (typeof entry.min === "number" && typeof entry.max === "number") RANGE_OF.set(name, { min: entry.min, max: entry.max });
    }
    return;
  }
  for (const child of Object.values(node)) walk(child);
}
walk(table);

/** Every CSS variable a skin can set. */
export const SKIN_VARIABLES: ReadonlySet<string> = new Set(KIND_OF.keys());

const COLOUR = /^#[0-9a-f]{8}$/;
const SOLID = /^(\d{1,3}), (\d{1,3}), (\d{1,3})$/;
const PX = /^\d{1,3}(\.\d)?px$/;
// As skins.rs: 1 to 48 characters, a letter or digit first, no double or trailing space.
const FONT = /^"(?!.* {2})[A-Za-z0-9][A-Za-z0-9 ._-]{0,47}(?<! )"$/;
const SCHEME = /^(dark|light)$/;

/** Whether `value` has the form the variable `name` allows. */
export function isValidSkinValue(name: string, value: unknown): value is string {
  if (typeof value !== "string" || value.length > 64) return false;
  const kind = KIND_OF.get(name);
  switch (kind) {
    case "color":
      return COLOUR.test(value);
    case "rgb": {
      const m = SOLID.exec(value);
      return m !== null && m.slice(1).every((part) => Number(part) <= 255);
    }
    case "px": {
      if (!PX.test(value)) return false;
      const range = RANGE_OF.get(name);
      const number = Number.parseFloat(value);
      return range !== undefined && number >= range.min && number <= range.max;
    }
    case "font":
      return FONT.test(value);
    case "scheme":
      return SCHEME.test(value);
    default:
      return false;
  }
}

const brief = (text: string) => (text.length > 40 ? `${text.slice(0, 40)}…` : text);

/** The pairs of `vars` that are allowed, in order; the others are logged and left out. */
export function previewStyle(vars: Record<string, string> | null | undefined): [string, string][] {
  const out: [string, string][] = [];
  if (typeof vars !== "object" || vars === null) return out;
  for (const [name, value] of Object.entries(vars)) {
    if (!KIND_OF.has(name)) {
      console.warn(`skin: unknown variable skipped: ${brief(String(name))}`);
    } else if (!isValidSkinValue(name, value)) {
      console.warn(`skin: bad value skipped for ${name}: ${brief(String(value))}`);
    } else {
      out.push([name, value]);
    }
  }
  return out;
}

/** What `applySkin` needs of an element. */
export interface SkinRoot {
  style: { setProperty(name: string, value: string): void; removeProperty(name: string): unknown };
}

/**
 * The Default look's value of every skin variable (and of the two font stacks
 * built from `--font-skin`), read from app.css the first time the page has no
 * skin on it. A preview starts from these, so a skin that leaves a key out is
 * previewed with Default's value, not with the skin in use. They come from the
 * app's own stylesheet, so they are not held to the skin forms.
 */
const DEFAULTS = new Map<string, string>();
const FONT_STACKS = ["--font-text", "--font-display"];

/** What the Default look has for `name`, once it has been read. */
export function defaultValue(name: string): string | undefined {
  return DEFAULTS.get(name);
}

function readDefaults(root: SkinRoot) {
  if (DEFAULTS.size > 0 || typeof getComputedStyle !== "function" || typeof Element === "undefined" || !(root instanceof Element)) return;
  const computed = getComputedStyle(root);
  for (const name of [...SKIN_VARIABLES, ...FONT_STACKS]) {
    const value = computed.getPropertyValue(name).trim();
    if (value) DEFAULTS.set(name, value);
  }
}

/** The pairs a preview card sets: Default's values, then the skin's own allowed ones over them. */
export function previewPairs(vars: Record<string, string> | null | undefined): [string, string][] {
  const merged = new Map(DEFAULTS);
  for (const [name, value] of previewStyle(vars)) merged.set(name, value);
  return [...merged];
}

/** Puts the skin's variables on `root`, after taking every skin variable off it first. */
export function applySkin(vars: Record<string, string>, root: SkinRoot = document.documentElement) {
  for (const name of SKIN_VARIABLES) root.style.removeProperty(name);
  readDefaults(root);
  for (const [name, value] of previewStyle(vars)) root.style.setProperty(name, value);
}

/** Applies the skin in use now, then every later change. Never rejects: a failure leaves the Default look. */
export async function startSkin(): Promise<void> {
  try {
    onSkinChanged((look) => applySkin(look.vars)).catch((error) => console.error("could not watch the skin", error));
    applySkin((await skinLook()).vars);
  } catch (error) {
    console.error("could not read the skin", error);
  }
}
