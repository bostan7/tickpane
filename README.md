<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/tickpane-lockup-dark.png">
    <img src="docs/brand/tickpane-lockup.png" width="600" alt="Tickpane, a to-do list widget for the Windows 11 desktop">
  </picture>
</p>

<h3 align="center">Your to-do list on the Windows desktop.<br>Beneath your windows, never over them.</h3>

<p align="center">
  Tickpane is a free, open-source to-do widget for Windows 11. It shows your tasks from Todoist, Notion, Google Tasks, Microsoft To Do or a plain Markdown file on your PC, with your Google or Outlook calendar beside them.<br>
  <b>No account needed:</b> choose "On this PC" and Tickpane keeps your tasks in one text file.
</p>

<p align="center">
  <a href="https://github.com/bostan7/tickpane/releases/latest"><img alt="Download Tickpane for Windows (free)" src="https://img.shields.io/badge/Download%20for%20Windows-free-1D4ED8?style=for-the-badge&labelColor=2F7BFF" width="315"></a>
</p>

<p align="center">
  <a href="https://bostan7.github.io/tickpane/">Website</a> · <a href="docs/install.md">Install guide</a> ·
  <a href="docs/using.md">How to use it</a> ·
  <a href="docs/sources.md">Connect your tasks</a> ·
  <a href="docs/skins.md">Make a skin</a> ·
  <a href="docs/troubleshooting.md">Troubleshooting</a>
</p>

<p align="center">
  <a href="https://github.com/bostan7/tickpane/releases/latest"><img alt="The latest release" src="https://img.shields.io/github/v/release/bostan7/tickpane?label=release&color=2F7BFF"></a>
  <a href="https://github.com/bostan7/tickpane/actions/workflows/ci.yml"><img alt="Tests on the main branch" src="https://img.shields.io/github/actions/workflow/status/bostan7/tickpane/ci.yml?branch=main&label=tests"></a>
  <img alt="Windows 11" src="https://img.shields.io/badge/Windows-11-0078D4">
  <a href="LICENSE"><img alt="Licence: MIT" src="https://img.shields.io/badge/licence-MIT-22C55E"></a>
  <a href="PRIVACY.md"><img alt="No telemetry" src="https://img.shields.io/badge/telemetry-none-22C55E"></a>
  <img alt="Built with Tauri 2, Rust and Svelte 5" src="https://img.shields.io/badge/Tauri%202%20·%20Rust%20·%20Svelte%205-24C8DB?logo=tauri&logoColor=white">
</p>

<p align="center">
  <img src="docs/gifs/desktop-under-windows.gif" width="860" alt="The whole Windows desktop with Tickpane at the top right: a browser window opens and is dragged over part of the widget, which stays behind it; Show desktop then clears the window and the widget is still there">
</p>

<p align="center">
  <sub>Free and open source. If Tickpane is useful to you, a star on GitHub helps other people find it.</sub>
</p>

## Why Tickpane

- **It never covers your work.** The widget is pinned just above the desktop
  icons, behind every window. Press <kbd>Win</kbd>+<kbd>D</kbd> and your list is
  there.
- **One key away.** <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd> adds a task from
  any program. <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>W</kbd> brings the list in
  front for a look, and puts it back when you are done.
- **No account needed.** At first start, "On this PC" keeps your tasks in one
  text file, `Tickpane.md`, in a `Tickpane` folder in your Documents. Open it in
  Notepad or any text editor; Obsidian is only an option.
- **Your tasks stay where they are.** Todoist, Notion, Google Tasks, Microsoft To Do or your
  notes remain the only place your tasks are kept. Tickpane sends every change there and keeps
  only a copy for when you are offline.

## On your desktop

**Add a task from any program.** <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd> opens
quick add over whatever you are doing, and the task is in your list at once.

<p align="center">
  <img src="docs/gifs/desktop-quick-add.gif" width="860" alt="The whole desktop with a browser in front: Ctrl+Alt+T opens quick add, Pick up the parcel today 10pm #Home is typed, it says Added to Home, Today 10:00 PM, and the task appears in the widget's Today list">
</p>

**Peek past your windows.** <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>W</kbd> brings the
list in front of a full-screen window; tick something off, and it goes back.

<p align="center">
  <img src="docs/gifs/desktop-peek.gif" width="860" alt="A browser fills the screen; Ctrl+Alt+W brings the widget in front, Review the quarterly report is ticked off with an Undo bar, and Esc sends the widget back behind the browser">
</p>

## Features

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/gifs/quick-add.gif" alt="The quick add box: a task is typed, Enter is pressed, and it says Added to Home, Tomorrow 10:00 AM, P2"><br>
      <b>Add from anywhere.</b> Type <code>Call dentist tomorrow 9am #Personal p1</code>
      and Todoist's Quick Add reads the date, project and priority.
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/compact.png" alt="The widget folded by Compact: Today, 7 tasks, 2 overdue, 3 done"><br>
      <b>Compact.</b> Fold the widget to one line with today's counts.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/gifs/open-task.gif" alt="A task opens in place, showing its description and three subtasks, and one subtask is ticked off"><br>
      <b>Open a task in place.</b> Its notes, links and subtasks unfold right under
      it, with <b>Open in Todoist</b> one click away.
    </td>
    <td width="50%" valign="top">
      <img src="docs/gifs/done-today.gif" alt="The done today count opens the list of completed tasks, one is restored, and the widget goes back to the tasks"><br>
      <b>Done today.</b> See what you finished, anywhere you finished it, and
      restore a task ticked by mistake.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/reminder.png" alt="A Tickpane reminder: Call the dentist for a check-up, 8:25 PM, Personal, with Done and Snooze 10 min"><br>
      <b>Reminders.</b> Windows notifications for tasks with a time, with
      <b>Done</b> and <b>Snooze</b>, and one calm summary after sleep.
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/skins.png" alt="The widget in three skins side by side: Midnight, Paper and High contrast"><br>
      <b>Make it yours.</b> Skins, glass opacity, width, text size, your own
      hotkeys, start with Windows.
    </td>
  </tr>
</table>

Also: six views (Today, Timeline, Upcoming, All projects, a project, a Todoist
filter),
reschedule and edit in place, drag a task to another day, move everything
overdue to today in one go, search every task (offline too), a focus task with
a timer, full keyboard control while peeking, and an offline copy when the
internet drops.

<details>
<summary><b>More: the Timeline, a morning summary, done history, calendar events, offline changes, backups, diagnostics and several monitors</b></summary>

<br>

- **Timeline.** Today on one time axis: your events and your tasks with a time,
  in order, with the free time between them and a line for now. All-day items
  and overdue tasks sit above it. Every task action works there as it does in
  Today.
- **Morning summary.** One quiet notification a day, at a time you choose, such
  as "Today: 4 tasks, 2 events". It is made on your PC. You can switch it off.
- **Done history.** A strip of the last seven days over Done today, a click on
  a day to see what you finished, and a streak of days in a row. It is kept on
  this PC only.
- **Add and change calendar events.** Add an event from the add box or quick
  add, change, move or delete it from its details, drag it to another day, or
  block time for a task. Tickpane changes only your own events without guests,
  on calendars you own, and never sends an invitation or an update. Leave one
  box unticked at sign-in and the calendar stays read only. Outlook events are
  always read only.
- **Changes made offline are kept.** Tick, add or edit a task with no internet
  and it shows at once, with a small clock and "2 waiting to send" at the
  bottom. Everything is sent in order when your service is back, even after a
  restart, and nothing newer is overwritten.
- **Back up and restore.** One file holds your settings, Notion mapping,
  calendars and skins. It never holds a sign-in or a token.
- **Diagnostics without telemetry.** A log stays on your PC, and **Copy
  diagnostics** in Settings gives you a report with no task names and no
  secrets to paste into a bug report. Nothing is ever sent for you.
- **Several monitors.** The widget remembers its place for each arrangement of
  monitors and comes back to it, and moves to the main monitor if its own is
  unplugged.

</details>

## Install

1. Download the setup file, `Tickpane_<version>_x64-setup.exe`, from the
   [latest release](https://github.com/bostan7/tickpane/releases/latest).
2. Run it. It installs for your Windows account only, with no administrator
   rights, and can start Tickpane with Windows.
3. Tickpane asks "Where should Tickpane keep your tasks?". Press **Keep my
   tasks on this PC** and you are done: no account, no internet needed. Or use an
   account: paste your Todoist API token, or set up
   [Notion, Google or Microsoft](docs/sources.md). You can also choose another
   [folder of Markdown notes](docs/markdown.md), such as an Obsidian vault.

<details>
<summary><b>Windows says "Windows protected your PC"</b></summary>

<br>

The setup file is not code-signed yet, so Windows SmartScreen may stop a
downloaded copy. Click **More info**, check that the app is
`Tickpane_<version>_x64-setup.exe` from "Unknown publisher", and click **Run
anyway**. If Smart App Control is on, Windows blocks unsigned programs entirely.
See the [install guide](docs/install.md#windows-protected-your-pc) for details.

</details>

**Updates.** Tickpane checks for a new version about once a day and installs it
only when you click **Install and restart** in Settings. Your settings, tasks and
connections are kept. You can switch the check off
([Updates in Settings](docs/settings.md#updates), [what is
sent](PRIVACY.md#the-update-check)). Everything about installing, updating and
uninstalling is in the [install guide](docs/install.md).

## Works with

| Source | What you get | Setup |
| --- | --- | --- |
| **Todoist** | Everything: projects, labels, priorities, times, repeating tasks, subtasks, filters, Quick Add | Paste your API token |
| **Notion** | A database of your choice as a task list, mapped by its properties | [Create an integration](docs/sources.md#using-notion) |
| **Google Tasks** | Your task lists, notes and subtasks | [Sign in with your own Google client](docs/sources.md#using-google-tasks-and-calendar) |
| **Microsoft To Do** | Your To Do lists, due dates, Important, notes and steps | [Sign in with your own Microsoft app registration](docs/sources.md#using-microsoft-to-do-and-outlook) |
| **On this PC** (Markdown notes) | The `- [ ]` tasks in a text file, `Documents\Tickpane\Tickpane.md`, made for you in one click, or in any folder of notes, such as an Obsidian vault, in the Tasks plugin's format. **No account** | [Keep my tasks on this PC](docs/markdown.md#keeping-your-tasks-on-this-pc), or choose another folder (try a copy first) |
| **Google Calendar** | Today's and the week's events beside your tasks, and the Timeline. You can add and change your own events without guests, if you allow it at sign-in; everything else is read only | Same Google sign-in |
| **Outlook Calendar** | Your Outlook events beside your tasks and in the Timeline, read only | Same Microsoft sign-in |

One task source at a time, or several together: connect a second source and
switch on **Show its tasks** on its card in Settings. The widget then shows all
their tasks in one list, each marked with its source, and **New tasks go here**
says where a new task is added. Nothing is moved or copied between sources (see
[Showing several sources at once](docs/sources.md#showing-several-sources-at-once)).
"On this PC" has dates only (no
times of day) and no calendar of its own; see its
[limits](docs/markdown.md#good-to-know-about-on-this-pc). For Notion, Google Tasks, Microsoft To Do and
Markdown notes, which do not read the text of a new task, Tickpane reads a day,
p1 to p4, `#project` and `@label` from what you type and previews it
([how](docs/using.md#typing-a-task-dates-priority-project-and-labels)). The full comparison is in
[what each source can do](docs/sources.md#what-each-source-can-do).

## Skins

<p align="center">
  <img src="docs/gifs/skins.gif" width="380" alt="The widget switching through the Midnight, Paper, High contrast and Default skins">
</p>

Four skins come built in: Default, Midnight, Paper and High contrast. A skin is
a single `.tickpane-skin.json` file with colours, glass, font and spacing, and
no code, so anyone can make one and share it. Drop it on the settings window to
install it. **[How to make a skin →](docs/skins.md)**

## Keyboard

| Keys | What they do |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd> | Add a task from any program |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>W</kbd> | Peek: bring the list in front, then <kbd>Esc</kbd> to put it back |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move through tasks while peeking |
| <kbd>Space</kbd> / <kbd>Enter</kbd> | Complete the task, with <kbd>Ctrl</kbd>+<kbd>Z</kbd> to undo |
| <kbd>→</kbd> <kbd>←</kbd> | Open or close a task |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search your tasks |
| <kbd>D</kbd>, <kbd>Alt</kbd>+<kbd>↓</kbd> <kbd>↑</kbd> | Move the task to another day |
| <kbd>F</kbd> | Make the task the focus task, with a timer |

Both hotkeys can be changed or switched off in Settings.

## Documentation

- [Installing, updating and uninstalling](docs/install.md)
- [Sources: Todoist, Notion, Google and Microsoft](docs/sources.md)
- [On this PC: Markdown notes and Obsidian](docs/markdown.md)
- [Using Tickpane](docs/using.md): the widget, views, the Timeline, tasks,
  calendar events, moving tasks, search, focus and timer, done today and the
  week, quick add, peeking, reminders
- [Settings and hotkeys](docs/settings.md)
- [Making a skin](docs/skins.md)
- [Where your data is kept](docs/data-and-privacy.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Building, testing and how the desktop pinning works](docs/development.md)
- [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md), [Code of Conduct](CODE_OF_CONDUCT.md)
- [Security policy](SECURITY.md), [Privacy policy](PRIVACY.md)

## Privacy

Tickpane sends nothing anywhere except to the service you chose: Todoist,
Notion, Google or Microsoft (and the calendar events you add or change go to Google
Calendar), and to GitHub when it looks for a new version (no data about you; you can
switch it off). With "On this PC", nothing leaves your PC (unless you keep the
folder in OneDrive or Dropbox), and no account or internet is needed. Tokens live in
Windows Credential Manager, never in a file.
Tickpane has no accounts of its own, no analytics and no telemetry.
[Where everything is kept →](docs/data-and-privacy.md) · [Privacy policy](PRIVACY.md)

## Contributing

Bug reports, ideas, new skins and pull requests are welcome. Start with
[CONTRIBUTING.md](CONTRIBUTING.md). You do not need a Todoist, Notion, Google or
Microsoft account to work on Tickpane: mock services stand in for them
([testing without a real account](CONTRIBUTING.md#testing-without-a-real-account)).
To report a security problem, see [SECURITY.md](SECURITY.md).

## Building from source

Requirements: Windows 11, Node 24, Rust 1.89 (MSVC), the Microsoft C++ Build
Tools and WebView2.

```
npm ci
npm run tauri dev      # run it
npx tauri build        # build the setup file
```

`npm run tauri dev` starts a copy that talks to the real services, so an
account you connect in it is your real one. To try Tickpane with test data
instead, run `tools\rig.ps1 start -Build`: it starts mock services and a test
copy wired to them.

Tests, the mock services that let you try Tickpane without a real account, and
how the pinning works are in [docs/development.md](docs/development.md); how to
help is in [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

MIT. See [LICENSE](LICENSE). Setup is built by Tauri's bundler (MIT or
Apache-2.0) from its NSIS template, with NSIS (zlib licence) and Tauri's
`nsis_tauri_utils` plugin.

Tickpane contains open-source code from other projects. Setup installs their
licences and notices as `THIRD-PARTY-NOTICES.md` beside the program, and every
release has the same file attached; it is written afresh at each build.

> Tickpane is an independent project. It is not affiliated with, endorsed by, or
> sponsored by Doist, the makers of Todoist. It is also not affiliated with or
> endorsed by Notion, by Google, which makes Google Tasks and Google Calendar,
> by Microsoft, which makes Microsoft To Do and Outlook, or by the makers of
> Obsidian.
