# Tickpane

A small to-do widget that lives on the Windows desktop, behind your windows, and
shows the tasks you keep in Todoist.

> Tickpane is an independent project. It is not affiliated with, endorsed by, or
> sponsored by Doist, the makers of Todoist.

## Status

Milestone 4 of 6. The widget is pinned to the desktop, shows your open Todoist
tasks in five views, and lets you tick tasks off, add them and edit them. A
hotkey, Ctrl+Alt+T, opens a small box for adding a task from anywhere in
Windows. A settings screen arrives in milestone 5.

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
| Position, lock state, last view, hotkey | `%APPDATA%\com.bostan7.tickpane\settings.json` |

To disconnect for now, quit the widget and delete that entry in Credential
Manager (Control Panel → Credential Manager → Windows Credentials).

## Views

Click the title at the top of the widget to switch. The last view is remembered.

- **Today**: tasks due today, with overdue tasks listed first in red.
- **Upcoming**: overdue, then today and the next six days by day, then tasks with no date.
- **All projects**: every open task grouped by project; click a project to fold it.
- **A project**: one project, split by its sections.
- **A filter**: any saved filter, or a Todoist filter query you type (for example `p1 & today`).

Project views list top-level tasks and show how many open subtasks each has.

When Todoist cannot be reached the widget keeps showing the last tasks it
received, with "offline · last updated HH:MM" at the bottom.

## Working with tasks

Every change is sent to Todoist, which stays the only place your tasks live.
The widget shows the change at once and then corrects itself from Todoist's
answer.

- **Complete**: click the circle in front of a task. The task leaves the list
  straight away and an **Undo** bar shows for five seconds. Todoist is told
  only when that time is up, or when you quit. A repeating task moves to its
  next date instead of disappearing. If Todoist cannot be reached, the task
  comes back with a short message.
- **Add**: press **+** at the top and type the task as you would in Todoist's
  Quick Add, for example `Call dentist tomorrow 9am #Personal p1 @phone`.
  Todoist reads the date, project, priority and labels out of the text, and
  the widget says what it made of it. Enter adds the task, Esc closes the box.
- **Reschedule**: point at a task and press the calendar button, then
  **Today**, **Tomorrow**, **Next week** (the coming Monday), **Pick date** or
  **No date**. The time of day and any repeat rule are kept.
- **Edit**: point at a task and press the pencil, or double-click the task.
  You can change the name, date, time, priority and project. Nothing is sent
  until you press **Save** or Enter; Esc cancels. A time can be typed as
  `14:30`, `930` or `2pm`.

The buttons that appear when you point at a task can also be reached with Tab.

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
- If another program already uses Ctrl+Alt+T, Tickpane keeps running and says
  so at the bottom of the widget and in the tray menu. It takes the hotkey
  over as soon as the other program lets go of it.

A screen for choosing another hotkey arrives in milestone 5. Until then the
combination is the `hotkey` value in `settings.json` (see the table above).
Quit Tickpane, change the value to, say, `"Ctrl+Alt+Y"` or `"Ctrl+Shift+Space"`,
and start Tickpane again. The file has to stay valid JSON: if it cannot be read,
the widget starts with its default settings.

A combination is one key together with Ctrl, Alt, Shift or Win, of which at
least one must be Ctrl, Alt or Win. The key is a letter, a digit, F1 to F24, or
one of Space, Enter, Tab, Insert, Delete, Home, End, PageUp, PageDown, Up, Down,
Left and Right. An empty value (`""`) means no hotkey.

Windows treats the AltGr key as Ctrl+Alt. On a keyboard layout where AltGr+T
types a character, the default hotkey takes that key combination away, so
choose another one.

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

Tests: `npm test` (view, date and edit rules), `npm run check` (types) and
`cargo test` in `src-tauri` (parsing, commands, snapshot, settings, the hotkey
and where the quick-add box goes).

The `tools` folder holds what is needed to try the widget without a Todoist
account: `mock-todoist.mjs` is a stand-in for the Todoist API that a debug build
can be pointed at (see `TICKPANE_API_BASE` below), `widget-tests.ps1` drives the
widget through UI Automation, `cdp.mjs` drives the pages through the DevTools
port, and `hotkey-tests.ps1` presses the hotkey with real key input and reports
what the quick-add box does. Each file explains its use at the top.

## How the desktop pinning works

The widget is an ordinary top-level window that is kept immediately above the
window that hosts the desktop icons. That window is normally at the very bottom
of the window stack, so the widget sits behind everything. When you press Win+D,
Windows raises the desktop above your other windows and the widget follows it,
so it stays visible.

If no Explorer desktop is found, the widget falls back to a plain
always-on-bottom window and the tray menu says so.

## Troubleshooting switches

Environment variables, read at start:

- `TICKPANE_PIN=off` runs the widget as a normal window with no pinning.
- `TICKPANE_BACKDROP=acrylic|blur|system|none` picks the blur technique.
- `TICKPANE_API_BASE=http://127.0.0.1:8787` points a **debug build** at a local
  stand-in for the Todoist API. Such a run keeps to itself: its token is a
  separate entry in Credential Manager ("Tickpane (mock API): Todoist API
  token"), and its settings and cache are in a `mock` folder inside the two
  folders named above. Release builds ignore the variable and always talk to
  Todoist.

Running `tickpane.exe --quit` closes the widget that is already running, the
same as **Quit Tickpane** in the tray menu.

## License

MIT. See [LICENSE](LICENSE).
