import { describe, expect, it, vi } from "vitest";
import table from "./skin-variables.json";

// backend.ts talks to Tauri, which is not there in node.
vi.mock("./backend", () => ({ skinLook: vi.fn(), onSkinChanged: vi.fn() }));

import { applySkin, previewStyle, SKIN_VARIABLES } from "./skin";

function fakeRoot() {
  const map = new Map<string, string>();
  return {
    map,
    style: {
      setProperty: (name: string, value: string) => void map.set(name, value),
      removeProperty: (name: string) => map.delete(name),
    },
  };
}

describe("applySkin", () => {
  it("applies good values", () => {
    const root = fakeRoot();
    applySkin(
      {
        "--accent": "#7aa2ffff",
        "--solid": "12, 20, 48",
        "--text-size": "12.5px",
        "--font-skin": '"Segoe UI"',
        "--color-scheme": "light",
      },
      root,
    );
    expect(root.map.size).toBe(5);
    expect(root.map.get("--solid")).toBe("12, 20, 48");
  });

  it("refuses unknown names", () => {
    const root = fakeRoot();
    applySkin({ "--evil": "#ffffffff", background: "#ffffffff" }, root);
    expect(root.map.size).toBe(0);
  });

  it("refuses injection and wrong kinds", () => {
    const bad = [
      "#fff; background:url(x)",
      "red",
      "url(x)",
      "expression(1)",
      '"a"; color: red',
      "}",
      "var(--x)",
      "a".repeat(10000),
      "#fff",
      "#ffffff",
    ];
    for (const value of bad) {
      const root = fakeRoot();
      applySkin({ "--accent": value, "--text-size": value, "--font-skin": value, "--solid": value, "--color-scheme": value }, root);
      expect(root.map.size).toBe(0);
    }
    const root = fakeRoot();
    applySkin({ "--text-size": "#112233ff", "--accent": "13px", "--solid": "300, 1, 1", "--font-skin": "Segoe", "--color-scheme": "blue" }, root);
    expect(root.map.size).toBe(0);
  });

  it("removes everything when the Default look is applied", () => {
    const root = fakeRoot();
    applySkin({ "--accent": "#7aa2ffff", "--radius-window": "8px" }, root);
    expect(root.map.size).toBe(2);
    applySkin({}, root);
    expect(root.map.size).toBe(0);
  });

  it("knows every variable in the table", () => {
    const names: string[] = [];
    const walk = (node: unknown) => {
      if (typeof node !== "object" || node === null) return;
      const entry = node as { vars?: string[] };
      if (Array.isArray(entry.vars)) names.push(...entry.vars);
      else Object.values(node).forEach(walk);
    };
    walk(table);
    expect(names.length).toBeGreaterThan(40);
    for (const name of names) expect(SKIN_VARIABLES.has(name)).toBe(true);
  });
});

describe("previewStyle", () => {
  it("keeps only allowed pairs", () => {
    expect(previewStyle({ "--accent": "#00000000", "--x": "#00000000", "--text": "red" })).toEqual([["--accent", "#00000000"]]);
  });
});

describe("previewPairs", () => {
  it("keeps only allowed pairs when no Default values have been read", async () => {
    const { previewPairs } = await import("./skin");
    expect(previewPairs({ "--accent": "#112233ff", "--accent-x": "#112233ff", "--text": "red" })).toEqual([["--accent", "#112233ff"]]);
    expect(previewPairs(null)).toEqual([]);
  });
});

describe("ranges and fonts on the page", () => {
  it("holds px values to the table's range", async () => {
    const { isValidSkinValue } = await import("./skin");
    expect(isValidSkinValue("--text-size", "999px")).toBe(false);
    expect(isValidSkinValue("--text-size", "9.9px")).toBe(false);
    expect(isValidSkinValue("--text-size", "18.1px")).toBe(false);
    expect(isValidSkinValue("--text-size", "10px")).toBe(true);
    expect(isValidSkinValue("--text-size", "18px")).toBe(true);
    expect(isValidSkinValue("--radius-window", "16px")).toBe(true);
    expect(isValidSkinValue("--radius-window", "17px")).toBe(false);
  });

  it("refuses a font with a double or trailing space", async () => {
    const { isValidSkinValue } = await import("./skin");
    expect(isValidSkinValue("--font-skin", '"Segoe UI"')).toBe(true);
    expect(isValidSkinValue("--font-skin", '"Segoe  UI"')).toBe(false);
    expect(isValidSkinValue("--font-skin", '"Segoe UI "')).toBe(false);
  });
});
