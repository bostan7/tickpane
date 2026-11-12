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
| Last known calendar events of the chosen calendars, and the calendar list (plain text, for offline use) | `%LOCALAPPDATA%\com.bostan7.tickpane\calendar-google.json` |
| Which reminders were shown, and snoozed ones (task ids and times; a snoozed one also its name) | `%LOCALAPPDATA%\com.bostan7.tickpane\reminders.json` |
| The web view's own files | `%LOCALAPPDATA%\com.bostan7.tickpane\EBWebView` |
| Start with Windows, while it is on | Registry, `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`, value "Tickpane"; Task Manager's note, when you switch it off there, under `...\Explorer\StartupApproved\Run` |
| What Setup leaves for Windows and for the next Setup | `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tickpane` (the entry in Installed apps) and `HKEY_CURRENT_USER\Software\Antonie Bostan\Tickpane` (the folder it installed into) |

Setup also makes the Start menu shortcut and, if you ticked it, the desktop
one. Tickpane itself sends nothing anywhere but to the service you chose, Todoist, Notion or Google (Google's sign-in, Tasks and Calendar, when you use them).

If `settings.json` cannot be read, for example after it was changed by hand,
Tickpane does not throw it away. It starts with its default settings, moves the
file aside as `settings.unreadable.json` in the same folder, and tells you so
in the widget, in the settings screen and in the tray icon's tooltip, until you
dismiss the message. To get your settings back, repair that file, quit
Tickpane, and rename it to `settings.json`.

---

[← Back to the README](../README.md)
