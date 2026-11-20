# Settings and hotkeys

[← Back to the README](../README.md)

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
  <img src="screenshots/settings.png" width="400" alt="The settings window: the two hotkeys, glass opacity, width, text size, compact and the first skins">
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

  <img src="screenshots/compact.png" width="408" alt="The widget folded by Compact: Today, 7 tasks, 2 overdue, 3 done">

- **Reminders**: on or off (on to begin with), **When** they come (On time,
  which is how they start, or 5, 10, 15 or 30 minutes or an hour before), and
  **Show a test reminder**. A line under them says so when Windows will not
  show Tickpane's notifications. See [Reminders](using.md#reminders).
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
- **Day at a glance**: see [below](#day-at-a-glance).
- **Google**: the OAuth client ID and secret (**Save client**), the sign-in, and
  the calendars for the widget. Under **Sign in for** are **Google Tasks**,
  **Google Calendar** and, under Calendar, **Add and change events on my own
  calendars**, with the note "Tickpane never sends invitations or updates to
  guests. Events with guests stay read only." Leave that box unticked and the
  calendar is read only. Once signed in, the screen says what was allowed, for
  example "Google Tasks and Google Calendar (add and change events)", and either
  "Tickpane can add and change your own events without guests, on calendars you
  own. It never sends invitations or updates to guests." or "Events are read
  only.". When Calendar was allowed read only, it also says how to add the
  permission and offers **Sign in again to add and change events** (see
  [Adding and changing events](sources.md#adding-and-changing-events)). In the
  list of calendars, one that Tickpane cannot change is marked "read only". It starts with the text "Tickpane signs in to
  Google with an OAuth client you create once in Google Cloud. The Google
  setup guide, docs/sources.md on Tickpane’s GitHub page, walks you through
  it." See
  [Using Google](sources.md#using-google-tasks-and-calendar).
- **Microsoft**: the app registration (**Application (client) ID** and
  **Directory (tenant)**, empty meaning "common"; **Save app registration** and
  **Forget app registration**), the ticks **Microsoft To Do** and **Outlook
  Calendar (read only)**, **Sign in with Microsoft**, and the calendars for
  the widget. While the sign-in waits it says "Finish signing in in your
  browser." with **Open the sign-in page again** and **Cancel**. Once signed
  in it says "Signed in to Microsoft (personal account)" or "(work or school
  account)" and what was allowed, and has **Sign out of Microsoft**, after which
  it shows the note about removing Tickpane's permission at Microsoft. Under
  "Outlook calendars in the widget" you tick the calendars you want; it says
  "Tickpane only reads them. Their events show in Today, the Timeline and
  Upcoming." The
  section starts with a short numbered list for making your own app
  registration, with a link to
  [Using Microsoft](sources.md#using-microsoft-to-do-and-outlook).
- **Source**: chooses Todoist, Notion, Google Tasks, Microsoft To Do or Markdown notes ("On this
  PC", no account) under **Show tasks from**, and has a card for each: the entry in Credential Manager that holds its token
  or sign-in, **Disconnect…** (see
  [Disconnecting and uninstalling](install.md#disconnecting-and-uninstalling)), and for
  Notion the database and the mapping (see [Using Notion](sources.md#using-notion)). The
  Google Tasks card says "Sign in with Google in the Google section below." while
  you are not signed in, and the Microsoft To Do card sends you to the Microsoft
  section the same way. **Disconnect…** on the Microsoft To Do card signs you out
  of Microsoft. While a source is not connected you can connect it here.
  The **Markdown notes** card says "On this PC, no account". While it is not
  connected, **Keep my tasks on this PC** makes the `Tickpane` folder in your
  Documents with `Tickpane.md` in it (an existing folder is used as it is) and
  makes it the source in use in one click. **Choose another folder…** picks any
  other folder instead, such as an Obsidian vault. Once connected, the card
  also has **Open folder** and **Change folder…**. See
  [On this PC](markdown.md#keeping-your-tasks-on-this-pc).

### Day at a glance

- **Morning summary**: on or off (on to begin with). Once a day, a quiet
  notification says what today holds: "Today: 4 tasks, 2 events", the first
  items and how many are overdue. If the PC is off at that time, it comes when
  it starts, up to four hours later. See
  [The morning summary](using.md#the-morning-summary).
- **Time**: when the summary comes; 08:00 to begin with. It is off (greyed)
  while the summary is off.
- **Show it now** shows the summary at once, to see what it looks like, and
  says "Sent".
- **Done history**: Tickpane keeps what you complete, on this PC only, for the
  week over Done today and the streak (see [Done today](using.md#done-today)).
  It is not in backups. **Clear history** asks "Clear the history?"; **Yes**
  erases it, and the week and the streak start again from what you complete
  next.

### Several monitors

The widget remembers its place for each arrangement of monitors (which
monitors, their sizes, positions and scaling). When you plug in or remove a
monitor, or change its scaling, it goes to the place it had the last time you
had that arrangement. If the monitor it was on is gone and it has no saved
place for the new arrangement, it moves to the main monitor, keeping its
corner. Quick add opens on the monitor you are working on, and the settings
window opens beside the widget, on the widget's monitor.

### Back up and restore

Under "Back up and restore", **Export…** saves one file, `Tickpane
backup <date>.tickpane-backup.json`, wherever you choose. It holds your
settings (hotkeys, appearance, reminders, the morning summary and its time, the
view, the widget's place), the
Notion mapping, your chosen calendars and the skins you installed. It never
holds a sign-in, a token, the Google client ID and secret, the Microsoft app
registration or the done history: connect those
again on the new PC.

**Import…** opens a file and first shows a preview of what would
change, which skins would be installed (and which are not valid), and anything
in the file that could not be read. Nothing changes until you press the button
that applies it. A backup never changes the source you use, and it does not
sign you in to anything. The Notion mapping is put to use only when Notion is
connected.

### Troubleshooting

**Copy diagnostics** copies a plain-text report to the clipboard and says
"Copied". It holds the Tickpane and Windows versions, the source in use and what
it can do, whether the last syncs worked, how many changes wait to be sent (not
which), the monitors' count and scaling, the settings without anything
personal, and the last warnings and errors from the log. It never holds a
token, a secret, a task name, a note, a Notion name or id, or your user folder.
**Open log folder** opens the folder with the log in Explorer. Nothing is sent
anywhere by Tickpane; you decide whether to paste the report somewhere. See
[Troubleshooting](troubleshooting.md#sending-a-useful-report).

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

---

[← Back to the README](../README.md)
