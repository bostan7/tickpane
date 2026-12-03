# Tickpane: notes for every Claude session and subagent

Tickpane is a Windows 11 desktop to-do widget. It is pinned directly above the
desktop icons so it never covers the user's windows, and it shows the user's
tasks from one source at a time (Todoist, Notion, Google Tasks, Microsoft To Do
or a folder of Markdown notes such as an Obsidian vault), with Google Calendar
and Outlook events read-only beside them. Stack: Tauri 2.11.6 (pinned) + Svelte 5
+ TypeScript; Rust 1.89. All service calls are made in Rust. The service is
the single source of truth; the widget keeps only a cache. Branch `main`
(plus one worktree branch per milestone during a parallel wave), private
GitHub repo `bostan7/tickpane`.

The project memory (`MEMORY.md` and the notes it links) holds the decisions,
measurements and history of each milestone. Read it before changing anything
non-trivial. Subagents do not get that memory: they get this file and their
brief.

## Safety rules (not negotiable, for sessions and subagents alike)

- **The user's real Todoist and Notion accounts are connected, and their
  Google account (Google Tasks and Google Calendar) and Microsoft account
  (Microsoft To Do and Outlook Calendar) may be signed in.** Never
  create, change, complete or restore tasks, pages or events in them, and
  never read their Google or Microsoft data, by any route, including the
  Todoist, Notion, Gmail and Google Calendar connectors. Never open a real
  Google or Microsoft sign-in page from a test. Test against the mocks only
  (`tools/mock-todoist.mjs`, `tools/mock-notion.mjs`, `tools/mock-google.mjs`,
  `tools/mock-microsoft.mjs`; see `/tickpane-test-rig`).
- **Never read or write the user's real notes folders, Obsidian vaults or
  documents**, by any route (the app, a script, a test, a file tool). Test the
  Markdown source only with vaults generated into this checkout's git-ignored
  `.tickpane-test\vaults` (`tools/make-test-vault.mjs`), and prove writes
  byte for byte with `tools/vault-diff.mjs`. Rust unit tests make their
  vaults under `.tickpane-test\unit`.
- **Never ask for or handle a token or a client secret.** Never read out,
  change or delete the Credential Manager entries "Tickpane: Todoist API
  token", "Tickpane: Notion integration token", "Tickpane: Google OAuth
  client", "Tickpane: Google refresh token", "Tickpane: Microsoft app
  registration" and "Tickpane: Microsoft refresh token". Listing entry
  *names* with `cmdkey /list` is fine.
- **Never start a debug build without `TICKPANE_API_BASE`,
  `TICKPANE_NOTION_API_BASE`, `TICKPANE_GOOGLE_API_BASE`,
  `TICKPANE_MICROSOFT_API_BASE` and `TICKPANE_UPDATE_BASE`** pointing at the
  mocks, and `TICKPANE_MARKDOWN_ROOT` pointing at `.tickpane-test\vaults`.
  With only some, the sources without a mock refuse every request, and a test
  run without the Markdown root refuses every notes folder (with it, every
  folder outside it). Start test copies only with `tools\rig.ps1 start`,
  which picks this checkout's ports and passes all six.
- **Debug and test-identity builds never contact GitHub for updates.** Update
  tests use `tools/mock-updates.mjs` only. A throwaway updater test key lives
  only in the git-ignored `.tickpane-test` or `.installer-test` folder and is
  deleted afterwards. Never generate, read or store the user's real updater
  key, and never touch `%USERPROFILE%\.tauri`.
- **Each checkout's debug build has a test identity of its own**
  (`src-tauri/src/identity.rs`, named by `build.rs`: `main`, or the worktree's
  folder name): identifier `com.bostan7.tickpane.test-<name>`, so its own data
  folders, WebView2 folder, single-instance key and toast app ID; product
  name `Tickpane test <name>`; entries `Tickpane test <name> (mock API): …`
  and Run value `Tickpane test <name> (mock API)`; no hotkeys at first. So it
  runs beside the user's copy and beside other checkouts' test copies, and its
  `--quit` reaches only a copy of the same identity. **Never run two copies of
  the same identity at once.** A build with `TICKPANE_TEST_IDENTITY=off` has
  none and collides with the user's copy (only the README pictures need one).
- **The user's copy is the installed one.** Its folder is the uninstall
  entry's `InstallLocation`; read it through WMI. The real Run value "Tickpane"
  starts it at sign-in.
  - Never delete, re-point or rename that value.
  - Never run the real installer or uninstaller.
  - Never start the user's copy from the shell.
  - Tests no longer need it closed. If one does (a build without a test
    identity), close it with `src-tauri\target\release\tickpane.exe --quit`
    (single instance by identifier; a test identity's `--quit` does not reach
    it) and tell the user it is stopped.
- **The shell is sandboxed.** It sees its own copies of `%APPDATA%` and
  `%LOCALAPPDATA%` (the Start menu included) and a copy-on-write registry.
  Read real files with WMI `CIM_DataFile` and the real registry with WMI
  `StdRegProv`, never with `Get-Item`/`Get-ItemProperty` (recipes in
  `/tickpane-test-rig`).
- **The user may be at the PC.** Inject keys, mouse input or Show desktop
  only when they are idle (`GetLastInputInfo`). Keep test notifications few
  and clear them afterwards.
- **Git.** Commit only when the user asks. Push only when told; ask once per
  milestone after its commit. Never create a GitHub release unasked. The
  author is the user's GitHub no-reply address.
  - A milestone that runs alone commits straight onto `main`.
  - In a parallel wave, each milestone works in its own git worktree and
    branch. It is merged into `main` only after the user has tested it and
    asks. The first to finish merges first; the other then merges `main` in,
    retests and rebuilds its setup file before the user tests it.
  - Never stash, reset or switch the branch of another session's checkout.
- **Memory in a worktree.** A worktree session's own auto-memory folder is a
  different one. Read and write the main project memory by its absolute
  path: `%USERPROFILE%\.claude\projects\<the MAIN checkout's path, with each
  `:`, `\`, space and `.` written as `-`>\memory\` (the folder whose
  `MEMORY.md` lists the Tickpane notes).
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
- Debug build without a dev server: `tools\rig.ps1 build` (that is
  `npx tauri build --debug --no-bundle` with Rust on PATH), giving
  `src-tauri\target\debug\tickpane.exe` with this checkout's test identity
  (`tickpane.exe --test-identity` prints it). A plain `cargo build` expects
  the Vite dev server.
- Release program and setup file: `npx tauri build`, giving
  `src-tauri\target\release\bundle\nsis\Tickpane_<version>_x64-setup.exe`.
- A running copy locks its exe: `tools\rig.ps1 stop` (or the release exe's
  `--quit`) before rebuilding that profile.
- Installer tests (`tools\installer-tests.ps1`) run in one checkout at a
  time: they share the installer test build's identity and the real Desktop,
  and the script holds a lock.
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
  Todoist, Notion, Google Tasks, Microsoft To Do, Markdown notes); Google
  sign-in is `src-tauri/src/google/`, Google Calendar's read-only events are
  `src-tauri/src/calendar.rs`, Microsoft sign-in, Graph calls and Outlook's
  read-only events are `src-tauri/src/microsoft/` (its loopback listener is
  `src-tauri/src/loopback.rs`), and the Markdown notes format, files, index
  and watcher are `src-tauri/src/markdown/`. The pages call Tauri commands.
  Keep service-specific rules out of `sync/`.
- A write to a Markdown note changes only the bytes of the lines it means to
  change (encoding, BOM, line endings, trailing spaces and every other byte
  stay), goes through a temp file and `ReplaceFileW`, and is refused when the
  line cannot be found again unambiguously. The quick-add parser for the
  sources without their own is `src/lib/parse-add.ts`; Todoist keeps its own.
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
- **Running anything against the mock:** `/tickpane-test-rig`
  (`tools\rig.ps1 start` / `stop -Clean` for this checkout).
- **Fixed review points:**
  - Before each commit, run `ecc:rust-review` on Rust changes and
    `code-review` on the whole diff.
  - Before each push, run `security-review`.
  - Report what they found, and fix only with the user's agreement.
- **After each milestone,** tell the user how to install or run it, give a
  numbered test list, the decisions and what was not verified. Then wait: the
  user tests and asks for the commit.
