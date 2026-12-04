/// <reference types="vitest/config" />
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { defineConfig, type Plugin } from "vite";
import { configDefaults } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { jsListFile, jsListText, packagesInBundle } from "./tools/third-party-js.mjs";

/**
 * Notes which npm packages end up in the built pages, by the bundle's module
 * ids, in src-tauri/target/third-party-js.json (names only), for the
 * third-party notices that `tauri build` writes next
 * (tools/third-party-notices.mjs). It only reads the bundle, so the pages are
 * the same with it as without it.
 */
function thirdPartyJsList(): Plugin {
  let root = process.cwd();
  return {
    name: "tickpane-third-party-js",
    apply: "build",
    configResolved(config) {
      root = config.root;
    },
    generateBundle(_options, bundle) {
      const file = jsListFile(root);
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, jsListText(packagesInBundle(bundle)));
    },
  };
}

export default defineConfig({
  plugins: [svelte(), thirdPartyJsList()],
  // Keep Rust compiler output visible when Vite starts under `tauri dev`.
  clearScreen: false,
  server: {
    // tauri.conf.json points devUrl at this port, so fail instead of picking another one.
    port: 1420,
    strictPort: true,
    // .claude/worktrees holds the other checkouts of a parallel wave.
    watch: { ignored: ["**/src-tauri/**", "**/.claude/**"] },
  },
  test: {
    // Only this checkout's tests: a parallel wave's worktrees live under
    // .claude/worktrees, inside the main checkout's folder.
    exclude: [...configDefaults.exclude, ".claude/**"],
  },
  build: {
    // WebView2 is evergreen Chromium; no need to transpile down.
    target: "chrome120",
    // Three pages: the widget, the quick-add popup the hotkey opens, and the settings window.
    rolldownOptions: { input: { widget: "index.html", quickAdd: "quick-add.html", settings: "settings.html" } },
  },
});
