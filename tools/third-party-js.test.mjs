import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  isPackageName,
  isStyleModuleId,
  jsListFile,
  jsListText,
  moduleShips,
  packageNameFromModuleId,
  packagesInBundle,
  parseJsList,
} from "./third-party-js.mjs";

// Made-up module ids and bundles only: no real folder appears here.

describe("packageNameFromModuleId", () => {
  it("takes the package after node_modules, with Windows or POSIX separators", () => {
    expect(packageNameFromModuleId("D:\\Work\\app\\node_modules\\svelte\\src\\index-client.js")).toBe("svelte");
    expect(packageNameFromModuleId("D:/Work/my app/node_modules/svelte/src/internal/client/runtime.js")).toBe("svelte");
    expect(packageNameFromModuleId("/home/dev/app/node_modules/esm-env/index.js")).toBe("esm-env");
    expect(packageNameFromModuleId("node_modules/clsx/dist/clsx.mjs")).toBe("clsx");
  });
  it("keeps both parts of a scoped package", () => {
    expect(packageNameFromModuleId("C:/app/node_modules/@tauri-apps/api/core.js")).toBe("@tauri-apps/api");
    expect(packageNameFromModuleId("C:\\app\\node_modules\\@tauri-apps\\api\\external\\tslib\\tslib.es6.js")).toBe("@tauri-apps/api");
  });
  it("takes the innermost package of a nested copy and of pnpm's layout", () => {
    expect(packageNameFromModuleId("/app/node_modules/a/node_modules/b/lib/x.js")).toBe("b");
    expect(packageNameFromModuleId("/app/node_modules/.pnpm/svelte@5.0.0/node_modules/svelte/src/index.js")).toBe("svelte");
    expect(packageNameFromModuleId("/app/node_modules/.pnpm/@scope+pkg@1.0.0/node_modules/@scope/pkg/x.js")).toBe("@scope/pkg");
  });
  it("drops a query or hash", () => {
    expect(packageNameFromModuleId("/app/node_modules/some-ui/Button.svelte?svelte&type=style&lang.css")).toBe("some-ui");
    expect(packageNameFromModuleId("/app/node_modules/font-pkg/font.woff2?url")).toBe("font-pkg");
  });
  it("gives the build tool for its own virtual helper modules", () => {
    expect(packageNameFromModuleId("\0vite/modulepreload-polyfill.js")).toBe("vite");
    expect(packageNameFromModuleId("\0vite/preload-helper.js")).toBe("vite");
    expect(packageNameFromModuleId("\0rolldown/runtime.js")).toBe("rolldown");
  });
  it("gives null for the app's own modules, unknown virtual modules and non-packages", () => {
    expect(packageNameFromModuleId("D:/Work/app/src/App.svelte")).toBeNull();
    expect(packageNameFromModuleId("D:/Work/app/index.html")).toBeNull();
    expect(packageNameFromModuleId("\0commonjsHelpers.js")).toBeNull();
    expect(packageNameFromModuleId("/app/node_modules/.vite/deps/svelte.js")).toBeNull();
    expect(packageNameFromModuleId("/app/node_modules/@scope/only-a-scope")).toBeNull();
    expect(packageNameFromModuleId("/app/node_modules/lonely")).toBeNull();
    expect(packageNameFromModuleId("")).toBeNull();
    expect(packageNameFromModuleId(undefined)).toBeNull();
  });
  it("accepts the upper-case names of old packages", () => {
    expect(packageNameFromModuleId("/app/node_modules/JSONStream/index.js")).toBe("JSONStream");
  });
});

describe("isPackageName", () => {
  it("accepts npm names and refuses paths and dot folders", () => {
    for (const ok of ["svelte", "@tauri-apps/api", "esm-env", "lodash.merge", "JSONStream"]) expect(isPackageName(ok)).toBe(true);
    for (const bad of [".pnpm", ".vite", "_private", "a/b", "@scope", "C:\\x", "../x", "", "a b", 42]) expect(isPackageName(bad)).toBe(false);
  });
});

describe("isStyleModuleId and moduleShips", () => {
  it("knows style modules by extension or by Svelte's style query", () => {
    expect(isStyleModuleId("/app/node_modules/pkg/theme.css")).toBe(true);
    expect(isStyleModuleId("/app/node_modules/pkg/theme.scss?inline")).toBe(true);
    expect(isStyleModuleId("/app/node_modules/ui/Button.svelte?svelte&type=style&lang.css")).toBe(true);
    expect(isStyleModuleId("/app/node_modules/pkg/index.js")).toBe(false);
    expect(isStyleModuleId("/app/node_modules/pkg/css.js")).toBe(false);
  });
  it("counts rendered code, style modules, and modules without rendering information", () => {
    expect(moduleShips("/a/node_modules/x/i.js", { renderedLength: 120 })).toBe(true);
    expect(moduleShips("/a/node_modules/x/i.js", { renderedLength: 0 })).toBe(false);
    expect(moduleShips("/a/node_modules/x/s.css", { renderedLength: 0 })).toBe(true);
    expect(moduleShips("/a/node_modules/x/i.js", undefined)).toBe(true);
  });
});

describe("packagesInBundle", () => {
  it("lists the packages whose code is in the chunks, sorted, once each", () => {
    const bundle = {
      "assets/widget.js": {
        type: "chunk",
        moduleIds: [
          "D:/app/index.html",
          "D:/app/src/App.svelte",
          "D:/app/node_modules/svelte/src/internal/client/runtime.js",
          "D:/app/node_modules/svelte/src/store/utils.js",
          "D:/app/node_modules/tree-shaken-away/index.js",
          "\0vite/modulepreload-polyfill.js",
        ],
        modules: {
          "D:/app/index.html": { renderedLength: 0 },
          "D:/app/src/App.svelte": { renderedLength: 900 },
          "D:/app/node_modules/svelte/src/internal/client/runtime.js": { renderedLength: 12000 },
          "D:/app/node_modules/svelte/src/store/utils.js": { renderedLength: 0 },
          "D:/app/node_modules/tree-shaken-away/index.js": { renderedLength: 0 },
          "\0vite/modulepreload-polyfill.js": { renderedLength: 1185 },
        },
      },
      "assets/settings.js": {
        type: "chunk",
        moduleIds: ["D:/app/node_modules/@tauri-apps/api/core.js", "D:/app/node_modules/svelte/src/index-client.js"],
        modules: {
          "D:/app/node_modules/@tauri-apps/api/core.js": { renderedLength: 3252 },
          "D:/app/node_modules/svelte/src/index-client.js": { renderedLength: 1110 },
        },
      },
      "assets/widget.css": { type: "asset", fileName: "assets/widget.css", source: "body{}" },
    };
    expect(packagesInBundle(bundle)).toEqual(["@tauri-apps/api", "svelte", "vite"]);
  });
  it("falls back to the modules' keys when a chunk has no moduleIds", () => {
    const bundle = { "a.js": { type: "chunk", modules: { "/app/node_modules/x/i.js": { renderedLength: 5 } } } };
    expect(packagesInBundle(bundle)).toEqual(["x"]);
    expect(packagesInBundle({})).toEqual([]);
  });
});

describe("the list file", () => {
  it("is written sorted, without repeats, and read back", () => {
    const text = jsListText(["svelte", "@tauri-apps/api", "svelte", "vite"]);
    expect(text).toBe('{\n  "packages": [\n    "@tauri-apps/api",\n    "svelte",\n    "vite"\n  ]\n}\n');
    expect(parseJsList(text)).toEqual(["@tauri-apps/api", "svelte", "vite"]);
  });
  it("refuses what is not a list of package names", () => {
    expect(() => parseJsList("not json")).toThrow(/not JSON/);
    expect(() => parseJsList('["svelte"]')).toThrow(/packages/);
    expect(() => parseJsList('{"packages": ["C:\\\\Users\\\\x\\\\node_modules\\\\svelte"]}')).toThrow(/packages/);
  });
  it("lives in src-tauri/target, outside dist (which Tauri embeds whole)", () => {
    const root = path.resolve("/checkout");
    expect(path.relative(root, jsListFile(root)).split(path.sep)).toEqual(["src-tauri", "target", "third-party-js.json"]);
  });
});
