---
name: tickpane-verify
description: Independently check a finished Tickpane milestone before telling the user it is ready, and run the checks before a commit or a push. Use when a milestone session or subagent reports it is done, when the user asks to commit, and when the user asks to push.
---

# Verify a Tickpane milestone

A session's report is not proof. Check its result yourself and report only
what you checked; say plainly what you could not check. Read-only commands
only, unless the user asked for the commit or push.

## A. The milestone is ready for the user

1. **Read the report** in full (`list_events` on its session), including
   what it says it did not verify and any side effects.
2. **The tree:** run `git status --short` and `git diff --stat`. Read the
   code diff, outside the lock files and the README. Look for anything outside
   the milestone's scope.
3. **Versions:** the same new version in all five places (see `CLAUDE.md`).
4. **The setup file:** check that
   `src-tauri\target\release\bundle\nsis\Tickpane_<version>_x64-setup.exe`
   exists and is newer than every file in `src`, `src-tauri\src`,
   `src-tauri\installer`, `src-tauri\capabilities` and `src-tauri\icons`, and
   than `tauri.conf.json`, `Cargo.toml` and `package.json`. Check that the
   release exe's `VersionInfo` shows the new version.
5. **Tests:** run them yourself (Rust on PATH). Run `cargo test` in
   `src-tauri` in the background, with `npm test` and `npm run check` in the
   foreground. Compare the counts with the report.
6. **The user's system is untouched.** Read through WMI (see
   `/tickpane-test-rig`), never `Get-ItemProperty`:
   - the real Run value "Tickpane" points at the installed copy
     (`InstallLocation` of the uninstall entry);
   - the StartupApproved note is on;
   - no "Tickpane (mock API)" or test values are left;
   - the uninstall entry has the expected version;
   - `cmdkey /list` still shows the target "Tickpane: Todoist API token"
     (names only);
   - no leftover test folders (`.installer-test`,
     `%LOCALAPPDATA%\Tickpane Installer Test`,
     `com.bostan7.tickpane.installer-test`) or test shortcuts, and no
     `Tickpane test <name> (mock API)` entries or Run value of this checkout
     left (`tools\rig.ps1 stop -Clean` removes them);
   - which tickpane processes run, and from where (test copies of other
     checkouts may run: leave them alone).
7. **README:** it carries the "not affiliated with Doist" line, the new
   features, the current version and install or update steps that match the
   installer.
8. **Personal data:** the diff and new files contain no Windows user name or
   user folder, no email address and no 40-character hex string.
9. **Report to the user:**
   - where the setup file is, and how to install or update;
   - a numbered test list for their own account;
   - the decisions;
   - what was not verified;
   - whether their copy is stopped.

## B. Before a commit (only when the user asked for it)

- Run `ecc:rust-review` on the Rust changes and `code-review` on the whole
  diff. Report the findings; fix only with the user's agreement.
- Where the commit goes:
  - a milestone that ran alone: straight onto `main`;
  - a milestone of a parallel wave: onto its own branch in its worktree. It
    is merged into `main` only when the user asks. The first of the wave to
    finish merges first; the other then merges `main` into its branch,
    reruns the three suites and the mock run, and rebuilds its setup file,
    and the user tests that before it is merged in turn.
- Commit with a message that names the milestone. Pass the message through a
  file. The author is the GitHub no-reply address (`git config user.email`).
  No build output may be tracked (`target/`, `dist/`, `.installer-test/`,
  `.tickpane-test/`).
- Never stash, reset or switch the branch of another session's checkout.
- Re-check step A8 on the staged diff (`git diff --cached`).

## C. Before a push (only when the user said to push)

- Run `security-review` on the commits that are waiting.
- `git log origin/main..main` must show only the expected commits, with the
  no-reply address as author on each. A wave's branches are pushed only if
  the user says so; what goes up normally is `main` after the merges.
- No 40-character hex string on an added line; no tracked file names the
  user folder or an email provider; the tree is clean.
- Push, then confirm that `main` and `origin/main` match. Record it in the
  project-state memory note.
