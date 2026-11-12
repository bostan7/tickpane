# Tickpane

A small to-do widget that lives on the Windows desktop, behind your windows, and
shows the tasks you keep in Todoist or in Notion. You can tick tasks off, add and edit them,
open them to see their notes and subtasks, add a task from any program with a
hotkey, and bring the list in front of your work for a look with another. A
task with a time of day gets a Windows notification when it comes due, and the
widget counts what you completed today.

<p align="center">
  <img src="docs/screenshots/widget.png" width="360" alt="The widget on a desktop: today's tasks, with two overdue ones listed first, and 3 done today at the bottom">
</p>

> Tickpane is an independent project. It is not affiliated with, endorsed by, or
> sponsored by Doist, the makers of Todoist.

**Status:** version 0.10.0, for Windows 11 (Windows 10 has not been tried).
Your tasks stay where they are, in Todoist or in Notion: Tickpane reads them
from the one you choose, sends every change there, and keeps only a copy for
when that service cannot be reached.

- [Installing](#installing)
- [Connecting your Todoist account](#connecting-your-todoist-account)
- [Sources](#sources)
- [Using Notion](#using-notion)
- [What each source can do](#what-each-source-can-do)
- [The widget on your desktop](#the-widget-on-your-desktop)
- [Views](#views)
- [Working with tasks](#working-with-tasks)
- [Done today](#done-today)
- [Adding a task from anywhere](#adding-a-task-from-anywhere)
- [Peeking at your list](#peeking-at-your-list)
- [Reminders](#reminders)
- [Settings](#settings)
- [Skins](#skins)
- [Where your data is kept](#where-your-data-is-kept)
- [Disconnecting and uninstalling](#disconnecting-and-uninstalling)
- [Troubleshooting](#troubleshooting)
- [Building from source](#building-from-source)
- [How the desktop pinning works](#how-the-desktop-pinning-works)
- [Licence](#licence)

## Installing

Run the setup file, `Tickpane_0.10.0_x64-setup.exe`. It installs Tickpane for
your Windows account only and does not need administrator rights.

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

If you used Tickpane before from a folder of its own, such as a build folder,
the installed copy takes over from it: when the box on the first page is
ticked, the entry that started the old copy at sign-in now starts the installed
one. Your settings, your tasks and your connections carry over, because
they are not kept in the program's folder (see
[Where your data is kept](#where-your-data-is-kept)).

### "Windows protected your PC"

The setup file is not signed with a code-signing certificate. When it came from
the internet (a download, an email attachment, a chat, a cloud folder), Windows
SmartScreen may stop it with a blue window titled "Windows protected your PC".
Click **More info**, check that the app is `Tickpane_0.10.0_x64-setup.exe` and
the publisher "Unknown publisher", and click **Run anyway**. Your browser may
also ask before it keeps the download. A setup file you built on the same PC is
not stopped.

If Smart App Control is on (Windows Security → App & browser control → Smart
App Control), Windows blocks programs that are not signed and offers no way to
run them anyway. Whether to switch it off is your call; read what Windows says
there first, because it may not let you switch it back on.

### Updating

Run the setup file of the newer version. After the first page, Setup finds the
installed version and offers **Uninstall before installing** (chosen) or **Do
not uninstall**. Both close Tickpane the way **Quit Tickpane** does and keep
your settings, tasks and connections. The first opens Tickpane's
uninstaller; leave its box **Delete the application data** unticked, as it is,
and press **Uninstall**, then **Close**, and Setup carries on in the same
folder: the one you chose the first time, which the folder page suggests again.

Setup can also run without its pages: `Tickpane_0.10.0_x64-setup.exe /S`
installs into the suggested folder, or the earlier one when updating; start
with Windows follows the same rule as the box, and it makes no desktop
shortcut (one made earlier stays). `/D=C:\Some\Folder` (last, without quotes)
picks the folder.

## Connecting your Todoist account

The first time, with Todoist as the source, the widget asks for your Todoist API
token. To use Notion instead, see [Using Notion](#using-notion).

1. In Todoist, open **Settings → Integrations → Developer** and copy your API
   token.
2. Paste it into the widget and press **Connect**.

Tickpane checks the token with Todoist and keeps it in Windows Credential
Manager, never in a file. If Todoist later stops accepting it, for example
because you made a new token, the widget asks you to reconnect.

With Todoist, the widget asks for changes about every 45 seconds, when you click it
(at most every ten seconds), and when you press its refresh button or
**Refresh** in the tray menu, so a task added from your phone or an AI chat
shows within a minute.

## Sources

Tickpane shows the tasks of one source at a time: Todoist or Notion. Choose it
in **Settings → Source**, under **Show tasks from**. Choosing the other one
switches the widget to it at once. Any ticked task of the source you leave is
sent first.

Each source keeps its own things:

- its own token, in Windows Credential Manager: "Tickpane: Todoist API token"
  for Todoist, and "Tickpane: Notion integration token" for Notion;
- its own copy of the tasks, kept on this PC, so switching back shows them at
  once, before the service has answered.

**Disconnect…** on a source's card removes only that source's token and its
copy of the tasks. Nothing changes in the service, and the other source stays
connected. The Notion mapping (the database and the properties it uses) is not
secret and stays in the settings, so connecting Notion again with a new token
goes straight back to the same database.

## Using Notion

Tickpane reads a Notion database in which each row is a task. Notion gives
access to a database through an integration, so you create one first and then
share the database with it.

1. **Create the integration.** In Notion, open Settings → Connections → Develop
   or manage integrations (or go to https://www.notion.so/profile/integrations),
   create a new integration, give it a name such as Tickpane, choose the
   workspace, and allow it to read content, update content and insert content.
   Copy its secret, the "Internal Integration Secret".
2. **Share the task database with it.** Open the database as a full page,
   choose ··· → Connections, and add the integration.
3. **Connect in Tickpane.** In **Settings → Source → Notion**, paste the secret
   and press **Connect**. Then choose the database under **Database**. Tickpane
   reads its properties and fills in a suggested mapping under **Mapping**:
   - **Name**: the title property. It is always set.
   - **Date**: a date property. It is required.
   - **Done**: a checkbox, or a status. For a status, tick the options that mean
     done under "Which options mean done", then choose the option that a ticked
     task is set to (**Ticking sets**) and the one that a restored task is set to
     (**Restoring sets**).
   - **Priority** (optional): a select. For each of its options, choose P1 to P4,
     or None.
   - **Project** (optional): a select or a relation to another database.
   - **Tags** (optional): a multi-select.

   Check the suggestion, change what is wrong, and press **Save**. When it says
   "Saved.", choose **Notion** under **Show tasks from**. The connect screen in
   the widget has the same paste field; after connecting there, choose the
   database in Settings.
4. **When the database changes.** Tickpane keeps each property by its id, not
   by its name, so renaming a property in Notion changes nothing. If a property
   the mapping uses is deleted, or changed to another type, the widget says so
   and Settings shows a red box with the message and a **Remap** button. Press
   it to choose the properties again. If the database is no longer shared with
   the integration, the widget and Settings say so: share it again (step 2), or
   choose another database.

**How fresh the Notion tasks are.** Notion limits each integration to about
three requests a second, and a big database takes a little while to read, so
the widget reads Notion more slowly than Todoist. It checks for changes about
every 45 seconds, reading only the pages that changed, and reads the whole
database again every 10 minutes. A page you delete in Notion disappears from
the widget within those ten minutes.

## What each source can do

| | Todoist | Notion |
| --- | --- | --- |
| Projects | Yes | Yes, when the mapping has a project (a select or a relation) |
| Labels and tags | Yes, labels | Yes, when the mapping has tags (a multi-select) |
| Priorities | P1 to P4 | P1 to P4, when the mapping has a priority property: each option gets its level |
| Times of day | Yes | Yes |
| Repeating tasks | Yes | No |
| Subtasks | Yes | No |
| Descriptions | Shown when you open a task | Read from the page's text when you open a task, read-only; **Open in Notion** is there too |
| Adding a task | Quick Add: the date, project, priority and labels are read from the text | The name, and a date field (a day and an optional time) |
| Done today, with Restore | Yes | Yes; the time shown is when the page was last edited, because Notion records no completion time |
| Saved filters and filter queries | Yes | No |

The widget hides what the chosen source cannot do, so with Notion there are no
repeat, subtask or filter controls, and no "In Todoist" line.

## The widget on your desktop

The widget sits on the desktop behind all your windows, at first in the top
right corner of the main screen. Press Win+D, or minimise your windows, to see
it; it never covers your work. To look at it without that, use the peek hotkey
(see [Peeking at your list](#peeking-at-your-list)).

To move or resize it, press the lock in its header ("Unlock to move and
resize"): drag the header to move it and an edge to resize it, then press the
lock again. **Lock position** in the tray menu does the same. Where it is and
how big it is are remembered.

Tickpane also has an icon in the notification area of the taskbar (it may be
among the hidden icons, under the arrow). Resting the pointer on it shows how
much is due and done, for example "Tickpane · 4 today, 1 overdue · 3 done": it
counts what the Today view lists, whichever view is showing, and what was
completed today (see [Done today](#done-today)). A left click shows or hides the
widget. A right click opens the menu:

- **Hide widget** / **Show widget**
- **Lock position**
- **Add a task…**, with its hotkey
- **Show in front**, with its hotkey
- **Refresh**
- **Settings…**
- a line saying where the widget is, normally "Pinned to desktop", and a line
  for a hotkey that does not work
- **Quit Tickpane**

Opening Tickpane from the Start menu while it runs shows a hidden widget again.

## Views

Click the title at the top of the widget to switch. The last view is remembered.

- **Today**: tasks due today, with overdue tasks listed first in red.
- **Upcoming**: overdue, then today and the next six days by day, then tasks
  with no date.
- **All projects**: every open task grouped by project; click a project to fold it.
- **A project**: one project, split by its sections.
- **A filter** (Todoist only): any saved filter, or a Todoist filter query you type (for
  example `p1 & today`).

Project views list top-level tasks and show how many open subtasks each has;
open a task to see them (see [Opening a task](#opening-a-task)).

When the source cannot be reached the widget keeps showing the last tasks it
received, with "offline · last updated HH:MM" at the bottom.

## Working with tasks

Every change is sent to the source you chose, Todoist or Notion. The widget shows
the change at once and then corrects itself from the service's answer.

- **Complete**: click the circle in front of a task. The task leaves the list
  straight away and an **Undo** bar shows for five seconds. The source is told
  only when that time is up, or when you quit, or when Windows shuts down or
  you sign out. A repeating task moves to its next date instead of
  disappearing (Todoist only). If the service cannot be reached, the task comes back with a
  short message.
- **Add**: press **+** at the top and type the task as you would in Todoist's
  Quick Add, for example `Call dentist tomorrow 9am #Personal p1 @phone`.
  Todoist reads the date, project, priority and labels out of the text, and
  the widget says what it made of it. Enter adds the task, Esc closes the box. With Notion there is no Quick Add: the
box has a date field (a day and an optional time) in its place.
- **Reschedule**: point at a task and press the calendar button, then
  **Today**, **Tomorrow**, **Next week** (the coming Monday), **Pick date** or
  **No date**. The time of day and any repeat rule are kept.
- **Move everything overdue to today**: where overdue tasks are listed (the
  Today and Upcoming views), press **Move to today** in the "Overdue" heading.
  It asks first, "Move all 5 to today?", and nothing is sent until you press
  **Move**; **Cancel**, Esc or eight seconds of doing nothing take the question
  back. Each task moves the way the **Today** button moves one: its time of
  day and its repeat rule are kept. If the service does not move some of them,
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
edits the task. One task is open at a time.

<p align="center">
  <img src="docs/screenshots/opened-task.png" width="360" alt="A task opened in its project's view, with its description, three subtasks and Open in Todoist">
</p>

- **The description**, as you wrote it in Todoist, or with Notion the text of
  the page, read when you open the task and never changed by Tickpane. It is shown as text: the
  common Markdown marks (bold, italics, headings, list marks) are taken off,
  and web addresses and Markdown links that lead to one (`http` or `https`)
  can be clicked and open in your default browser. Pointing at a link shows
  where it goes. Nothing else becomes a link, and nothing in a description
  can change how the widget looks or behaves. A long description shows its
  first lines until you press **Show all**.
- **Repeats …** (Todoist only): the rule of a repeating task, such as "every weekday 9:30".
- **The subtasks** (Todoist only), at every level, in Todoist's order, each with its date.
  Tick one off with its circle: it goes the way any task goes, with the same
  **Undo** bar. To add or change subtasks, open the task in Todoist.
- **Open in Todoist** opens the task in the Todoist desktop app if it is
  installed, and otherwise in your browser at `app.todoist.com`. With Notion
  the button is **Open in Notion**, which opens the page the same way, in the
  Notion app or at `notion.so`.

## Done today

Once you have completed a task today, the bottom of the widget says how many,
such as **3 done today**; the folded (compact) widget and the tray icon's
tooltip say it too. It counts the tasks completed anywhere: in the widget, in
Todoist's apps, on your phone. With Notion it counts the pages whose done property is set and
that were last edited today, because Notion records no completion time.
"Today" is the Today view's: your PC's date. A
repeating task counts each time you complete it.

Click the count to see the list in place of your tasks, newest first, each with
the time it was completed and its project. The ✕ at the top, Esc, or the count
again takes you back.

<p align="center">
  <img src="docs/screenshots/done-today.png" width="360" alt="The list of what was done today: three tasks, each with the time it was completed, its project and Restore">
</p>

- **Restore** brings a task back as not done, in Todoist too (in Notion, its
  done property is cleared). It shows in your
  list again at once, last among the tasks of its project or of the task it is
  under, which is where Todoist puts it back. If Todoist does not take it back,
  it returns to the list of completed tasks and the widget says why.
- **A repeating task** that you completed in the widget goes back to the date
  that was done, the way Undo does in Todoist's apps, and keeps repeating. One
  you completed elsewhere has **In Todoist** instead of Restore (Todoist only;
  Notion has no repeating tasks): Todoist's list
  of completed tasks does not say which date was done, so restore it in
  Todoist (point at "In Todoist" for the reason). Of a repeating task completed
  several times today, only the latest completion can be restored here.

For Todoist, the list is its list of completed tasks, with the ones completed in the
widget a moment ago that it does not have yet. If Todoist does not give its
list, which can be a limit of some Todoist plans, the widget lists only the
tasks completed in it and says so under the list. If the service cannot be reached,
the widget keeps the last list it got and says from when.

## Adding a task from anywhere

Press **Ctrl+Alt+T** in any program. A small box opens above your windows, on
the monitor you are working on, with the cursor already in it. Type the task as
you would in Todoist's Quick Add and press **Enter**. (With Notion, type the
name and choose the day and, if you like, the time.) With Todoist, the box says what Todoist
made of the text, for example "Added to Personal · Tomorrow 9:00 AM · P1",
closes by itself, and the keyboard goes back to the window you were in. The
task shows in the widget straight away.

<p align="center">
  <img src="docs/screenshots/quick-add.png" width="600" alt="The quick add box just after adding a task: Added to Home, Tomorrow 10:00 AM, P2">
</p>

- **Esc** closes the box and forgets what you typed. A click anywhere else
  closes it too, and keeps what you typed for the next time.
- If the task could not be added, the box stays open with your text and the
  reason. If you had closed it in the meantime, it comes back to tell you,
  without taking the keyboard away from what you are doing.
- If the chosen source is not connected, the box says so and points you to the widget.
- **Add a task…** in the tray menu opens the same box.

## Peeking at your list

Press **Ctrl+Alt+W** in any program. The widget comes in front of your windows,
with the keyboard on your list, so you can look without pressing Win+D. A
folded (compact) widget opens out for as long as it is in front, and a widget
you hid from the tray shows for as long too. Tickpane asks the source for what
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

## Reminders

When a task has a time of day, Tickpane shows a Windows notification at that
time, or as long before it as you choose in the settings. A task with only a
date gets none. The notification shows the task's name, and under it the time
and the project, for example "9:30 AM · Work". It stays on the screen until you
answer it:

<p align="center">
  <img src="docs/screenshots/reminder.png" width="400" alt="A Tickpane reminder in the corner of the screen: Call the dentist for a check-up, 8:25 PM, Personal, with Done and Snooze 10 min">
</p>

- **Done** completes the task the way ticking it in the widget does: the
  widget's **Undo** bar shows for five seconds, then the source is told, and the
  task counts in [Done today](#done-today).
- **Snooze 10 min** puts the reminder away and brings it back ten minutes
  later, marked "Snoozed". Nothing changes in the service.
- **A click on the notification** brings the widget in front of your windows,
  as the peek hotkey does, with the task opened and the keyboard on it. If the
  view that is showing does not list the task, the widget switches to Today, or
  to Upcoming for a task due later in the week. Esc puts the widget back.
- **The ✕** moves it to Windows' notification centre, where it can still be
  clicked while Tickpane runs.

Each occurrence is announced once, even if Tickpane restarts in between; the
next date of a repeating task is a new occurrence. Just before it shows a
reminder, Tickpane checks the task as it is then, so a task completed or moved
in the meantime is not announced, and a reminder still on the screen goes away
by itself once its task is completed or moved, here or anywhere.

**After sleep, or when Tickpane was not running**, you do not get a pile of
notifications: the reminders that came due meanwhile, in the last three hours,
are named together in one, such as "3 reminders came due while your PC was
asleep", or, if there was just one, it shows on its own with "Came due while
your PC was asleep" under it. Older ones simply show as overdue in the widget.
Tickpane waits for its first look at the source after waking before it decides,
so a task added on your phone meanwhile counts too.

**In the settings**, under "Reminders": switch them off or on, choose **When**
(On time, 5 min, 10 min, 15 min, 30 min or 1 hour before), and press **Show a
test reminder** to see one; clicking it brings the widget to the front.

**What Windows decides.** Windows shows Tickpane's notifications under the name
and icon of the Start menu shortcut that Setup makes, so reminders need the
installed copy: a copy started from a build folder, without that shortcut,
shows none. Do not disturb is Windows' own as well: while it is on, Windows
keeps notifications in the notification centre, or lets reminders through if
you allowed that in its settings (Settings → System → Notifications). You can
also switch Tickpane's notifications off there; Tickpane's settings screen
then says so.

The buttons and the click work while Tickpane runs, which it does all day in
the tray. A notification from before Tickpane last started cannot be answered
any more, so Tickpane takes those away when it starts, and Windows drops them
when the PC restarts.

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

<p align="center">
  <img src="docs/screenshots/settings.png" width="400" alt="The settings window: the two hotkeys, glass opacity, width, text size, compact and the first skins">
</p>

- **Hotkeys**: see [Changing the hotkeys](#changing-the-hotkeys) below.
- **Glass opacity**: how dense the widget's glass is, from 20% (most of the
  desktop shows through) to 100% (a solid colour). 60% is how it starts.
- **Width**: 280 to 800. The edge of the widget that is nearer the edge of
  the screen stays where it is. To move the widget or change its height,
  unlock it and drag.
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

  <img src="docs/screenshots/compact.png" width="408" alt="The widget folded by Compact: Today, 7 tasks, 2 overdue, 3 done">

- **Reminders**: on or off (on to begin with), **When** they come (On time,
  which is how they start, or 5, 10, 15 or 30 minutes or an hour before), and
  **Show a test reminder**. A line under them says so when Windows will not
  show Tickpane's notifications. See [Reminders](#reminders).
- **Start with Windows**: starts Tickpane when you sign in. It is for your
  Windows account only and needs no administrator rights. Setup sets it the
  way you left the box on its first page. The switch shows what Windows really
  has registered, not what Tickpane remembers: if you switch Tickpane off in
  Task Manager's "Startup apps", the screen says so, and turning the switch on
  here switches it on there too. The entry holds the place of the program
  file that was running when it was set. If you run another copy of Tickpane,
  the screen says that Windows starts another copy and offers **Start this
  copy instead**; if the old copy is gone, Tickpane corrects the entry by
  itself the next time it starts.
- **Source**: chooses Todoist or Notion under **Show tasks from**, and has a card
  for each: the entry in Credential Manager that holds its token, **Disconnect…**
  (see [Disconnecting and uninstalling](#disconnecting-and-uninstalling)), and
  for Notion the database and the mapping (see [Using Notion](#using-notion)).
  While a source is not connected you can connect it here.

### Changing the hotkeys

Under "Hotkeys" there is a field for each: **Quick add** and **Peek**.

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

## Skins

Tickpane comes with four skins: Default (the dark smoked glass), Midnight (deep
blue), Paper (light, for light wallpapers) and High contrast.

<p align="center">
  <img src="docs/screenshots/skins.png" width="720" alt="The widget in the Midnight, Paper and High contrast skins">
</p>

Choose one in
Settings, under Skin. To add one, use Install a skin… in the same place, or drop
a `.tickpane-skin.json` file on the settings window. A skin is one JSON file
with colours, glass, font, shape and spacing values, and no code. The guide for
writing one is [docs/skins.md](docs/skins.md).

## Where your data is kept

| What | Where |
| --- | --- |
| The program | `%LOCALAPPDATA%\Tickpane`, or the folder you chose: `tickpane.exe` and `uninstall.exe` |
| API tokens | Windows Credential Manager (Control Panel → Credential Manager → Windows Credentials), entries "Tickpane: Todoist API token" and "Tickpane: Notion integration token" |
| Position, lock state, last view, the settings, the source in use and the Notion mapping (not secret) | `%APPDATA%\com.bostan7.tickpane\settings.json` |
| Installed skins (the files as you installed them) | `%APPDATA%\com.bostan7.tickpane\skins` |
| Last known tasks, and the tasks completed in the widget in the last two days (plain text, for offline use and for "done today") | `%LOCALAPPDATA%\com.bostan7.tickpane\cache.json` (Todoist) and `cache-notion.json` (Notion) |
| Which reminders were shown, and snoozed ones (task ids and times; a snoozed one also its name) | `%LOCALAPPDATA%\com.bostan7.tickpane\reminders.json` |
| The web view's own files | `%LOCALAPPDATA%\com.bostan7.tickpane\EBWebView` |
| Start with Windows, while it is on | Registry, `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`, value "Tickpane"; Task Manager's note, when you switch it off there, under `...\Explorer\StartupApproved\Run` |
| What Setup leaves for Windows and for the next Setup | `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tickpane` (the entry in Installed apps) and `HKEY_CURRENT_USER\Software\Antonie Bostan\Tickpane` (the folder it installed into) |

Setup also makes the Start menu shortcut and, if you ticked it, the desktop
one. Tickpane itself sends nothing anywhere but to the service you chose, Todoist or Notion.

If `settings.json` cannot be read, for example after it was changed by hand,
Tickpane does not throw it away. It starts with its default settings, moves the
file aside as `settings.unreadable.json` in the same folder, and tells you so
in the widget, in the settings screen and in the tray icon's tooltip, until you
dismiss the message. To get your settings back, repair that file, quit
Tickpane, and rename it to `settings.json`.

## Disconnecting and uninstalling

**To disconnect** a source, open **Settings…**, and under **Source** press
**Disconnect…** on its card. After you confirm, its token is removed from
Credential Manager and its copy of the tasks is deleted from this PC. If it is
the source in use, the widget goes back to its connect screen. Nothing changes
in Todoist or in Notion, and the other source stays connected. A task you
ticked a moment before is still sent first.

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
  (the installed skins with them), and the tokens of both sources, which Tickpane removes from Credential Manager itself, the
  same way **Disconnect** does. **Show details** in the uninstaller then
  lists "Removed the Todoist and Notion tokens from Windows Credential Manager."

Either way nothing changes in Todoist or in Notion.

## Troubleshooting

**A hotkey does nothing, or the widget says "Ctrl+Alt+T unavailable".**
Another program holds that combination. Tickpane keeps running and says so at
the bottom of the widget (point at it for the whole message) and in the tray
menu, and it takes the hotkey over as soon as the other program lets go of it.
Meanwhile the tray menu items **Add a task…** and **Show in front** do the
same. To use another combination, change it in the settings (see
[Changing the hotkeys](#changing-the-hotkeys)).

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
with the integration again (step 2 of [Using Notion](#using-notion)), or press
**Remap** in Settings and choose the properties again.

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
  stand-in for the Todoist API (see [Testing](#testing)). Release builds,
  which is what Setup installs, ignore it and always talk to Todoist.

## Building from source

Requirements: Windows 11, Node 20 or newer, Rust (stable, MSVC toolchain), the
Microsoft C++ Build Tools and the WebView2 runtime. Tauri is held at 2.11 (the
`tauri` crate and the npm packages `@tauri-apps/api` and `@tauri-apps/cli`
together).

```
npm install
npm run tauri dev
```

To build the installer:

```
npm run tauri build
```

It ends with `src-tauri/target/release/bundle/nsis/Tickpane_0.10.0_x64-setup.exe`,
and the program on its own at `src-tauri/target/release/tickpane.exe`. The
first time, the Tauri CLI downloads NSIS and its `nsis_tauri_utils` plugin into
`%LOCALAPPDATA%\tauri\NSIS`. To build only the program, without the installer:

```
npm run tauri build -- --no-bundle
```

The version number is in three files that move together: `package.json`,
`src-tauri/Cargo.toml` (shown in the settings screen) and
`src-tauri/tauri.conf.json` (used by Setup to tell an update from a
reinstall), and in the root entries of the two lock files.

### The installer

Setup is the NSIS installer that Tauri's bundler makes from its own template
(`bundle.windows.nsis` in `src-tauri/tauri.conf.json`: per-user, with the
app's icon). `src-tauri/installer/hooks.nsh` adds Tickpane's parts: the start
with Windows box on the first page, the unticked desktop shortcut, closing a
running Tickpane with `--quit` before installing or uninstalling, and on
uninstall removing the startup entry, its note, the folder note and, when
asked, the token through `--remove-token`. The file explains each part. A test
in `src-tauri/src/autostart.rs` checks that it writes the startup entry the
app reads, and one in `src-tauri/src/main.rs` that it calls the program and
the switches by their right names.

The identifier `com.bostan7.tickpane` in `tauri.conf.json` names the folders
with the settings and tasks; changing it would leave every installed copy's
data behind. It is also the app ID (AppUserModelID) that Tauri's template puts
on the Start menu shortcut, and the one Tickpane shows its notifications under
(`src-tauri/src/toasts.rs`), which is how Windows names them "Tickpane" with
its icon.

### Testing

`npm test` (view, date and edit rules, the subtasks of an opened task, how a
description is shown, what the keys do in the list, the hotkey fields, the
appearance settings, the reminders' schedule and what counts as done today),
`npm run check` (types) and `cargo test` in `src-tauri` (parsing, commands,
snapshot, settings and the unreadable-file handling, both hotkeys, which
addresses may be opened and how, the startup entry and what the installer
writes, window placement, the tray menu and tooltip, when a reminder shows or
is named with what was missed, the notifications' text, the list of completed
tasks and how a completion is taken back).

The `tools` folder holds what is needed to try Tickpane without a Todoist
account and without touching the copy you use. Each file explains its use at
the top.

- `mock-todoist.mjs` is a stand-in for the Todoist API, to which a debug build
  started with `TICKPANE_API_BASE` talks. Such a run keeps to itself: its token
  is the Credential Manager entry "Tickpane (mock API): Todoist API token", its
  startup entry is called "Tickpane (mock API)", and its settings and cache are
  in a `mock` folder inside the two folders named above. Its tasks are made
  for trying odd cases; started with `demo` after the port, it serves
  ordinary-looking ones instead. It keeps a history of completed tasks and
  answers the completed-tasks list; control addresses add a task due in a few
  seconds (for a reminder), complete or move one "elsewhere", and make the
  completed-tasks list refuse (as a plan limit might) or fail. A debug build
  shows its notifications under the installed Tickpane's name, marked
  "[Test]" and without sound.
- `mock-notion.mjs` is a stand-in for the Notion API, to which a debug build
  started with `TICKPANE_NOTION_API_BASE` talks. It has four databases (tasks
  with a checkbox, a status board, projects and a notes database with no date),
  and control addresses to edit, trash or unshare pages and to break a
  property, so the Notion mapping and its messages can be tried. It has its own
  token and its own settings folder, as the Todoist stand-in does.
- `screenshots.ps1` takes the pictures in this README, from a debug build
  talking to the stand-in's demo tasks. Since the glass is Windows' blur of
  what lies behind it, the windows are photographed on screen, in front of a
  plain backdrop the script puts up on every monitor for about a minute; it
  checks that no other program's window lies over a picture. The reminder is
  a real notification, shown with a release build's look
  (`TICKPANE_PLAIN_TOASTS=1`, debug builds only), found by what changed in the
  corner of the screen, and taken away afterwards. A running Tickpane has to
  be closed first (`-CloseRunningCopy` does it).
- `cdp.mjs` drives the pages (widget, quick-add box, settings window) through
  the DevTools port.
- `widget-tests.ps1` drives the widget through UI Automation and can play a
  Windows shutdown; `hotkey-tests.ps1` presses the quick add hotkey with real
  key input; `peek-tests.ps1` tries each way into and out of a peek;
  `verify-pinning.ps1` shows where the widget is in the window stack.
- `installer-tests.ps1` tests Setup with a test build of it, made from
  `tools/installer-test`: called "Tickpane Installer Test", with its own
  identifier, program file and startup entry ("Tickpane (mock API)"), and the
  stand-in's address built into its program (`TICKPANE_BUILT_IN_API_BASE`,
  which only debug builds read), so a copy it installs uses the stand-in
  however it is started. `-Build` makes two versions (0.10.0 and 0.10.1); without
  switches it installs into a folder of its own over a copy run from another
  folder, starts the installed copy as Windows would at sign-in, updates it
  without being told the folder, tries the startup entry in each state and
  uninstalls; `-Gui` also clicks through the pages, found with UI Automation. It checks first that it cannot reach the real Tickpane, and
  afterwards that the real entries are as they were, and removes what it made
  (`-Cleanup` does only that).

## How the desktop pinning works

The widget is an ordinary top-level window that is kept immediately above the
window that hosts the desktop icons. That window is normally at the very bottom
of the window stack, so the widget sits behind everything. When you press Win+D,
Windows raises the desktop above your other windows and the widget follows it,
so it stays visible.

If no Explorer desktop is found, the widget falls back to a plain
always-on-bottom window and the tray menu says so (see
[Troubleshooting](#troubleshooting)).

A peek is the one time the widget leaves that place: it comes to the top of
your ordinary windows (not above windows that are kept on top, such as the
taskbar) and takes the keyboard. It holds the place only for as long as it
has the keyboard. Whatever takes the keyboard from it, or locks the screen, or
restarts Explorer, sends it straight back above the desktop.

The settings window and the quick-add box are separate windows. Opening,
moving or closing them does not change where the widget is in the stack.

## Licence

MIT. See [LICENSE](LICENSE).

Setup is built by Tauri's bundler (MIT or Apache-2.0) from its NSIS template,
with NSIS (zlib licence) and Tauri's `nsis_tauri_utils` plugin.
