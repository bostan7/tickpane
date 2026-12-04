# Contributing to Tickpane

Thank you for wanting to help. Tickpane is a small Windows 11 desktop to-do
widget. Bug reports, ideas, skins and code are all welcome. Please read the
[Code of Conduct](CODE_OF_CONDUCT.md) first.

- **A bug or an idea:** open an issue with one of the
  [issue forms](https://github.com/bostan7/tickpane/issues/new/choose).
- **A skin:** use the "Share a skin" form. How to make one is in
  [docs/skins.md](docs/skins.md).
- **A security problem:** do not open an issue. Follow [SECURITY.md](SECURITY.md).
- **Code or docs:** open a pull request. For anything large, open an issue
  first so we can agree on the idea before you spend time on it.

## Building

You need Windows 11 and:

- Node 24 with npm,
- Rust 1.89 with the MSVC toolchain,
- Visual Studio Build Tools with the "Desktop development with C++" workload
  and a Windows SDK,
- the WebView2 runtime (already on Windows 11).

Then, from the folder of the checkout:

```
npm ci
npm run tauri dev     # run it with the dev server
npx tauri build       # build the program and the setup file
```

`npm run tauri dev` starts a copy that talks to the real services: an account
you connect in it is your real one, and a notes folder you choose in it is a
real one. To try Tickpane with test data instead, run
`tools\rig.ps1 start -Build` (see
[Testing without a real account](#testing-without-a-real-account)).

The setup file ends up in `src-tauri\target\release\bundle\nsis\`. Tauri is held
at one exact version; do not update it in a pull request. After adding,
removing or updating a dependency there is nothing to do by hand for the
licence notices: every build writes `THIRD-PARTY-NOTICES.md` afresh from what
is in the program and its pages. A release build keeps
your user folder and user name out of the program by remapping paths (see
"Release builds and path remapping" in [docs/development.md](docs/development.md));
leave `RUSTFLAGS` unset for it, since that would turn the remapping off.

Run the checks before you push:

```
npm test              # vitest
npm run check         # svelte-check and types
cd src-tauri
cargo test            # add --offline when there is no network
```

Continuous integration runs the same checks on every pull request. The details
(what it runs, how releases are made) are in
[docs/development.md](docs/development.md).

## Testing without a real account

Never test against your own Todoist, Notion, Google or Microsoft account, and
never against your real notes or Obsidian vault. The `tools` folder has
stand-ins for all of them:

- `tools/mock-todoist.mjs`, `tools/mock-notion.mjs`, `tools/mock-google.mjs`
  and `tools/mock-microsoft.mjs` stand in for the four services, and
  `tools/mock-updates.mjs` is a mock update server.
- `node tools/make-test-vault.mjs basic odd --pristine` makes test vaults of
  Markdown notes in the git-ignored `.tickpane-test\vaults`, and
  `node tools/vault-diff.mjs` proves byte for byte what a write changed.
- `tools\rig.ps1 start` starts the stand-ins and a debug build wired to them
  (and to the mock update server, `TICKPANE_UPDATE_BASE`). `tools\rig.ps1 stop
  -Clean` stops them and removes what the run made. `tools\rig.ps1 build` makes
  the debug build.

Each checkout's debug build has a test identity of its own, with its own data
folders, credential entries and start-up entry, so it runs beside an installed
copy of Tickpane without touching it. Never run two copies of the same
identity at once. A debug build never contacts GitHub for updates.

[docs/development.md](docs/development.md) explains all of this, and the
tools, in full.

## Rules for contributions

- **Mocks only.** Test only against the mocks and the test vaults. Do not add
  a test that needs a real account.
- **No secrets.** Never put a token, a client secret, a refresh token or a
  signing key in an issue, a pull request, a commit, a log or a screenshot.
  Tokens live only in Windows Credential Manager. If you paste "Copy
  diagnostics" into a bug report, read it first.
- **Nothing personal in commits.** Commit with your GitHub no-reply email
  address. Do not put your user folder, your Windows user name or other
  personal data in a file, a test or a commit message.
- **Every service call stays in Rust.** The pages call Tauri commands; they
  never talk to a service themselves. Service-specific rules stay out of the
  sync core.
- **UI takes its colours and sizes from `src/app.css`**, so skins can change
  them. Do not hard-code a colour.
- **New logic gets tests:** vitest for `src/lib`, `#[cfg(test)]` in Rust.
- **The widget's place in the window stack** is changed only in
  `src-tauri/src/desktop_pin.rs`. If you touch that file, the quick-add popup
  or the settings window code, run `tools\verify-pinning.ps1`; it must report
  `directly-above-host=True`.
- **Write code from scratch.** If you copy code from somewhere, say where from
  and keep its licence notice. Tickpane is MIT licensed, and so is your
  contribution.
- **Keep the independence line.** Tickpane is not affiliated with Doist or
  Todoist (nor with Google, Microsoft or the makers of Obsidian). Do not put
  their names or logos in the app's name or icon.
- **Docs and changelog.** Update the docs that your change touches, and add a
  line to [CHANGELOG.md](CHANGELOG.md).

## Pull requests

Keep a pull request to one thing. The
[pull request template](.github/pull_request_template.md) asks what and why,
how you tested it (against the mocks), and a short checklist.

## Notes for Claude Code

`CLAUDE.md` and the `.claude/` folder hold the notes, skills and permissions
used when Claude Code works on this project. They stay in the repository and are
public. You do not need them to contribute, but they are a good short summary
of the rules above.
