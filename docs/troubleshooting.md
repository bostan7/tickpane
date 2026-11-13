# Troubleshooting

[← Back to the README](../README.md)

## Troubleshooting

**A change shows a clock and does not go away.** The clock means the change is
waiting to be sent because the service could not be reached. Click "N waiting
to send" at the bottom of the widget to see why: "could not reach Todoist" means
the internet or the service is down, and Tickpane tries again after each
refresh; "Tried N times" shows how often. If you signed out of the service or
your token stopped working, the widget says so; fix that and the changes are
sent. If you do not want a change any more, press **Discard** in that list.

**It says a task "was changed elsewhere".** While Tickpane could not reach the
service, the same task was changed in another place, and Tickpane does not
overwrite that. The message names the task and what was not applied (a new
date, a new name, a move). Check it in the service and make the change again
if you still want it.

**A hotkey does nothing, or the widget says "Ctrl+Alt+T unavailable".**
Another program holds that combination. Tickpane keeps running and says so at
the bottom of the widget (point at it for the whole message) and in the tray
menu, and it takes the hotkey over as soon as the other program lets go of it.
Meanwhile the tray menu items **Add a task…** and **Show in front** do the
same. To use another combination, change it in the settings (see
[Changing the hotkeys](settings.md#changing-the-hotkeys)).

**A character no longer types with AltGr.** Windows treats AltGr as Ctrl+Alt,
so a Ctrl+Alt hotkey takes away what AltGr and that key type on some keyboards
(AltGr+T, for example, types nothing on the Romanian and UK English layouts,
but other layouts differ). The settings screen warns about such a combination
when you choose it. Pick another key, or add Shift.

**The glass looks solid.** Windows itself draws the glass as a solid colour
while energy saver (battery saver) is on, and while "Transparency effects" is
off in Settings → Personalisation → Colours. It comes back by itself when
energy saver goes off, for example when the laptop is plugged in. The settings
screen says so under the opacity slider while it is the case.

**The tray menu says "Fallback: behind windows only"** (the tooltip adds
"fallback mode"). Tickpane could not find the window that holds the desktop
icons, which happens while Explorer is not running or is restarting. The widget
then simply stays behind all windows, so Win+D hides it with everything else.
Tickpane keeps looking and goes back to "Pinned to desktop" by itself as soon
as the desktop is there again. If it stays in fallback, restart Explorer (Task
Manager → Windows Explorer → Restart) or sign out and in again.

**No reminders show.** Press **Show a test reminder** in the settings. If it
does not show either: Windows may have Tickpane's notifications switched off
(Settings → System → Notifications; Tickpane's settings screen says so when
Windows tells it), Do not disturb may be on, or this copy was not installed
with Setup, which makes the Start menu shortcut that Windows needs. Reminders
are only for tasks with a time of day.

**Tickpane does not start when you sign in.** Open the settings: **Start with
Windows** shows what Windows has registered. If it says the entry was switched
off in Task Manager's "Startup apps", turn it on there or here. If it says
Windows starts another copy, press **Start this copy instead**.

**Setup says Tickpane is running and offers to end it.** Setup asks Tickpane
to quit and waits up to 15 seconds for it; if a copy does not answer in that
time, Setup offers to end it by force, which loses a task ticked in the last
five seconds. Usually choosing **OK** is fine.

**Notion says a database is not shared, or a property is missing.** The widget
and Settings say which property or database is the problem. Share the database
with the integration again (step 2 of [Using Notion](sources.md#using-notion)), or press
**Remap** in Settings and choose the properties again.

**"Google signed Tickpane out. Sign in with Google again …"** Google refused the
sign-in. While the Google Cloud app is in "Testing", Google does this every 7
days. Publish the app (step 6 of [Using Google](sources.md#using-google-tasks-and-calendar)),
then sign in with Google again in Settings. Until then the widget shows its
connect screen, and the calendar says it is signed out.

**"Google did not accept the OAuth client ID and secret."** Check the two
values in Settings → Google. The client may have been deleted, or its secret
reset; then make a new secret or a new client (step 7) and save it.

**"The Google Tasks API is not turned on in your Google Cloud project."** Turn
on the Google Tasks API (step 2), wait a few minutes, and try again. The same
goes for the Google Calendar API, whose message names it.

**"Google Tasks was not allowed when you signed in."** Sign in with Google again
and leave **Google Tasks** ticked on Google's page (step 9).

**The browser did not open when you signed in.** Settings shows "Open the
sign-in page again" while the sign-in waits, which opens it. A firewall prompt
is not expected: the sign-in listens only on 127.0.0.1, on your own PC.

## Sending a useful report

When you report a problem, press **Copy diagnostics** in the settings (under
Troubleshooting) and paste the result into your message. It tells what version
and source you use, how the last syncs went and what the log last said, and it
holds no task names, notes, tokens or secrets. Read it first if you like; it is
plain text.

The log itself is in `%LOCALAPPDATA%\com.bostan7.tickpane\logs` (**Open log
folder** in the settings opens it): up to three files of at most 256 KB each,
the oldest replaced first. It holds times, kinds of events, ids and counts,
and never your task names, notes, tokens or user folder. Nothing leaves your PC
unless you paste it somewhere yourself.

**Switches for troubleshooting.** Running `tickpane.exe --quit` closes the
widget that is already running, the same as **Quit Tickpane** in the tray menu.
`tickpane.exe --remove-token` removes the saved token from Credential Manager
and exits; the uninstaller uses it. These environment variables are read at
start:

- `TICKPANE_PIN=off` runs the widget as a normal window with no pinning.
- `TICKPANE_BACKDROP=acrylic|blur|system|none` picks the blur technique. The
  opacity setting changes the tint of `acrylic` and `blur`; with `none` it
  changes how dark the widget paints itself, and `system` has no tint to change.
- `TICKPANE_API_BASE=http://127.0.0.1:8787` points a **debug build** at a local
  stand-in for the Todoist API (see [Testing](development.md#testing)). Release builds,
  which is what Setup installs, ignore it and always talk to Todoist.

---

[← Back to the README](../README.md)
