# Building, testing and how it works

[← Back to the README](../README.md)

## Building from source

Requirements: Windows 11, Node 20 or newer, Rust (stable, MSVC toolchain), the
Microsoft C++ Build Tools and the WebView2 runtime. Tauri is held at 2.11 (the
`tauri` crate and the npm packages `@tauri-apps/api` and `@tauri-apps/cli`
together).

```
npm install
npm run tauri dev
```

To build the installer:

```
npm run tauri build
```

It ends with `src-tauri/target/release/bundle/nsis/Tickpane_0.19.0_x64-setup.exe`,
and the program on its own at `src-tauri/target/release/tickpane.exe`. The
first time, the Tauri CLI downloads NSIS and its `nsis_tauri_utils` plugin into
`%LOCALAPPDATA%\tauri\NSIS`. To build only the program, without the installer:

```
npm run tauri build -- --no-bundle
```

The version number is in three files that move together: `package.json`,
`src-tauri/Cargo.toml` (shown in the settings screen) and
`src-tauri/tauri.conf.json` (used by Setup to tell an update from a
reinstall), and in the root entries of the two lock files.

### The installer

Setup is the NSIS installer that Tauri's bundler makes from its own template
(`bundle.windows.nsis` in `src-tauri/tauri.conf.json`: per-user, with the
app's icon). `src-tauri/installer/hooks.nsh` adds Tickpane's parts: the start
with Windows box on the first page, the unticked desktop shortcut, closing a
running Tickpane with `--quit` before installing or uninstalling, and on
uninstall removing the startup entry, its note, the folder note and, when
asked, the token through `--remove-token`. The file explains each part. A test
in `src-tauri/src/autostart.rs` checks that it writes the startup entry the
app reads, and one in `src-tauri/src/main.rs` that it calls the program and
the switches by their right names.

The identifier `com.bostan7.tickpane` in `tauri.conf.json` names the folders
with the settings and tasks; changing it would leave every installed copy's
data behind. It is also the app ID (AppUserModelID) that Tauri's template puts
on the Start menu shortcut, and the one Tickpane shows its notifications under
(`src-tauri/src/toasts.rs`), which is how Windows names them "Tickpane" with
its icon.

### Testing

`npm test` (view, date and edit rules, the subtasks of an opened task, how a
description is shown, what the keys do in the list, the hotkey fields, the
appearance settings, the reminders' schedule and what counts as done today),
`npm run check` (types) and `cargo test` in `src-tauri` (parsing, commands,
snapshot, settings and the unreadable-file handling, both hotkeys, which
addresses may be opened and how, the startup entry and what the installer
writes, window placement, the tray menu and tooltip, when a reminder shows or
is named with what was missed, the notifications' text, the list of completed
tasks and how a completion is taken back).

The `tools` folder holds what is needed to try Tickpane without a Todoist
account and without touching the copy you use. Each file explains its use at
the top.

- `mock-todoist.mjs` is a stand-in for the Todoist API, to which a debug build
  started with `TICKPANE_API_BASE` talks. Such a run keeps to itself: its token
  is the Credential Manager entry "Tickpane (mock API): Todoist API token", its
  startup entry is called "Tickpane (mock API)", and its settings and cache are
  in a `mock` folder inside the two folders named above. Its tasks are made
  for trying odd cases; started with `demo` after the port, it serves
  ordinary-looking ones instead. It keeps a history of completed tasks and
  answers the completed-tasks list; control addresses add a task due in a few
  seconds (for a reminder), complete or move one "elsewhere", and make the
  completed-tasks list refuse (as a plan limit might) or fail. A debug build
  shows its notifications under the installed Tickpane's name, marked
  "[Test]" and without sound.
- `mock-notion.mjs` is a stand-in for the Notion API, to which a debug build
  started with `TICKPANE_NOTION_API_BASE` talks. It has four databases (tasks
  with a checkbox, a status board, projects and a notes database with no date),
  and control addresses to edit, trash or unshare pages and to break a
  property, so the Notion mapping and its messages can be tried. It has its own
  token and its own settings folder, as the Todoist stand-in does.
- `mock-google.mjs` is a stand-in for Google's sign-in, Google Tasks and Google
  Calendar, all three in one file. Start it with `node tools/mock-google.mjs
  8789`; a debug build started with `TICKPANE_GOOGLE_API_BASE` (pointing at
  `http://127.0.0.1:8789`) talks to it. It has its own client ID and secret for
  the sign-in, which it answers with a redirect to the loopback address, so no
  browser opens and no real Google page is shown. Its tasks and calendars are
  made for trying the cases above, such as an expired sign-in, a refused
  permission and events that are declined or cancelled. Its own credential entries and
  settings folder are separate from the real ones, as the other stand-ins' are.
  It also takes Calendar writes (add, change and delete an event, with
  `sendUpdates` checked and logged, and the 403 for a calendar that is not
  owned or a token without the `calendar.events.owned` scope). `/control/writes`
  lists the writes it received (`?clear=1` empties the list), and the sign-in
  mode `calendar-read-only` grants everything asked for except that scope, so
  the read-only case can be tried.
- `mock-google-check.mjs` tests the Google stand-in itself.
- `mock-microsoft.mjs` is a stand-in for Microsoft's sign-in, Microsoft To Do
  and Outlook Calendar (Microsoft Graph), all in one file. Start it with `node
  tools/mock-microsoft.mjs 8790`; a debug build started with
  `TICKPANE_MICROSOFT_API_BASE` (pointing at `http://127.0.0.1:8790`) talks to
  it. It has its own app registration ID (no secret, as for a real public
  client), and answers the sign-in with a redirect to `http://localhost:<port>`,
  so no browser opens and no real Microsoft page is shown. Its lists, tasks,
  steps, calendars and events are made for trying the cases above, such as
  paging, a sign-in that Microsoft ends, a refused permission, and events
  that are declined or cancelled.
- `mock-microsoft-check.mjs` tests the Microsoft stand-in itself.
- All four stand-ins have two controls for the offline queue:
  `/control/offline?on=1` makes every request fail as if the network were down
  (`on=0` ends it), and `/control/fail?mode=lost` (Google: `api=tasks&mode=lost`)
  makes the next adds be applied but their answer be lost, so the
  "may have arrived" path can be tried. The Todoist stand-in also records the
  `X-Request-Id` header that a quick add now carries.
- A debug build that talks to a stand-in needs all four addresses, `TICKPANE_API_BASE`,
  `TICKPANE_NOTION_API_BASE`, `TICKPANE_GOOGLE_API_BASE` and
  `TICKPANE_MICROSOFT_API_BASE`. With only some of
  them, the sources without a stand-in refuse every request.
- `rig.ps1` starts and stops a whole test setup for this checkout: `start`
  (with `-Build` to build first, `-Demo` for the demo tasks, `-NoCopy` for the
  stand-ins only) picks free ports, starts the four stand-ins and this
  checkout's debug build wired to them, and writes `.tickpane-test\rig.json`;
  `status`, `env` (the port and address lines for your own shell), `identity`
  (the test identity, below), `build`, and `stop` (`-Clean` also removes the
  identity's mock entries and folders).
- `screenshots.ps1` takes the pictures in the README and these docs, from a debug build
  talking to the stand-in's demo tasks. Since the glass is Windows' blur of
  what lies behind it, the windows are photographed on screen, in front of a
  plain backdrop the script puts up on every monitor for about a minute; it
  checks that no other program's window lies over a picture. The reminder is
  a real notification, shown with a release build's look
  (`TICKPANE_PLAIN_TOASTS=1`, debug builds only), found by what changed in the
  corner of the screen, and taken away afterwards. A running Tickpane has to
  be closed first (`-CloseRunningCopy` does it).
- `gifs.ps1` records the README's animated pictures, `docs/gifs/*.gif`, the
  same way: a debug build against the four stand-ins' demo data, in front of
  the plain backdrop, every action sent through the DevTools port, with a drawn
  pointer in the widget and no real key or mouse input. `-Only hero,skins`
  records some of them; `-Exe` uses a debug build from another target folder.
  It needs ffmpeg.
- `cdp.mjs` drives the pages (widget, quick-add box, settings window) through
  the DevTools port.
- `widget-tests.ps1` drives the widget through UI Automation and can play a
  Windows shutdown; `hotkey-tests.ps1` presses the quick add hotkey with real
  key input; `peek-tests.ps1` tries each way into and out of a peek;
  `verify-pinning.ps1` shows where the widget is in the window stack.
- `installer-tests.ps1` tests Setup with a test build of it, made from
  `tools/installer-test`: called "Tickpane Installer Test", with its own
  identifier, program file and startup entry ("Tickpane (mock API)"), and the
  stand-ins' addresses built into its program (`TICKPANE_BUILT_IN_API_BASE`,
  `TICKPANE_BUILT_IN_NOTION_API_BASE`, `TICKPANE_BUILT_IN_GOOGLE_API_BASE` and
  `TICKPANE_BUILT_IN_MICROSOFT_API_BASE`, which only debug builds read), so a copy it installs uses the stand-ins
  however it is started. `-Build` makes two versions (0.19.0 and 0.19.1); without
  switches it installs into a folder of its own over a copy run from another
  folder, starts the installed copy as Windows would at sign-in, updates it
  without being told the folder, tries the startup entry in each state and
  uninstalls; `-Gui` also clicks through the pages, found with UI Automation. It checks first that it cannot reach the real Tickpane, and
  afterwards that the real entries are as they were, and removes what it made
  (`-Cleanup` does only that).

### Testing the Markdown notes source

Never test it on real notes: Tickpane writes to the notes you point it at.
Everything is tested on generated vaults inside the checkout's git-ignored
`.tickpane-test\` folder.

- `node tools/make-test-vault.mjs basic odd recurring huge --pristine` makes the
  fixture vaults in `.tickpane-test\vaults`: `basic` (an Obsidian-like vault with
  every field, headings, subtasks and folders that must stay invisible), `odd`
  (CRLF, a byte order mark, no final newline, a very long line, files that are
  not UTF-8, a read-only file, a junction out of the vault), `recurring` (one
  task per supported repeat rule, and unsupported ones) and `huge` (5,000 notes,
  about 25,000 tasks). Each has a `README-vault.md` saying what is in it.
  `--pristine` writes an identical copy next to each, as `<name>.pristine`.
  The script refuses any folder outside the checkout.
- `tools\rig.ps1 start` passes `TICKPANE_MARKDOWN_ROOT` (the vaults folder) to
  the debug copy, with the four stand-ins' addresses. In a test run (any
  stand-in address set) the Markdown source opens only folders inside that
  folder, and every folder is refused when it is not set. Release builds have no
  such limit. `stop -Clean` leaves the vaults; add `-CleanVaults` to remove them.
- `node tools/vault-diff.mjs <pristine> <vault>` compares two folders byte for
  byte and lists each changed line with its bytes visible (CR, BOM, trailing
  spaces). It is the proof that a write changed only the intended line: after
  ticking a task in the widget, it reports "1 files changed, 1 lines changed".
  It exits with 1 when the folders differ.
- `tools\lock-file.ps1 -Path <note> -Seconds <n> [-Share None|Read]` holds a note
  open the way Obsidian or a sync client does, to see the "waiting to send"
  mark and the retry. It only accepts files inside `.tickpane-test\`.
- The unit tests of the format and of the repeat rules are in
  `src-tauri/src/markdown/` (`cargo test markdown`); the parser of the add box is
  in `src/lib/parse-add.test.ts`.
<!-- check against tools\rig.ps1 and source/markdown.rs -->

### The test identity

Every debug build has a test identity: a name baked in at build time, `main`
for the main checkout and the folder's name for a git worktree, or whatever
`TICKPANE_TEST_IDENTITY` is set to when you build (`off` means none). With one,
the build has its own data folders, web view folder, single-instance key (so
`--quit` reaches only that copy), credential entries ("Tickpane test main (mock
API): Todoist API token" and so on), startup entry and notifications, and its
tray tooltip starts with "Tickpane test main". Test copies of different
checkouts, and the installed Tickpane, can therefore run side by side.
`tickpane.exe --test-identity` prints it as one line of JSON and exits. Release
builds and the installer test build have none. The README pictures and GIFs
need a build with `TICKPANE_TEST_IDENTITY=off`; the scripts refuse otherwise.

### Working in parallel

When several milestones are built at once, each one has its own git worktree and
branch. A branch is merged into `main` only after it has been tested and the
owner asks. The first to finish merges first; the other merges `main` into its
branch, runs its tests again and rebuilds its setup file before it is tested. A
single piece of work goes straight onto `main`. Never run two copies with the
same identity at once.

## How the desktop pinning works

The widget is an ordinary top-level window that is kept immediately above the
window that hosts the desktop icons. That window is normally at the very bottom
of the window stack, so the widget sits behind everything. When you press Win+D,
Windows raises the desktop above your other windows and the widget follows it,
so it stays visible.

If no Explorer desktop is found, the widget falls back to a plain
always-on-bottom window and the tray menu says so (see
[Troubleshooting](troubleshooting.md#troubleshooting)).

A peek is the one time the widget leaves that place: it comes to the top of
your ordinary windows (not above windows that are kept on top, such as the
taskbar) and takes the keyboard. It holds the place only for as long as it
has the keyboard. Whatever takes the keyboard from it, or locks the screen, or
restarts Explorer, sends it straight back above the desktop.

The settings window and the quick-add box are separate windows. Opening,
moving or closing them does not change where the widget is in the stack.

---

[← Back to the README](../README.md)
