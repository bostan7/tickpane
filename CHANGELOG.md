# Changelog

All notable changes to Tickpane are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the version
numbers follow [Semantic Versioning](https://semver.org/).

Versions 0.7.0 to 0.19.0 were installed by hand from a setup file. From 1.0.0
on, Tickpane can update itself.

## [1.0.2] - 2026-12-31

### Fixed

- A task completed, restored from Done today and completed again within ten
  minutes was missing from Done today, the count at the bottom and the done
  history. So was the earlier of two completions of a repeating task when the
  later one was restored. A restore now takes back only its own completion.
- Markdown notes: a task ticked in Obsidian could count twice for that day in the
  week strip when its note was changed the next morning, for example when a
  repeating task was ticked again or renamed, or the done line was moved, also
  into another note. A completion now stays the same one, with the time it was
  first given.
- Calendar events could stay at an older state until their next change after
  choosing calendars, signing in or signing out. The newest state now always
  arrives last.

### Changed

- Updated the libraries Tickpane is made with: `serde` 1.0.230, `serde_json`
  1.0.157, `tokio` 1.54.2, and Vite 8.4.4 with its tools.

## [1.0.1] - 2026-12-23

### Fixed

- A filter view could keep an older answer, or stay on "Running filter…", when
  two answers crossed, for example when a task was completed and another filter
  chosen at the same moment. The newest answer now always arrives last and stays.
- The done history (the week strip and the streak) could miss a completion, or
  lose today's newest ones, until Done today was read again.
- When completing the focus task fails later, because the service refuses it or
  after it waited offline, the focus now comes back with the task.
- Dragging a task over **Tomorrow** at the top of the list no longer lights
  Upcoming's Tomorrow heading too, nor the other way round.
- Markdown notes: a repeating task completed in Tickpane no longer shows twice in
  Done today when its next line is renamed in Obsidian the same day.
- Markdown notes: Done today did not open when the same repeating task had been
  ticked more than once in Obsidian on one day. Each completion is now listed.
- Markdown notes: clearer words when a completion cannot be restored from the
  widget, and when Windows does not let Tickpane open a note to change it.
- `THIRD-PARTY-NOTICES.md` now carries the licence of Microsoft's WebView2
  loader, which is part of the program.

### Changed

- Updated the libraries Tickpane is made with: `uuid` 1.29.3, `cookie` 0.18.3 (a
  security fix in its encrypted cookies, which Tickpane does not use), Svelte
  5.59.2, Vite 8.4.0 and their tools.

## [1.0.0] - 2026-12-04

### Added

- Automatic updates. Tickpane checks GitHub for a new version when it starts
  and about once a day, and tells you with one quiet notification. It installs
  only when you click **Install and restart** in Settings → Updates. The setup
  file is checked against a signature made with a key only the maintainer
  holds. A switch, **Check for updates automatically**, turns the daily check
  off, and **Check now** works either way. See
  [Updates](docs/settings.md#updates) and [PRIVACY.md](PRIVACY.md).
- GitHub Actions: a check on every push and pull request, and a release
  workflow that builds the setup file and makes a draft release for the
  maintainer to look at and publish.
- Repository files for an open-source project: this changelog,
  `CONTRIBUTING.md`, `SECURITY.md`, `PRIVACY.md`, `CODE_OF_CONDUCT.md`, issue
  forms (bug, feature, share a skin) and a pull request template.
- `THIRD-PARTY-NOTICES.md` in the install folder, and attached to each
  release: the licences and notices of the open-source code in Tickpane,
  written afresh at every build.
- Dependabot pull requests for GitHub Actions, npm and cargo updates (no
  major versions, and none for Tauri, which is held at one version).

### Changed

- Programs built on your own PC no longer carry the names of the folders they
  were built in, such as your user folder.
- The documentation covers updating, the update check, continuous
  integration and how a release is made.

### Fixed

- Hiding a source in Settings could lose a change made while it was being
  hidden. The source is now hidden only when nothing is waiting to be sent; if
  something still is, Tickpane says so and leaves the source as it was.

## [0.19.0]

### Added

- Show the tasks of two or more connected sources side by side (Settings →
  Source), with one of them chosen as the place new tasks go. Each task shows
  its source; with several shown, the add box and quick add let you choose the
  target.
- Backups hold which sources are shown and the default. A restore shows only
  the sources connected on that PC.
- Five source colours in skins.

### Changed

- Each source syncs on its own, with its own back-off, offline queue and copy,
  so one source being offline or signed out shows only its own notice.
- With one source shown, Tickpane reads and behaves as in 0.18.0.

## [0.18.0]

### Added

- Microsoft To Do as a fifth task source: lists as projects, due dates,
  Important as priority 1, notes, steps as subtasks, done today and the
  offline queue. Moving a task to another list is not possible; Microsoft has
  no way for an app to do it.
- Outlook Calendar events, read only, beside your tasks, merged with Google's
  in Today, Upcoming and the Timeline.
- Sign-in with your own Microsoft app registration, with no client secret.

## [0.17.0]

### Added

- The Timeline view: today's events and timed tasks on one time axis, with
  free time and a line for now.
- A morning summary: one quiet notification a day, at a time you choose.
- Done history: a strip of the last seven days over Done today, and a streak.
  It is kept on this PC only.
- Adding, changing, moving, dragging and deleting your own Google Calendar
  events without guests, on calendars you own, if you allow it at sign-in.
  Tickpane never sends an invitation or an update to guests.

## [0.16.0]

### Added

- A first start that asks where to keep your tasks, with **Keep my tasks on
  this PC** first: one click makes a `Tickpane` folder in Documents with a
  `Tickpane.md` file. No account and no internet needed. Existing installs
  keep their source and never see the question.

## [0.15.0]

This version is milestone 13. It was built beside 0.14.0 and merged on top of
it, so it carries the 0.14.0 changes too.

### Added

- Search over the tasks the widget already has (Ctrl+F), which works offline.
- Dragging a task to another day, with `D` and Alt+Down/Up from the keyboard,
  and Undo for a move.
- A focus task shown above the list, with a timer.
- Ten more skin colours.

## [0.14.0]

### Added

- A folder of Markdown notes, such as an Obsidian vault, as a task source:
  the `- [ ]` lines in the Tasks plugin's format. A change rewrites only the
  bytes of its own line, and is refused when the line cannot be found again.
- A quick-add parser for Notion, Google Tasks and Markdown notes, which reads a
  day, priority, `#project` and `@label` from the text and shows what it made
  of it before you press Enter.

## [0.12.0]

### Added

- Changes made offline wait in a queue, show at once with a small clock, and
  are sent in order when the service is back, even after a restart. A field
  changed elsewhere in the meantime is not overwritten.
- A local log, and **Copy diagnostics** in Settings, with no telemetry.
- The widget remembers its place for each arrangement of monitors, and
  follows changes of scaling.
- Back up and restore of settings, skins, the Notion mapping and calendar
  choices.

## [0.11.0]

### Added

- Google sign-in with your own OAuth client, Google Tasks as a third source,
  and Google Calendar events beside your tasks (read only at this point).

## [0.10.0]

### Added

- A source interface in the core, so Tickpane can read from more than one
  service, and Notion as a second source (a database of your choice, mapped
  by its properties).

### Changed

- Todoist sends the same requests as before.

## [0.9.0]

### Added

- Skins: a single data-only `.tickpane-skin.json` file with colours, glass,
  font and spacing. Four are built in: Default, Midnight, Paper and High
  contrast. See [Making a skin](docs/skins.md).

### Fixed

- A start-up race that could leave the widget on "Loading your tasks".

## [0.8.0]

### Added

- Reminders as Windows notifications for tasks with a time, with **Done** and
  **Snooze**, and one summary after sleep.
- Done today: a count and a list of the tasks you finished, with **Restore**.

## [0.7.0]

### Added

- A setup file made by Tauri's NSIS bundler: for your Windows account only, no
  administrator rights, with a **Start Tickpane with Windows** box, and an
  entry among the installed apps.
- A full README, and screenshots.

## Milestones 1 to 6 (before 0.7.0)

These were committed one by one between 2026-11-09 and 2026-11-11 with the
version 0.1.0 and no separate numbers, and had no setup file. 0.13.0 does not
appear in the history either: that milestone was merged as 0.15.0.

- **1.** The widget pinned just above the desktop icons, behind your windows,
  with a tray icon, lock and placement.
- **2.** Todoist tasks in five views, with an offline copy.
- **3.** Complete (with Undo), add, reschedule and edit from the widget.
- **4.** A global hotkey and the quick-add box.
- **5.** A settings window, start with Windows, glass opacity, width, text size
  and compact mode.
- **6.** A peek hotkey, keys in the list, and tasks that open in place.

[1.0.2]: https://github.com/bostan7/tickpane/releases/tag/v1.0.2
[1.0.1]: https://github.com/bostan7/tickpane/releases/tag/v1.0.1
[1.0.0]: https://github.com/bostan7/tickpane/releases/tag/v1.0.0
