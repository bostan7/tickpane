# Security policy

## Reporting a vulnerability

Please report a security problem **privately**. Do not open a public issue,
and do not post it in a discussion or a pull request.

Use GitHub's private vulnerability reporting: open the repository's **Security**
tab and choose **Report a vulnerability**, or go straight to
<https://github.com/bostan7/tickpane/security/advisories/new>.

Please include:

- the Tickpane version (Settings shows it) and your Windows version,
- what you found and what an attacker could do with it,
- the steps to reproduce it, or a small proof of concept,
- anything you know about a fix.

Never put a real token, client secret or signing key in a report. If the
report needs one to make its point, use a test value and say so.

This is a one-person project, so replies may take a few days. I will confirm
that I received the report, tell you what I decide, and credit you in the fix
if you want that.

## Supported versions

Only the latest release is supported. Fixes are made in a new release; update
to it (Tickpane can do that for you from Settings → Updates).

## What is in scope

- The app: how it handles tokens and sign-ins in Windows Credential Manager,
  the loopback listeners used for Google and Microsoft sign-in, the links it
  opens, the way it reads skin and backup files, and what it writes to your
  Markdown notes.
- The installer and uninstaller.
- The updater: the check, the download and the signature check.
- The release workflow, and anything in the repository that could lead a user
  to run code that is not Tickpane's.

Problems in Todoist, Notion, Google, Microsoft, Windows, Tauri or other
dependencies belong to their own projects, though I want to hear about it if
Tickpane uses one in an unsafe way.

## What counts

Examples of what I would treat as a vulnerability:

- a token, secret or sign-in readable by another program or written to a file,
  the log or the diagnostics report;
- a way to make the update check accept an update that was not signed with the
  maintainer's key, or to install an older version;
- a way for a web page or another program on the PC to use the sign-in
  listener or to make Tickpane open something it should not;
- a way for a task, note, skin or backup file to run code, or to make Tickpane
  change a file outside what it is meant to write.

## How updates are protected

- Every update is signed with a minisign key. Only the maintainer holds the
  private key. The public half is built into the program.
- Tickpane installs an update only when you click **Install and restart**.
- The version is bound into the signature, so an old signed setup cannot be
  offered as a new version, and a downgrade is never offered.
- Tickpane downloads only from this repository's releases at
  `https://github.com/bostan7/tickpane/releases/`, and refuses any other
  address before fetching anything.
- A copy built without the update key never checks for updates.

The details of what is sent are in [PRIVACY.md](PRIVACY.md).
