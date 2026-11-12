# Tickpane: notes for every Claude session and subagent

Tickpane is a Windows 11 desktop to-do widget. It is pinned directly above the
desktop icons so it never covers the user's windows, and it shows the user's
tasks from one source at a time (Todoist, Notion or Google Tasks), with Google
Calendar events read-only beside them. Stack: Tauri 2.11.6 (pinned) + Svelte 5
+ TypeScript; Rust 1.89. All service calls are made in Rust. The service is
the single source of truth; the widget keeps only a cache. Branch `main`,
private GitHub repo `bostan7/tickpane`.

The project memory (`MEMORY.md` and the notes it links) holds the decisions,
measurements and history of each milestone. Read it before changing anything
non-trivial. Subagents do not get that memory: they get this file and their
brief.

## Safety rules (not negotiable, for sessions and subagents alike)

- **The user's real Todoist and Notion accounts are connected, and their
  Google account may be signed in (Google Tasks and Google Calendar).** Never
  create, change, complete or restore tasks, pages or events in them, and
  never read their Google data, by any route, including the Todoist, Notion,
  Gmail and Google Calendar connectors. Never open a real Google sign-in page
  from a test. Test against the mocks only (`tools/mock-todoist.mjs`,
  `tools/mock-notion.mjs`, `tools/mock-google.mjs`; see `/tickpane-test-rig`).
- **Never ask for or handle a token or a client secret.** Never read out,
  change or delete the Credential Manager entries "Tickpane: Todoist API
  token", "Tickpane: Notion integration token", "Tickpane: Google OAuth
  client" and "Tickpane: Google refresh token". Listing entry *names* with
  `cmdkey /list` is fine.
- **Never start a debug build without `TICKPANE_API_BASE`,
  `TICKPANE_NOTION_API_BASE` and `TICKPANE_GOOGLE_API_BASE`** pointing at the
  mocks. Without any of them, the build uses the real tokens and the real
  files; with only some, the sources without a mock refuse every request.
- **The user's copy is the installed one.** Its folder is the uninstall
  entry's `InstallLocation`; read it through WMI. The real Run value "Tickpane"
  starts it at sign-in.
  - Never delete, re-point or rename that value.
  - Never run the real installer or uninstaller.
  - Never start the user's copy from the shell.
  - You may close it with `<any tickpane.exe> --quit` for tests (single
    instance by identifier). If you do, tell the user it is stopped.
- **The shell is sandboxed.** It sees its own copies of `%APPDATA%` and
  `%LOCALAPPDATA%` (the Start menu included) and a copy-on-write registry.
  Read real files with WMI `CIM_DataFile` and the real registry with WMI
  `StdRegProv`, never with `Get-Item`/`Get-ItemProperty` (recipes in
  `/tickpane-test-rig`).
- **The user may be at the PC.** Inject keys, mouse input or Show desktop
  only when they are idle (`GetLastInputInfo`). Keep test notifications few
  and clear them afterwards.
- **Git.** Commit only when the user asks, straight onto `main`. Push only
  when told; ask once per milestone after its commit. Never create a GitHub
  release unasked. The author is the user's GitHub no-reply address.
- **GateGuard (ECC hook).** Never disable it. When it asks for facts, state
  them and retry the identical call.
- **Licensing and naming.** Write code from scratch; keep the licence notice
  of anything copied. No Todoist name or logo in the app's name or icon. The
  README keeps its "not affiliated with Doist" line.
- **Privacy.** Never put the user's email address, Windows user name or user
  folder into the repo, commit messages or requests to outside services.

## Build and test

- Rust is not on PATH. Prepend
  `$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin` in
  every command that runs cargo or tauri.
- `npm test` (vitest), `npm run check` (svelte-check), and `cargo test` in
  `src-tauri` (add `--offline` when there is no network).
- Debug build without a dev server: `npx tauri build --debug --no-bundle`,
  giving `src-tauri\target\debug\tickpane.exe`. A plain `cargo build` expects
  the Vite dev server.
- Release program and setup file: `npx tauri build`, giving
  `src-tauri\target\release\bundle\nsis\Tickpane_<version>_x64-setup.exe`.
- A running copy locks its exe: `--quit` it before rebuilding that profile.
- Each milestone bumps the minor version, in five places: `package.json`,
  `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, and the root entries
  of `package-lock.json` and `src-tauri/Cargo.lock`.

## Code rules

- `src-tauri/src/desktop_pin.rs` is the only code that changes the widget's
  z-order or visibility. `quick_add.rs` alone shows or focuses the popup, and
  `settings_window.rs` the settings window. After touching any of these, run
  `tools\verify-pinning.ps1`; it must report `directly-above-host=True`.
- Every service is reached only from Rust. The core (`sync.rs`, `sync/`)
  talks to task services through the `Source` trait (`src-tauri/src/source/`:
  Todoist, Notion, Google Tasks); Google sign-in is `src-tauri/src/google/`,
  and Google Calendar's read-only events are `src-tauri/src/calendar.rs`. The
  pages call Tauri commands. Keep service-specific rules out of `sync/`.
- Never log, show or write to a file any token, authorization code, PKCE
  verifier or client secret; they live only in Credential Manager (and access
  tokens only in memory).
- New UI takes colours and sizes from the variables in `src/app.css`, ready
  for installable skins.
- New logic gets unit tests (vitest for `src/lib`, `#[cfg(test)]` in Rust).

## Workflow

- **A milestone:** `/tickpane-milestone` (plan, delegate to subagents with the
  savvy-progress bar, review, integrate, report).
- **Checking a finished milestone, and before a commit or a push:**
  `/tickpane-verify`.
- **Running anything against the mock:** `/tickpane-test-rig`.
- **Fixed review points:**
  - Before each commit, run `ecc:rust-review` on Rust changes and
    `code-review` on the whole diff.
  - Before each push, run `security-review`.
  - Report what they found, and fix only with the user's agreement.
- **After each milestone,** tell the user how to install or run it, give a
  numbered test list, the decisions and what was not verified. Then wait: the
  user tests and asks for the commit.
