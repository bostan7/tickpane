---
name: tickpane-test-rig
description: Run Tickpane safely against the mock Todoist, Notion and Google APIs, read the real files and registry through WMI, and clean up afterwards. Use before starting any debug build, the installer test build or a screenshot run, and whenever you need to know what the user's real copy has on disk or in the registry.
---

# Tickpane test rig

The user's real Todoist and Notion accounts are connected, their Google
account may be signed in, and the Code shell is sandboxed. This skill keeps
tests away from the real accounts and gets true readings despite the sandbox. The full history and the traps met so far are in the
memory note `tickpane-test-rig.md`; read it when something below doesn't
behave.

## 1. Start the rig for this checkout

Every checkout (the main one, and each worktree of a parallel wave) has a
test identity of its own, baked into its debug build by `build.rs`
(`src-tauri/src/identity.rs`): `main` for the main checkout, the worktree's
folder name otherwise. It has its own identifier
(`com.bostan7.tickpane.test-<name>`: data folders, WebView2 folder,
single-instance key, toast app ID), product name, mock entries
`Tickpane test <name> (mock API): …` and Run value
`Tickpane test <name> (mock API)`, and starts with no hotkeys. So a test copy
runs beside the user's installed copy and beside other checkouts' test
copies; the user's copy no longer needs closing.

```powershell
pwsh -NoProfile -File tools\rig.ps1 start -Build   # build, three mocks, the copy
pwsh -NoProfile -File tools\rig.ps1 status         # identity, ports, processes
pwsh -NoProfile -File tools\rig.ps1 env            # $env:CDP_PORT=… and the mock addresses
pwsh -NoProfile -File tools\rig.ps1 stop -Clean    # quit the copy, stop the mocks, remove its entries and folders
```

- `start` picks four free ports for this checkout (Todoist, Notion and
  Google mocks, DevTools), starts the three mocks (`-Demo` for ordinary-looking
  data) and the debug build with all three mock addresses in its own
  environment, and writes `.tickpane-test\rig.json` (git-ignored) with the
  ports, PIDs and log files (`.tickpane-test\*.log`; the copy's stderr is
  `copy.err.log`). `-NoCopy` starts the mocks only.
- `cdp.mjs` reads the DevTools port from `rig.json` when `CDP_PORT` is not
  set; the other tools pick this checkout's copy by its path.
- `tools\rig.ps1 identity` (or `src-tauri\target\debug\tickpane.exe
  --test-identity`, on a build that knows the switch) prints the identity,
  its folders and its entry names.
- **Never two copies of the same identity at once.** `start` refuses when
  this checkout's copy runs already.
- A build with `TICKPANE_TEST_IDENTITY=off` has no identity: it is the user's
  Tickpane as far as Windows can tell (same identifier, so single instance
  with theirs, the old `com.bostan7.tickpane\mock` folders and
  `Tickpane (mock API)` names). Only `screenshots.ps1` and `gifs.ps1` need
  one (the reminder picture needs the installed app ID); they refuse
  otherwise, and need the user's copy closed with
  `src-tauri\target\release\tickpane.exe --quit` (tell the user it is
  stopped; never start it again from the shell). Rebuild normally afterwards.
- Installer tests (`tools\installer-tests.ps1`) build their own identity
  (`com.bostan7.tickpane.installer-test`) and run in one checkout at a time
  (the script holds a lock). Their `-Build` leaves `target\debug` with the
  test program's name, so run `tools\rig.ps1 build` afterwards.
- `rig.ps1 stop` stops the mocks too, which forgets their state. To restart
  only the copy (for example to test a restart while offline), quit it with
  `src-tauri\target\debug\tickpane.exe --quit` run with the three mock
  addresses from `rig.ps1 env` in its own environment; `rig.ps1 start` then
  reuses the mocks that still run.
- Offline in a test: each mock has `/control/offline?on=1|0` (every request
  but the controls is dropped), and `/control/fail?mode=lost` (Google:
  `api=tasks&mode=lost`) carries out an add and drops its answer.
- Check whether the user is at the PC (`GetLastInputInfo`) before anything
  that injects input, opens windows on their screen or toggles Show desktop.

## 2. The mocks and a debug build, by hand

`tools\rig.ps1` does all of this; this is what it does, for when you need a
piece of it. Use this checkout's ports from `rig.json`, not the old fixed
8787–8789 and 9222, which another checkout may hold.

- Three mocks, all three every time, each on a port given as its first
  argument (each explains itself at the top):
  - `node tools/mock-todoist.mjs 8787` (token `test-token`; controls `add`,
    `complete`, `fail`, `echo`, `slow`, `refuse`, `overdue`, `state`, `log`,
    `reset`, …);
  - `node tools/mock-notion.mjs 8788` (token `test-notion-token`);
  - `node tools/mock-google.mjs 8789`: OAuth, Tasks and Calendar in one
    (client ID `test-client.apps.googleusercontent.com`, secret
    `test-secret`; `/control/authorize?mode=…` decides how the consent page
    answers).
  Each takes `demo` for ordinary-looking data (pictures).
- Build: `npx tauri build --debug --no-bundle` (Rust on PATH, see `CLAUDE.md`).
- Start the build only through .NET `ProcessStartInfo`, with
  `CreateNoWindow = true` and per-process `Environment` holding:
  - `TICKPANE_API_BASE=http://127.0.0.1:8787`
  - `TICKPANE_NOTION_API_BASE=http://127.0.0.1:8788`
  - `TICKPANE_GOOGLE_API_BASE=http://127.0.0.1:8789`
  - `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`

  Never leave one of the three addresses out. Run it as
  `cmd /c "<exe> > out 2> err"` to capture stderr. Then:
- Connect: `node tools/cdp.mjs "fill:Todoist API token=test-token" "click:Connect"`.
- Google sign-in in a mock run opens no browser: `google_sign_in` (through
  `cdp.mjs eval:` or the Settings page) returns the consent address on
  127.0.0.1:8789, which stderr also prints ("open: a test run does not open
  …"). Fetch that address with redirects followed (Node `fetch`); the mock
  sends it on to the app's loopback port, and the sign-in finishes. Never
  open or fetch a real `accounts.google.com` address.
- Park the hotkeys so the user's presses don't reach the test copy, using
  `set_hotkey` through `cdp.mjs eval:`: quick add on `Ctrl+Alt+Shift+F17`,
  peek on `Ctrl+Alt+Shift+F16`.
- Before pressing Disconnect or the startup switch, prove which entries the
  run touches. `get_ui_state` gives `tokenEntry` and `mockApi`;
  `get_autostart` gives `entry`. Both must name the mock entries.

A mock run uses its identity's own entries (names from `rig.ps1 identity`):
- the credentials "Tickpane test <name> (mock API): Todoist API token", "…:
  Notion integration token", "…: Google OAuth client" and "…: Google refresh
  token" (`get_ui_state` gives `sources[].tokenEntry`, `google.clientEntry`
  and `google.tokenEntry`: check them before Connect, Sign in, Disconnect or
  Sign out)
- the Run value "Tickpane test <name> (mock API)"
- settings and caches (`cache.json`, `cache-notion.json`,
  `cache-google-tasks.json`, `calendar-google.json`) in the `mock` subfolders
  of `%APPDATA%\com.bostan7.tickpane.test-<name>` and
  `%LOCALAPPDATA%\com.bostan7.tickpane.test-<name>`

## 3. Tools in `tools/`

| Tool | What it does |
|---|---|
| `cdp.mjs` | Drives a page through the DevTools port. `CDP_PAGE=quick-add` or `settings` picks the page. |
| `widget-tests.ps1` | UI Automation tests; `-Mode endsession` plays a Windows shutdown. |
| `peek-tests.ps1` | Peek exits. Real input only with `-RealInput`. |
| `hotkey-tests.ps1` | Injects real keys, so only while the user is away. |
| `verify-pinning.ps1` | Must report `directly-above-host=True`. |
| `installer-tests.ps1` | `-Build`, then the silent tests, `-Gui`, `-Cleanup`. Builds "Tickpane Installer Test" with the mock built in. |
| `screenshots.ps1` | README pictures. Needs the user's copy closed and covers the screen for a minute, so ask first. |

## 4. Reading the real files and registry (WMI, outside the sandbox)

Files (metadata only):

```powershell
$p = '\Users\<user>\AppData\Local\com.bostan7.tickpane\'.Replace('\','\\')
Get-CimInstance CIM_DataFile -Filter "Drive='C:' AND Path='$p'" |
  Select-Object Name, FileSize, LastModified
Get-CimInstance Win32_Directory -Filter "Name='C:\\Users\\<user>\\AppData\\Local\\Some Folder'"
```

Registry (HKCU = `[uint32]2147483649`):

```powershell
$a = @{ hDefKey = [uint32]2147483649
        sSubKeyName = 'Software\Microsoft\Windows\CurrentVersion\Run'
        sValueName = 'Tickpane' }
(Invoke-CimMethod -Namespace root/cimv2 -ClassName StdRegProv -MethodName GetStringValue -Arguments $a).sValue
```

- `GetBinaryValue` on `...\Explorer\StartupApproved\Run` reads Task Manager's
  note: an odd first byte means switched off.
- `EnumValues` and `EnumKey` list names.
- The uninstall entry is under
  `Software\Microsoft\Windows\CurrentVersion\Uninstall`, with `DisplayName`,
  `DisplayVersion` and `InstallLocation`.
- `Get-ItemProperty` in the shell is not proof: once the shell has written to
  a key, it keeps seeing its own stale copy.

## 5. Cleanup after a run

- `pwsh -NoProfile -File tools\rig.ps1 stop -Clean`: quits this checkout's
  copy (its `--quit` reaches only its own identity), stops its mocks, and
  deletes its four mock credentials (`CredDeleteW`; `cmdkey /delete` fails on
  these names), its two `mock` folders and its Run value with its
  StartupApproved note. It touches only names that start with
  "Tickpane test " and say "(mock API)". Never touch another checkout's, and
  never an entry whose name lacks "(mock API)".
- Run `tools\installer-tests.ps1 -Cleanup` after installer tests.
- Clear test notifications from the notification history.
- Check with `GetAsyncKeyState` that no modifier key was left down after
  injected input.
- Finally, use WMI to confirm that the real Run value, the uninstall entry and
  the token entry's name are as they were before.

## 6. Markdown notes (M14)

The Markdown source reads and WRITES a folder of `.md` files. It must never
be tested on the user's real notes, vaults, OneDrive or documents: do not
read, list or open them by any route. Tests use generated vaults only.

- **The root.** `tools\rig.ps1 start` creates `<checkout>\.tickpane-test\vaults`
  and passes it to the copy, and to the copy only, as
  `TICKPANE_MARKDOWN_ROOT` (`rig.ps1 env` and `status` print it). In a mock
  run the Markdown source opens only folders inside it. **Never point a copy
  at a folder outside `.tickpane-test\vaults`** (not by editing the variable,
  not by typing another path in the folder chooser).
- **Making vaults.** `node tools/make-test-vault.mjs <basic|odd|recurring|huge|all>... [--pristine] [--force] [--root <dir>]`.
  Each vault has a `README-vault.md` with what every file tests and the counts
  Tickpane should show (the README is a note without tasks).
  - `basic`: Obsidian-like (`.obsidian`, `.trash`, `.git` hidden), headings,
    subtasks, every Tasks emoji and priority, tags, Dataview fields, statuses,
    list markers, callouts, code fences, `Templates/`, a `#task` mix, the
    `Tickpane.md` inbox, Romanian text, the same file name twice.
  - `odd`: byte-level oddities, one per file (CRLF, mixed, CR only, BOM, no
    final newline, trailing spaces and tabs, a 200,000-character line, 0 bytes,
    Latin-1, UTF-16, 9 MB, `NOTE.MD`, a folder called `x.md`, duplicate lines,
    a read-only file, a junction `link-outside` to `outside-target` beside it).
  - `recurring`: every supported repeat rule x due/scheduled/start/all three
    x plain/`when done`, unsupported rules, a repeat with no date; the README
    lists the next dates the generator expects.
  - `huge`: 5,000 notes with about 25,000 tasks and 2,000 notes without tasks
    (about 15 to 30 s to write, mostly the file system).
  Dates are relative to the day of generation, so regenerate (`--force`) on a
  new day. `--pristine` writes the identical copy `<name>.pristine` next to
  it. A vault is never overwritten without `--force`.
- **Proving a write.** After the test, compare the vault with its pristine
  copy: `node tools/vault-diff.mjs .tickpane-test\vaults\basic.pristine .tickpane-test\vaults\basic`
  (`--json` for a machine-readable result). It shows added and removed files,
  every changed line with CR (`␍`), BOM (`⟨BOM⟩`), trailing spaces (`·`) and
  tabs (`→`) visible, and the summary "N files changed, M lines changed, K lines
  added, J removed" with whether any line ending or BOM changed. Exit 0 =
  identical, 1 = different. A correct single-task edit changes exactly one line
  (a repeating completion: one changed line and one added), no line ending,
  no BOM. The same tool compares `.pristine` copies of the other vaults.
- **A locked file** (Obsidian or a sync client has the note open):
  `pwsh -NoProfile -File tools\lock-file.ps1 -Path .tickpane-test\vaults\basic\Tickpane.md -Seconds 20 -Share None`
  in the background; it prints `LOCKED` and `RELEASED` times. `-Share None`
  blocks reads and writes, `-Share Read` blocks writes only. Tickpane's write
  must fail without changing a byte and be retried after `RELEASED`. It only
  accepts files inside `.tickpane-test\`.
- **Cleanup.** `rig.ps1 stop -Clean` keeps the vaults. `rig.ps1 stop -CleanVaults`
  deletes `.tickpane-test\vaults` (junctions removed as links, never followed).
  The read-only file and the junction need those; do not delete the folder by
  other means.
