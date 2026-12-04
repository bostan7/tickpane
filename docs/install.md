# Installing, updating and uninstalling

[← Back to the README](../README.md)

## Installing

Download `Tickpane_<version>_x64-setup.exe` from the
[releases page](https://github.com/bostan7/tickpane/releases/latest) and run it.
It installs Tickpane for your Windows account only and does not need
administrator rights.

1. **Welcome.** The box **Start Tickpane with Windows** decides whether Windows
   starts Tickpane when you sign in. It is ticked, except when you are updating
   a Tickpane whose start with Windows you switched off, in its settings or in
   Task Manager: then it stays as you left it. You can change it later in
   Tickpane's settings.
2. **Folder.** Tickpane goes into `%LOCALAPPDATA%\Tickpane` unless you choose
   another folder. If Tickpane is installed already, Setup first asks what to
   do about it (see [Updating](#updating) below).
3. **Installing.** If Tickpane is running, Setup closes it first, the way
   **Quit Tickpane** in its tray menu does, so a task you ticked off a moment
   before still reaches the service. Then it copies the program, adds Tickpane to
   the Start menu and to Windows' list of installed apps, and, if the box on
   the first page was ticked, makes Windows start it when you sign in. Press
   **Next** when it says "Completed".
4. **Finish.** **Run Tickpane** is ticked; **Create desktop shortcut** is not,
   so tick it if you want one.

**No account is needed to use Tickpane.** When it starts for the first time, the
widget asks "Where should Tickpane keep your tasks?". Press **Keep my tasks on
this PC**: Tickpane makes a `Tickpane` folder in your Documents with a text file,
`Tickpane.md`, and keeps your tasks there. Or choose Todoist, Notion, Google
Tasks or Microsoft To Do under "Or use an account" (see [Sources](sources.md)). An update over an
earlier version keeps the source you had and does not ask.

If you used Tickpane before from a folder of its own, such as a build folder,
the installed copy takes over from it: when the box on the first page is
ticked, the entry that started the old copy at sign-in now starts the installed
one. Your settings, your tasks and your connections carry over, because
they are not kept in the program's folder (see
[Where your data is kept](data-and-privacy.md#where-your-data-is-kept)).

### "Windows protected your PC"

The setup file is not signed with a code-signing certificate. When it came from
the internet (a download, an email attachment, a chat, a cloud folder), Windows
SmartScreen may stop it with a blue window titled "Windows protected your PC".
Click **More info**, check that the app is `Tickpane_<version>_x64-setup.exe` and
the publisher "Unknown publisher", and click **Run anyway**. Your browser may
also ask before it keeps the download. A setup file you built on the same PC is
not stopped.

If Smart App Control is on (Windows Security → App & browser control → Smart
App Control), Windows blocks programs that are not signed and offers no way to
run them anyway. Whether to switch it off is your call; read what Windows says
there first, because it may not let you switch it back on.

### Updating

**From 1.0.0 on, Tickpane updates itself.** With **Check for updates
automatically** on in Settings → Updates (it is on to begin with), Tickpane
looks for a newer version when it starts and about once a day, and tells you
with one quiet notification. Nothing is installed until you click **Install and
restart** in Settings → Updates. Then Tickpane downloads the setup file, checks
its signature, sends any task you ticked a moment before, and runs the setup in
passive mode: a small window with a progress bar, no questions. Tickpane
restarts by itself when it is done. Your start with Windows choice, your
install folder, your settings, tasks and connections stay as they were. See
[Updates](settings.md#updates) for the details and
[PRIVACY.md](../PRIVACY.md#the-update-check) for what is sent.

**By hand.** Installing over 0.19.0 or an older version still works as it did
before, and so does installing a newer version over any other by running its
setup file. Run the setup file of the newer version. After the first page, Setup finds the
installed version and offers **Uninstall before installing** (chosen) or **Do
not uninstall**. Both close Tickpane the way **Quit Tickpane** does and keep
your settings, tasks and connections. The first opens Tickpane's
uninstaller; leave its box **Delete the application data** unticked, as it is,
and press **Uninstall**, then **Close**, and Setup carries on in the same
folder: the one you chose the first time, which the folder page suggests again.

Setup can also run without its pages: `Tickpane_<version>_x64-setup.exe /S`
installs into the suggested folder, or the earlier one when updating; start
with Windows follows the same rule as the box, and it makes no desktop
shortcut (one made earlier stays). `/D=C:\Some\Folder` (last, without quotes)
picks the folder.

## Disconnecting and uninstalling

**To disconnect** a source, open **Settings…**, and under **Source** press
**Disconnect…** on its card. After you confirm, its token is removed from
Credential Manager and its copy of the tasks is deleted from this PC. If it is
the source in use, the widget goes back to its connect screen. Nothing changes
in Todoist, in Notion, in Google or in Microsoft, and the other sources stay connected. A task
you ticked a moment before is still sent first. For Google Tasks, Disconnect
signs you out of Google, which also removes the calendar events kept here and
asks Google to revoke Tickpane's access (see
[Signing out of Google](sources.md#signing-out-of-google)). For Microsoft To Do,
Disconnect signs you out of Microsoft, which also removes the Outlook events kept
here; Microsoft keeps Tickpane's permission until you remove it (see
[Signing out of Microsoft](sources.md#signing-out-of-microsoft)).

With "On this PC", **Disconnect…** forgets the folder and Tickpane's copy of the
task lines. Your `Tickpane` folder and its notes stay where they are.

**To uninstall**, open Windows Settings → Apps → Installed apps, find
Tickpane, and choose **Uninstall** (or right-click Tickpane in the Start menu
and choose **Uninstall**). The uninstaller closes Tickpane the way **Quit
Tickpane** does, so a task you ticked a moment before still reaches the service,
and then removes the program, its Start menu and desktop shortcuts, its start
with Windows entry and Task Manager's note about it, and what Setup left in the
registry.

Its first page has a box, **Delete the application data**, which is not
ticked:

- **Not ticked**: your settings, the copy of your tasks, your installed skins
  and the tokens stay on this PC. A later install of Tickpane picks them up as they were.
- **Ticked**: they go too: the two `com.bostan7.tickpane` folders named above
  (the installed skins with them), and the tokens of all the sources, which
  Tickpane removes from Credential Manager itself, the same way **Disconnect**
  does. That includes the two Google entries, "Tickpane: Google OAuth client" and
  "Tickpane: Google refresh token", and the two Microsoft entries, "Tickpane:
  Microsoft app registration" and "Tickpane: Microsoft refresh token". The
  Google and Microsoft copies of the tasks and events are removed with their
  folder.

Either way your notes, including `Documents\Tickpane\Tickpane.md`, stay: the
uninstaller never deletes them. Nothing changes in Todoist, in Notion, in Google or in Microsoft. The uninstaller
does not contact Google or Microsoft, so Tickpane's access stays until you remove
it: for Google at `https://myaccount.google.com/connections`, for Microsoft at
`account.live.com/consent/Manage` (personal account) or `myapps.microsoft.com`
(work or school account).

---

[← Back to the README](../README.md)
