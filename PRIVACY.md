# Privacy policy

Tickpane is a Windows desktop to-do widget. This policy was last updated on
2026-11-25 and applies to Tickpane 1.0.0 and later. The full list of files and
entries is in [docs/data-and-privacy.md](docs/data-and-privacy.md).

> Tickpane is an independent project. It is not created by, affiliated with, or
> supported by Doist, the makers of Todoist. It is also not affiliated with or
> endorsed by Notion, Google, Microsoft or the makers of Obsidian.

## The short version

- Tickpane has no accounts of its own, no analytics and no telemetry. It sends
  no usage data, no crash report and no log to anyone.
- Your tasks stay in the service you chose. Tickpane talks only to that
  service, and keeps a copy on your PC for when you are offline.
- With "On this PC", your tasks are in a text file and nothing leaves your PC
  (unless you keep the folder in OneDrive or Dropbox, which then sync it).
- Tokens are kept in Windows Credential Manager, never in a file.
- The only other thing Tickpane contacts is GitHub, to look for a new version.
  You can switch that off.

## What is stored on your PC

- **Secrets:** API tokens, the Google OAuth client and refresh token, and the
  Microsoft app registration and refresh token, in Windows Credential Manager.
- **Settings and choices** (not secret): `%APPDATA%\com.bostan7.tickpane`,
  including the folder of your notes and installed skins.
- **Copies for offline use**, in `%LOCALAPPDATA%\com.bostan7.tickpane`: your
  tasks, calendar events, changes waiting to be sent, reminders already shown,
  the focus task, and the done history. These are plain text and hold task
  names, so they are as private as your account is. They are never put in the
  log, the diagnostics report or a backup (a backup holds settings, skins and
  choices only).
- **A log** of times, kinds of events, ids and counts, capped at three files
  of 256 KB. It never holds a token, a secret, a task name, a note or your user
  folder.
- **The update state:** when Tickpane last looked for an update and the last
  version it told you about.

**Copy diagnostics** in Settings copies a report to your clipboard. It has
versions, counts and warnings, and no task names or secrets. Nothing is sent;
you decide whether to paste it anywhere.

Uninstalling removes the program. Tick **Delete the application data** to
remove the settings, copies and tokens too. Your own notes are never deleted.

## What is sent, and to whom

Tickpane sends data only to the services you connect, and only what is needed
to show and change your tasks:

- **Todoist, Notion, Google Tasks, Microsoft To Do:** your tasks, and the
  changes you make to them (adding, ticking, renaming, rescheduling). Read
  from and written to the service you chose.
- **Google Calendar:** events are read. If you allow it at sign-in, the events
  you add, change or delete in the widget (name, day, times and calendar) are
  sent, marked so that Google sends no invitation or update to anyone.
- **Outlook Calendar:** events are read only.
- **Google and Microsoft sign-in:** the sign-in uses your own client or app
  registration. Microsoft's ID token is read only for the directory ID, to tell a
  personal account from a work or school one; your name and e-mail address are
  not asked for.

Nothing is sent to the author of Tickpane or to anyone else.

Tickpane's windows are drawn by Microsoft Edge WebView2, a part of Windows.
Its pages load nothing from the internet. WebView2 itself, like Microsoft
Edge, may contact Microsoft on its own (for example to keep itself up to
date); that is Windows' doing, not Tickpane's, and Windows' own privacy
settings apply to it.

## The update check

With **Check for updates automatically** on (it is on to begin with), Tickpane
asks GitHub for
`https://github.com/bostan7/tickpane/releases/latest/download/latest.json`
when it starts and about once a day. It is a plain GET request. GitHub sees your
IP address and the user agent `tauri-plugin-updater/2.12.0`. Nothing about you,
your tasks or your accounts is sent.

When you click **Install and restart**, Tickpane downloads the setup file from
the same release on GitHub, checks its signature, and installs it. It does
nothing else with GitHub.

You can switch the automatic check off in Settings → Updates; **Check now**
then still works when you press it. A copy built from source without the
update key never checks for updates. GitHub has its own privacy statement for
what it keeps about requests it receives.

## Children

Tickpane is a general-purpose tool and collects nothing about anyone, children
included.

## Changes and questions

If this policy changes, the new text and date will be in this file and in the
[changelog](CHANGELOG.md). For questions, open an issue on
[GitHub](https://github.com/bostan7/tickpane/issues) without putting anything
private in it. For anything sensitive, see [SECURITY.md](SECURITY.md).
