# Where your data is kept

[← Back to the README](../README.md)

## Where your data is kept

| What | Where |
| --- | --- |
| The program | `%LOCALAPPDATA%\Tickpane`, or the folder you chose: `tickpane.exe` and `uninstall.exe` |
| API tokens | Windows Credential Manager (Control Panel → Credential Manager → Windows Credentials), entries "Tickpane: Todoist API token" and "Tickpane: Notion integration token" |
| Google: the OAuth client ID and secret, and the Google sign-in (a refresh token, with the scopes it was given) | Windows Credential Manager, entries "Tickpane: Google OAuth client" (the client ID and secret) and "Tickpane: Google refresh token" (the sign-in) |
| Position, lock state, last view, the settings, the source in use, the Notion mapping and the chosen calendars (not secret) | `%APPDATA%\com.bostan7.tickpane\settings.json` |
| Installed skins (the files as you installed them) | `%APPDATA%\com.bostan7.tickpane\skins` |
| Last known tasks, and the tasks completed in the widget in the last two days (plain text, for offline use and for "done today") | `%LOCALAPPDATA%\com.bostan7.tickpane\cache.json` (Todoist), `cache-notion.json` (Notion) and `cache-google-tasks.json` (Google Tasks) |
| Last known calendar events of the chosen calendars, with whether each can be changed, and the calendar list (plain text, for offline use) | `%LOCALAPPDATA%\com.bostan7.tickpane\calendar-google.json` |
| Which reminders were shown, and snoozed ones (task ids and times; a snoozed one also its name) | `%LOCALAPPDATA%\com.bostan7.tickpane\reminders.json` |
| Changes made while a service could not be reached, waiting to be sent (plain text; they include the text of a task you added or renamed) | `%LOCALAPPDATA%\com.bostan7.tickpane\queue-todoist.json`, `queue-notion.json` and `queue-google-tasks.json`, beside the caches; the file goes when the queue is empty or you disconnect |
| The log: times, kinds of events, ids and counts, for bug reports | `%LOCALAPPDATA%\com.bostan7.tickpane\logs`, three files of at most 256 KB each |
| A backup of your settings, when you make one | Only where you save it: `Tickpane backup <date>.tickpane-backup.json` |
| The focus task (its id, its name as plain text, and which source it is from) and the focus timer (its state, the lengths last used) | `%LOCALAPPDATA%\com.bostan7.tickpane\focus.json` |
| Whether today's morning summary was shown (a date only) | `%LOCALAPPDATA%\com.bostan7.tickpane\summary.json` |
| The done history: for the last 14 days, the name of each task you completed (as plain text), its id, its project, the source and the time; for older days, only how many you completed that day, kept for up to two years | `%LOCALAPPDATA%\com.bostan7.tickpane\done-history.json` |
| The web view's own files | `%LOCALAPPDATA%\com.bostan7.tickpane\EBWebView` |
| Start with Windows, while it is on | Registry, `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`, value "Tickpane"; Task Manager's note, when you switch it off there, under `...\Explorer\StartupApproved\Run` |
| What Setup leaves for Windows and for the next Setup | `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tickpane` (the entry in Installed apps) and `HKEY_CURRENT_USER\Software\Antonie Bostan\Tickpane` (the folder it installed into) |

The focus task and its timer are local only: they are not sent to Todoist, Notion or Google. Search keeps no copy of its own; it reads the copy of your tasks in the cache files above. The done history and the summary file are local only too: never sent anywhere, and never in a backup. The morning summary is made on your PC from the tasks and events the widget already shows. **Clear history** in Settings → Day at a glance erases the history. Like the other files in that folder, `focus.json`, `summary.json` and `done-history.json` are removed by the uninstaller when you tick **Delete the application data** (see [Uninstalling](install.md#disconnecting-and-uninstalling)).

If you allow it at sign-in, Tickpane also sends Google Calendar the events you add, change or delete (their name, day, times and calendar, nothing else), each marked so that Google sends no invitation or update to anyone. Otherwise it only reads events.

Setup also makes the Start menu shortcut and, if you ticked it, the desktop
one. Tickpane itself sends nothing anywhere but to the service you chose, Todoist, Notion or Google (Google's sign-in, Tasks and Calendar, when you use them).

The log never holds a token, a secret, a task name, a note, a project or
Notion name, or your user folder, and the diagnostics report you can copy in
the settings leaves them out too. Tickpane has no telemetry: it sends no
usage data, no crash report and no log anywhere. A backup file never holds a
token, a sign-in or the Google client ID and secret.

### Markdown notes (On this PC)

With [Markdown notes](markdown.md), "On this PC", as the source there is no
account and no token, and no internet is needed. Tickpane reads and writes only
inside the folder you chose, and your tasks never leave your PC, unless you keep
that folder in OneDrive or Dropbox: then that service syncs the folder, not
Tickpane. The one-click choice makes `Tickpane\Tickpane.md` in your Documents
folder (which Windows may keep in OneDrive). An existing folder or note is never
overwritten.

| What | Where |
| --- | --- |
| The folder you chose, or the one "On this PC" made (a path, not secret) | `%APPDATA%\com.bostan7.tickpane\local-sources.json`, beside `settings.json`. It is not in Credential Manager |
| The note options (inbox note, heading, skip patterns, tag) | `settings.json` |
| A copy of the task lines last read, for offline use and for "done today" | `%LOCALAPPDATA%\com.bostan7.tickpane\cache-markdown.json` |
| The index of the notes: for each note its size and modification time, its tasks with their ids, line numbers and line text, and the latest changes applied | `%LOCALAPPDATA%\com.bostan7.tickpane\markdown-index.json` |
| Changes waiting while a note was locked | `%LOCALAPPDATA%\com.bostan7.tickpane\queue-markdown.json` |

The copy and the index hold the text of your task lines, in plain text, so they
are as private as your notes are. They are never put in the log, the
diagnostics report or a backup. **Disconnect…** on the Markdown notes card
removes the copy, that folder's part of the index and the saved folder; your
notes are not touched. The only files Tickpane writes in your folder are the
notes whose task lines you change in the widget, and the note a new task goes
to (the inbox note, `Tickpane.md` unless you chose another, or the note of the
project in view). While it writes a note, a temporary file
`.<note>.tickpane-….tmp`, and the old note under a `.bak` name, stand beside it
for a moment; any left by a crash are removed an hour later.

If `settings.json` cannot be read, for example after it was changed by hand,
Tickpane does not throw it away. It starts with its default settings, moves the
file aside as `settings.unreadable.json` in the same folder, and tells you so
in the widget, in the settings screen and in the tray icon's tooltip, until you
dismiss the message. To get your settings back, repair that file, quit
Tickpane, and rename it to `settings.json`.

---

[← Back to the README](../README.md)
