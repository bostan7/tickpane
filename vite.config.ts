import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

export default defineConfig({
  plugins: [svelte()],
  // Keep Rust compiler output visible when Vite starts under `tauri dev`.
  clearScreen: false,
  server: {
    // tauri.conf.json points devUrl at this port, so fail instead of picking another one.
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    // WebView2 is evergreen Chromium; no need to transpile down.
    target: "chrome120",
    // Three pages: the widget, the quick-add popup the hotkey opens, and the settings window.
    rolldownOptions: { input: { widget: "index.html", quickAdd: "quick-add.html", settings: "settings.html" } },
  },
});
