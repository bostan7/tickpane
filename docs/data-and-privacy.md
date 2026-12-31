# Where your data is kept

[← Back to the README](../README.md)

A shorter version of this page, written as a privacy policy, is
[PRIVACY.md](../PRIVACY.md).

## Where your data is kept

| What | Where |
| --- | --- |
| The program | `%LOCALAPPDATA%\Tickpane`, or the folder you chose: `tickpane.exe` and `uninstall.exe` |
| API tokens | Windows Credential Manager (Control Panel → Credential Manager → Windows Credentials), entries "Tickpane: Todoist API token" and "Tickpane: Notion integration token" |
| Google: the OAuth client ID and secret, and the Google sign-in (a refresh token, with the scopes it was given) | Windows Credential Manager, entries "Tickpane: Google OAuth client" (the client ID and secret) and "Tickpane: Google refresh token" (the sign-in) |
| Microsoft: the app registration (the Application (client) ID and the directory; no secret), and the Microsoft sign-in (a refresh token, with the permissions it was given, and whether the account is personal or work or school) | Windows Credential Manager, entries "Tickpane: Microsoft app registration" and "Tickpane: Microsoft refresh token" (the sign-in) |
| Position, lock state, last view, the settings, the source in use, the Notion mapping and the chosen calendars (not secret) | `%APPDATA%\com.bostan7.tickpane\settings.json` |
| Installed skins (the files as you installed them) | `%APPDATA%\com.bostan7.tickpane\skins` |
| Last known tasks, and the tasks completed in the widget in the last two days (plain text, for offline use and for "done today") | `%LOCALAPPDATA%\com.bostan7.tickpane\cache.json` (Todoist), `cache-notion.json` (Notion) `cache-google-tasks.json` (Google Tasks) and `cache-microsoft-todo.json` (Microsoft To Do) |
| Last known calendar events of the chosen calendars, with whether each can be changed (Google's only; Outlook's are read only), and the calendar list (plain text, for offline use) | `%LOCALAPPDATA%\com.bostan7.tickpane\calendar-google.json` (Google) and `calendar-outlook.json` (Outlook) |
| Which reminders were shown, and snoozed ones (task ids and times; a snoozed one also its name) | `%LOCALAPPDATA%\com.bostan7.tickpane\reminders.json` |
| Changes made while a service could not be reached, waiting to be sent (plain text; they include the text of a task you added or renamed) | `%LOCALAPPDATA%\com.bostan7.tickpane\queue-todoist.json`, `queue-notion.json`, `queue-google-tasks.json` and `queue-microsoft-todo.json`, beside the caches; the file goes when the queue is empty or you disconnect |
| The log: times, kinds of events, ids and counts, for bug reports | `%LOCALAPPDATA%\com.bostan7.tickpane\logs`, three files of at most 256 KB each |
| A backup of your settings, when you make one | Only where you save it: `Tickpane backup <date>.tickpane-backup.json` |
| The focus task (its id, its name as plain text, and which source it is from) and the focus timer (its state, the lengths last used) | `%LOCALAPPDATA%\com.bostan7.tickpane\focus.json` |
| Whether today's morning summary was shown (a date only) | `%LOCALAPPDATA%\com.bostan7.tickpane\summary.json` |
| The done history: for the last 14 days, the name of each task you completed (as plain text), its id, its project, the source and the time; for older days, only how many you completed that day, kept for up to two years | `%LOCALAPPDATA%\com.bostan7.tickpane\done-history.json` |
| When Tickpane last looked for an update, and the last version it told you about (no personal data) | `%LOCALAPPDATA%\com.bostan7.tickpane\updates.json` |
| The web view's own files | `%LOCALAPPDATA%\com.bostan7.tickpane\EBWebView` |
| Start with Windows, while it is on | Registry, `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`, value "Tickpane"; Task Manager's note, when you switch it off there, under `...\Explorer\StartupApproved\Run` |
| What Setup leaves for Windows and for the next Setup | `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tickpane` (the entry in Installed apps) and `HKEY_CURRENT_USER\Software\Antonie Bostan\Tickpane` (the folder it installed into) |

The focus task and its timer are local only: they are not sent to Todoist, Notion, Google or Microsoft. Search keeps no copy of its own; it reads the copy of your tasks in the cache files above. The done history and the summary file are local only too: never sent anywhere, and never in a backup. The morning summary is made on your PC from the tasks and events the widget already shows. **Clear history** in Settings → Day at a glance erases the history. Like the other files in that folder, `focus.json`, `summary.json` and `done-history.json` are removed by the uninstaller when you tick **Delete the application data** (see [Uninstalling](install.md#disconnecting-and-uninstalling)).

If you allow it at sign-in, Tickpane also sends Google Calendar the events you add, change or delete (their name, day, times and calendar, nothing else), each marked so that Google sends no invitation or update to anyone. Otherwise it only reads events.

When you show several sources at once (see [Showing several
sources at once](sources.md#showing-several-sources-at-once)), each source still
keeps its own copy of the tasks, its own waiting changes and its own sign-in on
this PC, in the files and Credential Manager entries above. Nothing is copied
between services: a task stays in the service it came from, and each source's
requests go only to that source. Which sources are shown and which one new tasks
go to are kept in `settings.json`, and a backup holds them (see [Back up and
restore](settings.md#back-up-and-restore)). A restore shows only the sources
that are connected on that PC, and a backup from an earlier version never
changes them.

Setup also makes the Start menu shortcut and, if you ticked it, the desktop
one. Tickpane itself sends nothing anywhere but to the service you chose, Todoist, Notion, Google or Microsoft (Google's sign-in, Tasks and Calendar, and Microsoft's sign-in, To Do and Outlook Calendar, when you use them), and to GitHub when it looks for a new version (see [The update check](#the-update-check)). Its windows are drawn by Microsoft Edge WebView2, a part of Windows; the pages load nothing from the internet, but WebView2 itself, like Edge, may contact Microsoft on its own, for example to keep itself up to date.

The log never holds a token, a secret, a task name, a note, a project or
Notion name, or your user folder, and the diagnostics report you can copy in
the settings leaves them out too. Tickpane has no telemetry: it sends no
usage data, no crash report and no log anywhere. A backup file never holds a
token, a sign-in, the Google client ID and secret or the Microsoft
app registration.

### The update check

With **Check for updates automatically** on (Settings → Updates; it is on to
begin with), Tickpane asks GitHub for
`https://github.com/bostan7/tickpane/releases/latest/download/latest.json` when
it starts and about once a day. It is a plain GET request: GitHub sees your IP
address and the user agent `tauri-plugin-updater/2.12.0`, and nothing about you,
your tasks or your accounts is sent. When you click **Install and restart**,
Tickpane downloads the setup file from the same release, and nothing else is
contacted. Switch the check off in Settings → Updates (**Check now** still
works). A copy built without the update key never checks, and test copies
never contact GitHub. See [Updates](settings.md#updates) and the
[privacy policy](../PRIVACY.md).

### Microsoft To Do and Outlook Calendar

With [Microsoft](sources.md#using-microsoft-to-do-and-outlook) Tickpane talks
only to Microsoft's sign-in and to Microsoft Graph, which holds your To Do
lists and your Outlook calendars, and only for the parts you ticked when you
signed in.

- **Read:** your To Do lists, their tasks with notes and steps, and the tasks
  completed recently (for Done today); the list of your Outlook calendars, and
  the events (title, time, place, notes, whether repeating or tentative) of the
  calendars you chose, from a day and a half back to ten days ahead.
- **Written:** only what you do in the widget: adding, renaming, ticking,
  rescheduling and changing the notes or Important mark of a To Do task or
  step. Tickpane never changes your calendar, and it never sends mail.
- **The sign-in:** Tickpane asks for the permissions `Tasks.ReadWrite`,
  `Calendars.Read`, `offline_access` and `openid`, as you tick them. Microsoft
  answers with an ID token. Tickpane reads one thing from it, the directory
  ID (`tid`), to tell a personal account from a work or school account, which
  decides the web address Tickpane uses to open an event. It keeps only the
  word "personal" or "work", never the token, and it does not ask for your
  name or e-mail address.
- **Kept on this PC:** the app registration ID and the sign-in in Credential
  Manager (the two entries named above), the copy of the To Do tasks in
  `cache-microsoft-todo.json`, waiting changes in `queue-microsoft-todo.json`
  and the Outlook events in `calendar-outlook.json`. The copies are plain text
  and hold task names, notes and event titles, so they are as private as your
  account is. They are never put in the log, the diagnostics report or a
  backup. A backup keeps only which Outlook calendars you chose.
- **Signing out** removes the sign-in, those three files and the Outlook copy
  from this PC. Microsoft has no way for an app to end its own permission, so
  Microsoft keeps it until you remove it (see [Signing out of
  Microsoft](sources.md#signing-out-of-microsoft)).
- There is no telemetry: nothing about your use goes to the author or to
  anyone else.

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
| The index of the notes: for each note its size and modification time, its tasks with their ids, line numbers and line text, the latest changes applied, and when the lines done in the last three days were completed and for which task | `%LOCALAPPDATA%\com.bostan7.tickpane\markdown-index.json` |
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
