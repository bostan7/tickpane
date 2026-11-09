# Tickpane

A small to-do widget that lives on the Windows desktop, behind your windows, and
shows the tasks you keep in Todoist.

> Tickpane is an independent project. It is not affiliated with, endorsed by, or
> sponsored by Doist, the makers of Todoist.

## Status

Milestone 1 of 6. The widget window, desktop pinning and the tray menu work.
Task syncing arrives in milestone 2, so the widget shows a placeholder for now.

## Run from source

Requirements: Windows 11, Node 20 or newer, Rust (stable, MSVC toolchain), the
Microsoft C++ Build Tools and the WebView2 runtime.

```
npm install
npm run tauri dev
```

To build the executable without an installer:

```
npm run tauri build -- --no-bundle
```

The result is `src-tauri/target/release/tickpane.exe`.

## How the desktop pinning works

The widget is an ordinary top-level window that is kept immediately above the
window that hosts the desktop icons. That window is normally at the very bottom
of the window stack, so the widget sits behind everything. When you press Win+D,
Windows raises the desktop above your other windows and the widget follows it,
so it stays visible.

If no Explorer desktop is found, the widget falls back to a plain
always-on-bottom window and the tray menu says so.

Two environment variables exist for troubleshooting:

- `TICKPANE_PIN=off` runs the widget as a normal window with no pinning.
- `TICKPANE_BACKDROP=acrylic|blur|system|none` picks the blur technique.

## License

MIT. See [LICENSE](LICENSE).
