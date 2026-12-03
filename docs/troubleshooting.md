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

**One source shows a notice line.** With several sources shown, a source that
has trouble gets a line of its own under the header, naming it, and the other
sources go on as usual. What the lines mean:

- "Notion is offline · last updated 10:42", or "Notion could not be reached yet":
  the service or the internet cannot be reached. The last tasks it gave are
  still shown, and changes wait until it can be reached. Nothing to fix.
- "Todoist turned down the saved token. Reconnect it in Settings.", or "Notion
  is not connected. Connect it in Settings.": press **Settings** on the line and
  paste a token on that source's card.
- "Google signed Tickpane out of Google Tasks. Sign in again in Settings." and
  the same for Microsoft To Do: sign in again in Settings → Google or Settings
  → Microsoft.
- "Tickpane cannot read the folder of Markdown notes. Choose it again in
  Settings.": choose the folder again on the Markdown notes card.
- "Notion needs setting up in Settings.": open its card and finish the setup
  (for Notion, the database and the mapping).

A source that is signed out or needs setting up shows no tasks until it is fixed.
If you do not want the source any more, switch off **Show its tasks** on its card.
If it says a change "could not be sent" when you try to hide a source, see
[Settings](settings.md#source-showing-several).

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

<a id="microsoft"></a>

**Microsoft shows "AADSTS50011" in the browser.** The redirect address does
not match one in your app registration. In the Microsoft Entra admin center,
open the registration, then **Authentication**, and under **Mobile and desktop
applications** add `http://localhost` (with no port). If the address is there
under another platform, such as **Web**, remove it from there. Then sign in
again. Tickpane keeps waiting until you cancel or five minutes pass; press
**Cancel** first if you prefer.

**"Microsoft wants a client secret ..." or "AADSTS7000218".** The redirect
address is set up under **Web**, which needs a secret. Add `http://localhost`
under **Mobile and desktop applications** instead (see step 4 of [Using
Microsoft](sources.md#using-microsoft-to-do-and-outlook)), remove it from
**Web**, and sign in again. Do not make a secret.

**"Microsoft did not accept the app registration. Check the Application
(client) ID and the directory in Settings → Microsoft."** The ID is wrong or
the registration was deleted, or **Supported account types** does not match
the account you signed in with. Check the ID (**Overview → Application
(client) ID**) and the directory box, then use **Forget app registration**
(after signing out) and save it again.

**"Microsoft signed Tickpane out. Sign in with Microsoft again (Settings →
Microsoft)."** Microsoft ended the sign-in: you removed the permission, changed
your password, or an administrator did. Sign in with Microsoft again in
Settings. Until then the widget shows its connect screen, and Outlook events
say you are signed out.

**"Microsoft To Do was not allowed when you signed in."** (or Outlook
Calendar). Sign in with Microsoft again and leave that box ticked on
Microsoft's page. A work or school account may need an administrator to allow
the permission.

**The sign-in waits and nothing happens in Tickpane.** The browser may be
showing a Microsoft error page, which Tickpane cannot see (AADSTS50011 above is
the usual one). Read the page, fix what it says, then press **Open the sign-in
page again** in Settings, or **Cancel** and start over.

**The app registrations page is not available to my personal account.** Some
personal Microsoft accounts have no directory. Microsoft's community answers
say a free Azure account, made with the same Microsoft account, gives it one.
This may change; see [Using Microsoft](sources.md#making-your-own-app-registration).

**App registrations says "You don't have access" with a school or work
account.** Your school or company does not let its users register apps. Make
the registration with a personal Microsoft account instead (a private browser
window helps); a school or work account can then sign in with it only if its
organisation allows outside apps. See
[Using Microsoft](sources.md#making-your-own-app-registration).

**Microsoft To Do will not move a task to another list.** Microsoft gives other
apps no way to do it. Move the task in Microsoft To Do.

**The browser did not open when you signed in.** Settings shows "Open the
sign-in page again" while the sign-in waits, which opens it. A firewall prompt
is not expected: the sign-in listens only on your own PC (127.0.0.1 for
Google, localhost for Microsoft).

### Updates

**Check now says it cannot reach GitHub.** Tickpane could not get
`github.com`. Check your internet connection, and that a firewall or a
network that filters traffic lets Tickpane reach it. Try again later:
GitHub itself may be down. Behind a proxy, Tickpane uses the proxy Windows is
set to use (Settings → Network & internet → Proxy); if that is set up
correctly and it still fails, copy the diagnostics (see below) into an issue.

**It says the update's signature did not match.** Tickpane checks every
update against a signature, and refused this one, so nothing was installed.
Try **Check now** again in a while; a download that was cut short can cause it.
If it keeps happening, do not install by hand from anywhere but the
[releases page](https://github.com/bostan7/tickpane/releases/latest), and
report it as described in [SECURITY.md](../SECURITY.md).

**It says this copy was built without the update key.** A copy you built
from source has no key to check updates with, so it never checks. Install the
setup file from the releases page, or update by building the newer source.

**I do not want it to check.** Switch off **Check for updates automatically**
in Settings → Updates. **Check now** still works.

**The update did not restart Tickpane.** Setup restarts it when it finishes.
If it did not, start Tickpane from the Start menu; your settings and tasks are
kept.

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
