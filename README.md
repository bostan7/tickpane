# Tickpane

A small to-do widget that lives on the Windows desktop, behind your windows, and
shows the tasks you keep in Todoist.

> Tickpane is an independent project. It is not affiliated with, endorsed by, or
> sponsored by Doist, the makers of Todoist.

## Status

Milestone 6. The widget is pinned to the desktop, shows your open Todoist tasks
in five views, and lets you tick tasks off, add them and edit them. A hotkey,
Ctrl+Alt+T, opens a small box for adding a task from anywhere in Windows, and a
second one, Ctrl+Alt+W, brings the widget in front of your windows for a look,
with the keyboard on your list. A task opens in place to show its description,
its subtasks, which you can tick off there, and a link to it in Todoist. A
settings screen changes both hotkeys, the look and size of the widget and
whether it starts with Windows, and disconnects the account. An installer comes
in a later milestone; until then Tickpane is run from the built executable.

## Connecting your account

1. In Todoist, open **Settings → Integrations → Developer** and copy your API token.
2. Paste it into the widget and press **Connect**.

Todoist is the only source of truth. The widget asks it for changes about every
45 seconds, when you click the widget, and when you press Refresh, so a task
added from another app or an AI chat appears within a minute.

Where things are kept on your PC:

| What | Where |
| --- | --- |
| API token | Windows Credential Manager, entry "Tickpane: Todoist API token" |
| Last known tasks (plain text, for offline use) | `%LOCALAPPDATA%\com.bostan7.tickpane\cache.json` |
| Position, lock state, last view and the settings | `%APPDATA%\com.bostan7.tickpane\settings.json` |
| "Start with Windows", while it is on | Registry, `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`, value "Tickpane" |

To disconnect, open **Settings…** from the tray menu and press **Disconnect…**
under "Account". After you confirm, the token is removed from
Credential Manager, the copy of your tasks is deleted from this PC, and the
widget goes back to its connect screen. Nothing changes in Todoist. A task you
ticked a moment before is still sent first.

## Views

Click the title at the top of the widget to switch. The last view is remembered.

- **Today**: tasks due today, with overdue tasks listed first in red.
- **Upcoming**: overdue, then today and the next six days by day, then tasks with no date.
- **All projects**: every open task grouped by project; click a project to fold it.
- **A project**: one project, split by its sections.
- **A filter**: any saved filter, or a Todoist filter query you type (for example `p1 & today`).

Project views list top-level tasks and show how many open subtasks each has;
open a task to see them (see "Opening a task" below).

When Todoist cannot be reached the widget keeps showing the last tasks it
received, with "offline · last updated HH:MM" at the bottom.

Resting the pointer on the tray icon shows how much is due, for example
"Tickpane · 4 today, 1 overdue". It counts what the Today view lists, whichever
view is showing, and follows your tasks as they change.

## Working with tasks

Every change is sent to Todoist, which stays the only place your tasks live.
The widget shows the change at once and then corrects itself from Todoist's
answer.

- **Complete**: click the circle in front of a task. The task leaves the list
  straight away and an **Undo** bar shows for five seconds. Todoist is told
  only when that time is up, or when you quit, or when Windows shuts down or
  you sign out. A repeating task moves to its next date instead of
  disappearing. If Todoist cannot be reached, the task comes back with a
  short message.
- **Add**: press **+** at the top and type the task as you would in Todoist's
  Quick Add, for example `Call dentist tomorrow 9am #Personal p1 @phone`.
  Todoist reads the date, project, priority and labels out of the text, and
  the widget says what it made of it. Enter adds the task, Esc closes the box.
- **Reschedule**: point at a task and press the calendar button, then
  **Today**, **Tomorrow**, **Next week** (the coming Monday), **Pick date** or
  **No date**. The time of day and any repeat rule are kept.
- **Move everything overdue to today**: where overdue tasks are listed (the
  Today and Upcoming views), press **Move to today** in the "Overdue" heading.
  It asks first, "Move all 5 to today?", and nothing is sent until you press
  **Move**; **Cancel**, Esc or eight seconds of doing nothing take the question
  back. Each task moves the way the **Today** button moves one: its time of
  day and its repeat rule are kept. If Todoist does not move some of them,
  they stay under "Overdue" and a message that stays until you dismiss it
  names them and says why.
- **Edit**: point at a task and press the pencil, or double-click the task.
  You can change the name, date, time, priority and project. Nothing is sent
  until you press **Save** or Enter; Esc cancels. A time can be typed as
  `14:30`, `930` or `2pm`.

The buttons that appear when you point at a task can also be reached with Tab.

### Opening a task

A task opens in place, under its row: point at it and press the arrow (the
first of the buttons that appear), or click the small marks under its name
that say it has a description (three lines) or subtasks (a hook and a count).
The same arrow, or another click on the marks, closes it. Double-click still
edits the task, as before. One task is open at a time.

- **The description**, as you wrote it in Todoist. It is shown as text: the
  common Markdown marks (bold, italics, headings, list marks) are taken off,
  and web addresses and Markdown links that lead to one (`http` or `https`)
  can be clicked and open in your default browser. Pointing at a link shows
  where it goes. Nothing else becomes a link, and nothing in a description
  can change how the widget looks or behaves. A long description shows its
  first lines until you press **Show all**.
- **Repeats …**: the rule of a repeating task, such as "every weekday 9:30".
- **The subtasks**, at every level, in Todoist's order, each with its date.
  Tick one off with its circle: it goes the way any task goes, with the same
  **Undo** bar. To add or change subtasks, open the task in Todoist.
- **Open in Todoist** opens the task in the Todoist desktop app if it is
  installed, and otherwise in your browser at `app.todoist.com`.

## Adding a task from anywhere

Press **Ctrl+Alt+T** in any program. A small box opens above your windows, on
the monitor you are working on, with the cursor already in it. Type the task as
you would in Todoist's Quick Add and press **Enter**. The box says what Todoist
made of the text, for example "Added to Personal · Tomorrow 9:00 AM · P1",
closes by itself, and the keyboard goes back to the window you were in. The
task shows in the widget straight away.

- **Esc** closes the box and forgets what you typed. A click anywhere else
  closes it too, and keeps what you typed for the next time.
- If the task could not be added, the box stays open with your text and the
  reason. If you had closed it in the meantime, it comes back to tell you,
  without taking the keyboard away from what you are doing.
- If no account is connected, the box says so and points you to the widget.
- **Add a task…** in the tray menu opens the same box.
- If another program already uses the hotkey, Tickpane keeps running and says
  so at the bottom of the widget and in the tray menu. It takes the hotkey
  over as soon as the other program lets go of it.

## Peeking at your list

Press **Ctrl+Alt+W** in any program. The widget comes in front of your windows,
with the keyboard on your list, so you can look without pressing Win+D. A
folded (compact) widget opens out for as long as it is in front, and a widget
you hid from the tray shows for as long too. Tickpane asks Todoist for what
changed at the same time.

While it is in front, the keyboard works the list:

- **Up** and **Down** move between the tasks, and through the subtasks of an
  opened task; **Home** and **End** go to the first and the last.
- **Space** or **Enter** completes the task the keyboard is on. The **Undo**
  bar shows as usual, and **Ctrl+Z** brings the task back while it does.
- **Right** opens the task, **Left** closes it, or goes back up to the task a
  subtask belongs to.
- **Tab** reaches the buttons of the tasks, and everything else in the widget,
  as always.

It goes back behind your windows, and the keyboard back to the window you were
in, when you press **Esc** (an open editor, add box, menu or question closes
first), click anywhere else, or press **Ctrl+Alt+W** again. It also goes back
when you press Win+D (it then stays on the desktop, where Win+D shows it),
lock the screen, open quick add (which then opens over the window you were in),
open the settings, or when Explorer restarts. It never stays in front of your
work: the moment anything else has the keyboard, it goes back.

**Show in front** in the tray menu does the same as the hotkey.

### Changing the hotkeys

Open **Settings…** from the tray menu. Under "Hotkeys" there is a field for
each: **Quick add** and **Peek**.

- Click the field and **press the keys you want**, for example Ctrl+Alt+Y. The
  field shows the combination; **Enter** or **Set** puts it to use, and Esc or
  **Cancel** leaves the hotkey as it was. You can also **type** it, as
  `Ctrl+Alt+Y` or `ctrl + alt + y`.
- **Off** leaves Tickpane without that hotkey; the tray menu items still work.
  **Default** goes back to Ctrl+Alt+T for quick add and Ctrl+Alt+W for peeking.

The new hotkey works at once, and the old one is free for other programs
again. If a combination cannot be used, the screen says why, for example
"Ctrl+Alt+Y is in use by another program" or "Ctrl+Alt+T is the quick add
hotkey already", and the hotkey you had keeps working.

A combination is one key together with Ctrl, Alt, Shift or Win, of which at
least one must be Ctrl, Alt or Win. The key is a letter, a digit, F1 to F24, or
one of Space, Enter, Tab, Insert, Delete, Home, End, PageUp, PageDown, Up, Down,
Left and Right.

The screen warns you about two kinds of combination that work but may get in
your way:

- Windows treats the AltGr key as Ctrl+Alt. If AltGr with the key types a
  character on one of your keyboards, the hotkey takes that character away, and
  the screen says which: "On your Romanian keyboard, AltGr+E types “€”".
- A key with only Ctrl or only Alt, such as Ctrl+C, is a shortcut in most
  programs. As one of Tickpane's hotkeys it works everywhere, and those
  programs no longer get it.

Ctrl+Alt+W was chosen for peeking because AltGr+W types nothing on the
Romanian (Standard) and the UK English keyboards, where AltGr+L types "ł" and
AltGr+D "đ".

## Settings

**Settings…** in the tray menu opens the settings screen; so does the small
gear at the bottom of the widget. It is an ordinary window with a button in the
taskbar, because the widget itself lies behind every other window. It opens
beside the widget, so that both can be seen together. Every setting takes
effect at once and is remembered; there is no Save button and nothing needs a
restart.

The sliders change the widget on your desktop while you move them. If windows
cover the widget, press Win+D to see the desktop, then click "Tickpane
settings" in the taskbar.

- **Hotkeys**: see "Changing the hotkeys" above.
- **Glass opacity**: how dense the widget's glass is, from 20% (most of the
  desktop shows through) to 100% (a solid colour). 60% is how it starts.
  Windows itself draws the glass as a solid colour while energy saver is on,
  or while "Transparency effects" is off in its own settings; the screen says
  so when that is the case.
- **Width**: 280 to 800. The edge of the widget that is nearer the edge of
  the screen stays where it is. To move the widget or change its height,
  unlock it and drag, as before.
- **Text size**: Small, Normal, Large or Larger. Everything in the widget
  grows with the text, the buttons and the spacing too.
- **Compact**: folds the widget down to one line with its title and a count of
  the tasks in the view, such as "Today 6 tasks · 2 overdue". A click on the
  folded widget opens it again, and so does the arrow at its right end; the
  arrow at the top right of the open widget folds it. Whether it is folded is
  remembered. A widget in the top half of the screen folds up to where its
  title is, and one in the bottom half folds down towards the edge of the
  screen. While it is unlocked the folded widget is dragged by its bar, so
  then only the arrow opens it.
- **Start with Windows**: starts Tickpane when you sign in. It is for your
  Windows account only and needs no administrator rights. The switch shows
  what Windows really has registered, not what Tickpane remembers: if you
  switch Tickpane off in Task Manager's "Startup apps", the screen says so,
  and turning the switch on here switches it on there too. The entry holds the
  place of the program file that was running when you turned the switch on.
  If you later run Tickpane from another folder, the screen says that Windows
  starts another copy and offers **Start this copy instead**; if the old copy
  is gone, Tickpane corrects the entry by itself the next time it starts.
- **Account**: **Disconnect…**, described under "Connecting your
  account". While no account is connected you can also connect here.

Settings from an earlier version are kept: the widget looks and sits as it did
until you change something.

If `settings.json` cannot be read, for example after it was changed by hand,
Tickpane does not throw it away. It starts with its default settings, moves the
file aside as `settings.unreadable.json` in the same folder, and tells you so
in the widget, in the settings screen and in the tray icon's tooltip, until you
dismiss the message. To get your settings back, repair that file, quit
Tickpane, and rename it to `settings.json`.

## Run from source

Requirements: Windows 11, Node 20 or newer, Rust (stable, MSVC toolchain), the
Microsoft C++ Build Tools and the WebView2 runtime.

```
npm install
npm run tauri dev
```

To build the executable without an installer:

```
npm run tauri build -- --no-bundle
```

The result is `src-tauri/target/release/tickpane.exe`.

Tests: `npm test` (view, date and edit rules, the subtasks of an opened task,
how a description is shown, what the keys do in the list, the hotkey fields and
the appearance settings), `npm run check` (types) and `cargo test` in
`src-tauri` (parsing, commands, snapshot, settings and the unreadable-file
handling, both hotkeys, which addresses may be opened and how, the startup
entry, window placement and the tray menu and tooltip).

The `tools` folder holds what is needed to try the widget without a Todoist
account: `mock-todoist.mjs` is a stand-in for the Todoist API that a debug build
can be pointed at (see `TICKPANE_API_BASE` below), `widget-tests.ps1` drives the
widget through UI Automation and can play a Windows shutdown, `cdp.mjs` drives
the pages (widget, quick-add box, settings window) through the DevTools port,
`hotkey-tests.ps1` presses the hotkey with real key input and reports what the
quick-add box does, `peek-tests.ps1` tries each way into and out of a peek and
says where the widget ends up, and `verify-pinning.ps1` shows where the widget
is in the window stack. Each file explains its use at the top.

## How the desktop pinning works

The widget is an ordinary top-level window that is kept immediately above the
window that hosts the desktop icons. That window is normally at the very bottom
of the window stack, so the widget sits behind everything. When you press Win+D,
Windows raises the desktop above your other windows and the widget follows it,
so it stays visible.

If no Explorer desktop is found, the widget falls back to a plain
always-on-bottom window and the tray menu says so.

A peek is the one time the widget leaves that place: it comes to the top of
your ordinary windows (not above windows that are kept on top, such as the
taskbar) and takes the keyboard. It holds the place only for as long as it
has the keyboard. Whatever takes the keyboard from it, or locks the screen, or
restarts Explorer, sends it straight back above the desktop.

The settings window and the quick-add box are separate windows. Opening,
moving or closing them does not change where the widget is in the stack.

## Troubleshooting switches

Environment variables, read at start:

- `TICKPANE_PIN=off` runs the widget as a normal window with no pinning.
- `TICKPANE_BACKDROP=acrylic|blur|system|none` picks the blur technique. The
  opacity setting changes the tint of `acrylic` and `blur`; with `none` it
  changes how dark the widget paints itself, and `system` has no tint to change.
- `TICKPANE_API_BASE=http://127.0.0.1:8787` points a **debug build** at a local
  stand-in for the Todoist API. Such a run keeps to itself: its token is a
  separate entry in Credential Manager ("Tickpane (mock API): Todoist API
  token"), its startup entry is called "Tickpane (mock API)", and its settings
  and cache are in a `mock` folder inside the two folders named above. Release
  builds ignore the variable and always talk to Todoist.

Running `tickpane.exe --quit` closes the widget that is already running, the
same as **Quit Tickpane** in the tray menu.

## License

MIT. See [LICENSE](LICENSE).
