# Building, testing and how it works

[← Back to the README](../README.md)

## Building from source

Requirements: Windows 11, Node 24 with npm, Rust 1.89 (MSVC toolchain), the
Microsoft C++ Build Tools (with a Windows SDK) and the WebView2 runtime. Tauri is held at 2.11 (the
`tauri` crate and the npm packages `@tauri-apps/api` and `@tauri-apps/cli`
together).

```
npm ci
npm run tauri dev
```

That copy talks to the real services: an account you connect in it is your
real one, and a notes folder you choose in it is a real one. To try Tickpane
with test data instead, start it with `tools\rig.ps1 start -Build` (see
[Testing](#testing)).

To build the installer:

```
npx tauri build
```

It ends with `src-tauri/target/release/bundle/nsis/Tickpane_<version>_x64-setup.exe`,
and the program on its own at `src-tauri/target/release/tickpane.exe`. The
first time, the Tauri CLI downloads NSIS and its `nsis_tauri_utils` plugin into
`%LOCALAPPDATA%\tauri\NSIS`. To build only the program, without the installer:

```
npx tauri build --no-bundle
```

The version number is in five places that move together: `package.json`,
`src-tauri/Cargo.toml` (shown in the settings screen) and
`src-tauri/tauri.conf.json` (used by Setup to tell an update from a
reinstall), and the root entries of `package-lock.json` and
`src-tauri/Cargo.lock`.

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
- `mock-updates.mjs` is a mock update server: it serves a `latest.json` and a
  setup file the way GitHub's release does, so the update check and the
  install can be tried without GitHub. A debug build never contacts GitHub; it
  checks only against the address in `TICKPANE_UPDATE_BASE` (and takes the
  public half of a throwaway test key from `TICKPANE_UPDATE_PUBKEY`).
  `tools\rig.ps1 start` starts it and passes both. `mock-updates-check.mjs`
  tests the mock itself.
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
  checkout's debug build wired to them (and to the mock update server,
  `TICKPANE_UPDATE_BASE`), and writes `.tickpane-test\rig.json`;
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
  pointer in the widget and no real key or mouse input. `-Only open-task,skins`
  records some of them; `-Exe` uses a debug build from another target folder.
  It needs ffmpeg.
- `desktop-demos.ps1` records the README's whole-screen clips
  (`docs/gifs/desktop-*.gif`): the real desktop with a debug build (no test
  identity) pinned as usual against the stand-ins' demo data, and a throwaway
  browser profile on Google's front page (`-StandIn browser`, the default) or
  Calculator. It uses real keys and the real mouse, so it refuses to start
  while any Tickpane runs or while someone used the PC in the last 20 seconds,
  and stops if they come back. Run `-DryRun` first and `-PreviewStandIn` to see
  the browser window; look through the frames it keeps in
  `%TEMP%\tickpane-desktop-demos` before using a clip, since they show the
  whole screen. `-CleanupOnly` tidies up after an interrupted run.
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
  however it is started. Its updates go only to `tools/mock-updates.mjs` on a
  fixed port of this PC (`TICKPANE_BUILT_IN_UPDATE_BASE`), checked with the
  public half of a throwaway test key (`TICKPANE_BUILT_IN_UPDATE_PUBKEY`).
  `-Build` makes that key pair in the git-ignored `.installer-test` folder with
  a random password kept in memory, makes two versions (1.0.1 and 1.0.2, both
  signed for the updater as a release is, plus a signed decoy file) and deletes
  the private key when it is done. `-BuildPrevious` builds the version the user
  has installed (1.0.0) from the commit it was released from, with the same
  update address and the key's public half built in, so that it takes the
  setups `-Build` signed. Run it after `-Build`, and again after every later
  `-Build`, which makes a new key: without that, only the test of 1.0.0
  updating itself is skipped. Without switches it installs into a folder of its
  own over a copy run from another folder, starts the installed copy as Windows
  would at sign-in, updates it without being told the folder, tries the startup
  entry in each state, uninstalls, and installs 1.0.1 over 1.0.0. Then the
  updates through the app. 1.0.0, installed in a folder whose path has spaces,
  updates itself to 1.0.1 through Settings' "Install and restart" (a passive
  setup with `/UPDATE` that starts it again), as the user's copy will. With
  1.0.1 installed there, the app refuses a setup with another file's signature,
  a signature made for another version, a download outside the mock and a
  downgrade, then updates itself to 1.0.2 in the same way, and the 1.0.2 setup
  is run with `/S /UPDATE` and `/P /UPDATE` by hand. Each time the startup entry
  and Windows' note about it stay exactly as they were (on, switched off in Task
  Manager, or absent), and so do the folder, the settings and the cache. A
  passive setup shows a progress window, so those steps run only once the PC
  has been unused for a minute and are skipped otherwise. `-Gui` also clicks
  through the pages, found with UI Automation. It checks first that it cannot
  reach the real Tickpane, and afterwards that the real entries are as they
  were, and removes what it made (`-Cleanup` does only that).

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

## Continuous integration

`.github/workflows/ci.yml` runs on every push to `main` and on every pull
request, on a Windows runner. It installs with `npm ci`, then runs `npm test`,
`npm run check` and `cargo test` in `src-tauri` (and the tests of the scripts in
`tools`). It builds nothing that is published and uses no secret, so it runs
for pull requests from forks too. A pull request should be green before it is
merged.

`.github/dependabot.yml` has Dependabot open pull requests that update the
dependencies: weekly for the GitHub Actions (pinned by commit SHA with the
version in a comment; it updates both), monthly for npm and cargo, with each
ecosystem's minor and patch updates in one pull request. It offers no
semver-major updates and nothing for Tauri (`tauri`, `tauri-build`,
`tauri-plugin-*`, `@tauri-apps/*`), which is held at one exact version;
`tauri-plugin-updater` stays at `=2.12.0` because 2.13 needs Rust 1.90.
Dependabot's pull requests run CI like any other and are merged by hand.

## The website

The landing page at <https://bostan7.github.io/tickpane/> is made from the
`site` folder: three pages (`index.html`, `privacy.html`, `404.html`), one
stylesheet, one small script, the logo and the desktop clips. It uses no
framework, loads no fonts or scripts from elsewhere, and has no cookies and no
analytics. `site/google68e72db702d9c034.html` and the `google-site-verification`
tag in `index.html` prove to Google Search Console who owns the site; both must
stay there.

`tools/build-site.mjs` puts the site together. It copies `site`, adds the
pictures the site shares with the README (so the repo keeps one copy of each),
and puts `PRIVACY.md` into `privacy.html`, turned into HTML by GitHub's Markdown
API, so the policy is written in one place. Then it checks the result: every
file a page names is there, the sitemap lists real pages, and nothing loads
from another site.

To look at the site on your PC, build it and serve the folder above it with any
static file server, for example Python's:

```
node tools/build-site.mjs --out .tickpane-test/site/tickpane --offline
python -m http.server 8080 --bind 127.0.0.1 --directory .tickpane-test/site
```

Then open <http://127.0.0.1:8080/tickpane/>. The folder name `tickpane` matters:
the "not found" page names its files from `/tickpane/`, as GitHub Pages serves
them. `--offline` leaves a short stand-in text in the privacy page; without it,
the script asks GitHub for the real one (no sign-in needed). The script empties
its out folder first, but only a folder it made itself.

`.github/workflows/pages.yml` publishes the site on a push to `main` that
changes one of its files, or by hand from the Actions tab. It runs the site's
tests first, then builds, then publishes, so a page that fails a test does not
go live. For that, the repository's Pages source is **GitHub Actions**
(Settings → Pages). Pull requests never publish. The tests in
`tools/build-site.test.mjs` also run with `npm test`; they check the build
script and the pages themselves: titles and descriptions, the sitemap, and that
every link to a file or heading of this repository still leads somewhere.

The Download button looks up the newest release in the visitor's browser
(`site/site.js`), so a release needs no change to the site. The pictures in
`site/img` are scaled from `docs/brand` and the clips in `site/media` are
smaller copies of the whole-screen recordings; the logo is only ever scaled,
never redrawn.

## Release builds and path remapping

A release build should not carry the names of the folders it was built in, such
as a user folder. Two settings in `src-tauri/tauri.conf.json` take care of it:

- `beforeBuildCommand` and `beforeDevCommand` first run
  `node tools/remap-config.mjs build` (or `dev`). It writes
  `src-tauri/target/tickpane-remap.toml`, a cargo config file. For a release
  build (`tauri build` without `--debug`) the file holds
  `[build] rustflags` with `--remap-path-prefix` for the cargo folder
  (`CARGO_HOME`, by default `%USERPROFILE%\.cargo`), the rustup folder
  (`RUSTUP_HOME`, by default `%USERPROFILE%\.rustup`) and the user's profile
  folder, which become `/cargo`, `/rustup` and `/home`. The paths are read
  from the environment at build time, so nothing in the repository names a
  user folder. For `tauri build --debug` and `tauri dev` the file holds no
  flags, so those builds keep sharing their cache with `cargo test` and
  `tools\rig.ps1 build`.
- `build.runner` is `cargo` with `--config target/tickpane-remap.toml`, so the
  Tauri CLI runs `cargo build --config target/tickpane-remap.toml …` (or
  `cargo run …` for `tauri dev`) in `src-tauri`. Cargo itself stays the CLI's
  direct child, so `tauri dev` can stop and restart the app as usual.

`RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` in the environment take the place of
config-file rustflags in cargo. If either is set, a release build is not
remapped (`remap-config.mjs` prints a warning). Leave them unset for release
builds. Cargo stops with an error if the file is missing; every
`tauri build` and `tauri dev` writes it again first (also after `cargo clean`).
Plain `cargo build` and `cargo test` do not read it.

To check a release build, run

```
node tools/scan-build.mjs src-tauri\target\release\tickpane.exe
```

It counts the values of the user's profile folder and Windows user name in the
file (as UTF-8 and UTF-16, ignoring case) and prints only the counts. Both must
be 0; any hit makes it exit with code 1. The release workflow runs the same
check on the program it builds and on the third-party notices.

## Third-party notices

The program contains code from many open-source projects, and their licences
ask for their notices to go with it. Every `npx tauri build` (release or
`--debug`) writes them afresh, so a change of dependencies needs nothing by hand:

1. `npm run build`: a small plugin in `vite.config.ts` lists the npm packages
   whose code ends up in the pages, from the bundle's module ids
   (`tools/third-party-js.mjs`), in `src-tauri/target/third-party-js.json`:
   names only. Not in `dist`, since Tauri embeds every file of `dist` in the
   program.
2. `node tools/third-party-notices.mjs`, the last part of `beforeBuildCommand`,
   reads `cargo metadata` for `x86_64-pc-windows-msvc` and walks from the
   `tickpane` package along normal dependencies for that platform, leaving out
   build and dev dependencies and proc-macro crates. Because `cargo metadata`
   merges in the features that build scripts turn on, it keeps only the
   crates that `cargo tree -e normal,no-proc-macro` also lists (that is how a
   release build resolves features). For each crate and npm package it gives
   the name, version, licence and repository and the texts of its
   `LICENSE*`, `LICENCE*`, `COPYING*`, `COPYRIGHT*` and `NOTICE*` files, each
   text once with what it covers, plus short sections on WebView2 and on Setup
   itself. The WebView2 section carries the licence of Microsoft's WebView2 SDK:
   the crate `webview2-com-sys` links the SDK's loader into the program but
   holds no copy of its licence, so the text is kept in
   `tools/licences/webview2-sdk.txt`, and the script stops when it is missing.
   This is the one text to look at by hand: when that crate changes, a test
   fails until you have compared it with the licence of the SDK it then holds.
   The script prints the counts and the crates that have no licence file. The
   file has no date and is sorted, so the same lock files give the same bytes,
   and it is rewritten only when it changes. It never holds a path on your PC;
   the script refuses to write it otherwise.
3. `bundle.resources` in `tauri.conf.json` (`"target/notices/": "./"`) puts
   everything in `src-tauri/target/notices` into the install folder, so Setup
   installs `THIRD-PARTY-NOTICES.md` beside `tickpane.exe` (and the
   uninstaller removes it). `src-tauri/build.rs` makes that folder, empty, for
   builds that do not write the notices (`cargo test`, `tauri dev`): Tauri
   passes over an empty resource folder. The release workflow checks that the
   setup installs the file, scans it with `tools/scan-build.mjs`, and attaches
   it to the draft release, with its line in `SHA256SUMS.txt`.

To see the result without building, run `npm run build` and then
`node tools/third-party-notices.mjs` (with Rust on PATH); it writes
`src-tauri/target/notices/THIRD-PARTY-NOTICES.md`. Do not skip
`npm run build`: the script reads the list of the pages' npm packages that the
last `vite build` wrote, so after an npm dependency changes, a run without a
build first credits the old packages. (`tauri build` always builds first.)

## Cutting a release

1. Bump the version in the five places (see above) and add the version's
   section to `CHANGELOG.md`, dated the day you tag
   (`## [1.0.0] - 2026-12-03`). The release workflow stops at a section
   without a date, such as `## [1.0.0] - Unreleased`.
2. Run the tests, and `/tickpane-verify` if you use Claude Code.
3. Commit, then tag and push:

   ```
   git tag v1.0.0
   git push origin main v1.0.0
   ```

4. The release workflow (`.github/workflows/release.yml`) starts on the tag. It
   builds the setup file, signs the updater artifact with the update key,
   writes `latest.json`, and makes a **draft** release with the setup file, its
   signature, `latest.json`, `THIRD-PARTY-NOTICES.md` and `SHA256SUMS.txt`
   attached.
5. Open the draft on GitHub, check it (the files, the notes, the version), and
   publish it. Only a published release is "latest", so updates reach users
   only when you publish. Until then, installed copies see nothing. They also
   see nothing while the repository is private: they ask GitHub without
   signing in, and GitHub answers 404 for a private repository's releases.

If something is wrong, delete the draft and the tag, fix it and tag again.
Never edit a published release's setup file: copies that downloaded it would
fail the signature check.

### The update signing key (once)

Updates are signed. You make the key pair once, on your own PC, and keep it.

1. Make the key pair:

   ```powershell
   npx tauri signer generate -w "$env:USERPROFILE\.tauri\tickpane.key"
   ```

   Set a password when it asks. This writes two files: `tickpane.key` (the
   private key) and `tickpane.key.pub` (the public key).
2. Keep `tickpane.key` and its password safe, and back them up somewhere else.
   If you lose them, installed copies can never accept an update again, and
   everyone has to install the next version by hand. Never commit them, paste
   them in an issue or put them in a log.
3. In the GitHub repository, open Settings → Secrets and variables → Actions
   and add two repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the whole
   content of `tickpane.key`) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
4. Put the content of `tickpane.key.pub` in `src-tauri/tauri.conf.json`, as
   `plugins.updater.pubkey`, and commit it. The public key is meant to be
   public.

Without the public key in `tauri.conf.json`, a release build refuses to check
for updates ("built without the update key"), and without the secrets the
release workflow stops. The release workflow turns on the updater artifacts
itself (through `src-tauri/tauri.release.json`); a plain `npx tauri build` on
your PC makes only the setup file.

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
