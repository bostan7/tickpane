# Using Tickpane

[← Back to the README](../README.md)

## The first start

The first time, the widget asks "Where should Tickpane keep your tasks?". **No
account is needed**: press **Keep my tasks on this PC**. Tickpane makes a
`Tickpane` folder in your Documents with one text file, `Tickpane.md`, and keeps
your tasks there. You can open the file in any text editor, such as Notepad.
Todoist, Notion, Google Tasks and Microsoft To Do are under it, as "Or use an
account". An
existing copy of Tickpane never asks: it opens with the source it had. See
[On this PC](markdown.md#keeping-your-tasks-on-this-pc) for what it makes and
its limits (dates only, no times of day).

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
- **Timeline**: today on one time axis, with your calendar events (see
  [The Timeline](#the-timeline)).
- **Upcoming**: overdue, then today and the next six days by day, then tasks
  with no date.
- **All projects**: every open task grouped by project; click a project to fold it.
- **A project**: one project, split by its sections.
- **A filter** (Todoist only): any saved filter, or a Todoist filter query you type (for
  example `p1 & today`).

Project views list top-level tasks and show how many open subtasks each has;
open a task to see them (see [Opening a task](#opening-a-task)).

When the source cannot be reached the widget keeps showing the last tasks it
received, with "offline · last updated HH:MM" at the bottom. You can keep
working; see [When you are offline](#when-you-are-offline).

## Several sources at once

When you show the tasks of two or more sources (see [Showing several sources
at once](sources.md#showing-several-sources-at-once)), the widget has a few
more things. With one source shown, none of them appears and the widget is as
described everywhere else on this page.

- **The source mark.** Each task has a small coloured square, one colour for
  each source (a project keeps its round dot). Point at it to see the source's
  name. The place under the task's name reads "Todoist · Work": the source,
  then the project. A task with no project shows the source's name alone, such
  as "Notion". The same marks and names are
  in search results, in Done today, in the list of waiting changes and on the
  focus card. The colours are part of the skins (see [docs/skins.md](skins.md)).
- **All projects** is grouped by source: each source's name, with its mark, as a
  heading, then its projects, then its tasks that have no project. A source with
  no open tasks has no heading.
- **The view menu** lists the projects under each source's name too, and the
  title of a project's view reads "Todoist · Work". Saved filters are
  under "Todoist filters".
- **Adding a task.** In the add box and in quick add, a row of buttons under
  "Add the task to" has one for each source a task can go to. It starts on the
  default source ("New tasks go here" in Settings), or on the source of the
  project you are viewing. Pick another to add the task there. The source you
  pick decides how the text is read: Todoist reads it itself, as its Quick Add
  does; the others use Tickpane's own reading (see [Typing a
  task](#typing-a-task-dates-priority-project-and-labels)), with that source's
  own dates, projects and labels, and its date field and **List** chooser where
  it has them. The list chooser lists the projects of the source picked.
- **A source in trouble.** If a source is offline, signed out, refusing
  requests or needs setting up, the widget says so in one line under the header
  that names the source, for example "Notion is offline · last updated 10:42",
  "Notion could not be reached yet" or "Notion needs setting up in Settings.".
  For a source that was signed out or needs setting up, the line has a
  **Settings** button. The tasks of the other sources are unaffected. See
  [Troubleshooting](troubleshooting.md#one-source-shows-a-notice-line).
- **Done today and the waiting list** name each task's source, as the list of
  tasks does. **Restore** and **Discard** go to that task's own source.
- **Undo, D, Alt+↓ and Alt+↑, dragging and the focus task** work on each task by
  its own source's rules. **Undo** brings back what you last ticked or moved,
  whichever source it was in.
- **Search, the Timeline, Upcoming, Today, the counts, the reminders and the
  morning summary** cover the tasks of all the shown sources together.
- **When there is nothing to show.** If no shown source is connected, the widget
  shows the connect screen of the default source.

## The Timeline

Open the title at the top of the widget and choose **Timeline** ("Today laid out
by time, with your events"). It has the same tasks as Today, with the same
counts, laid out by the clock.

- **Overdue** tasks come first, with **Move to today** as in Today.
- **All day** holds all-day events, events that began on an earlier day and
  still run, and today's tasks that have no time.
- Below that is the axis: each event and each task with a time, in order of
  start, on a thin line. An event shows its start and end time. At the same
  start, events come before tasks. The ones that are over are dimmed.
- **Free time** between two items is drawn as a gap, taller the longer it is.
  A gap of an hour or more says when you are free, for example "Free
  10:00–12:00".
- **The now line** is marked "Now" with the time, and moves with the clock.
- If nothing today has a time, the axis says "No times today".

Tasks are the same rows as everywhere, so ticking, editing, opening, **D**,
**F**, dragging and the keys work as they do in Today. Events are the rows
described under [Calendar events](#calendar-events). The events are the
Google Calendar ones you chose in Settings → Google and the Outlook ones you
chose in Settings → Microsoft; without them the axis holds only your tasks
that have a time.

## Working with tasks

Every change is sent to the source you chose: On this PC, Todoist, Notion, Google Tasks or Microsoft To Do. The widget shows
the change at once and then corrects itself from the service's answer.

- **Complete**: click the circle in front of a task. The task leaves the list
  straight away and an **Undo** bar shows for five seconds. The source is told
  only when that time is up, or when you quit, or when Windows shuts down or
  you sign out. A repeating task moves to its next date instead of
  disappearing (Todoist only). If the service cannot be reached, the task
  stays out of the list and is completed there once it can be (see "When you
  are offline"); if the service refuses it, the task comes back with a short
  message.
- **Add**: press **+** at the top and type the task as you would in Todoist's
  Quick Add, for example `Call dentist tomorrow 9am #Personal p1 @phone`.
  Todoist reads the date, project, priority and labels out of the text, and
  the widget says what it made of it. Enter adds the task, Esc closes the box. With Notion there is no Quick Add: the
box has a date field (a day and an optional time) in its place. With Google
Tasks the box has a date field (a day only) and a **List** chooser, because every
Google task belongs to a list. Microsoft To Do is the same: a day only, and a
**List** chooser. If you have allowed Tickpane to change your Google
calendar, the box also has **Task** and **Event** buttons (see
[Calendar events](#calendar-events)).
- **Reschedule**: point at a task and press the calendar button, then
  **Today**, **Tomorrow**, **Next week** (the coming Monday), **Pick date** or
  **No date**. The time of day and any repeat rule are kept. Each such move can
  be undone for five seconds (see [Moving a task to another day](#moving-a-task-to-another-day)).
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
  <img src="screenshots/opened-task.png" width="360" alt="A task opened in its project's view, with its description, three subtasks and Open in Todoist">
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

## Calendar events

Events from the Google calendars you chose in Settings → Google, and from the
Outlook calendars you chose in Settings → Microsoft, show in Today, the
Timeline and Upcoming, in one list sorted by time. All-day events are at the
top of each day. Click an event to open its details, with **Open in Google
Calendar** or **Open in Outlook**. Events are not tasks: they are not counted,
not in Done today, and not in reminders. By default they are read only, and
Outlook events always are.

If you ticked **Add and change events on my own calendars** when you signed in
to Google (see [Adding and changing events](sources.md#adding-and-changing-events)),
you can change some of the Google ones:

- **Add an event.** Press **+**, or open quick add, and choose **Event** (next
  to **Task**). Give the name, the day (or **All day**, with a last day), the
  start and end time (for example `14:30` or `2pm`; an end before the start is
  on the next day), and the calendar, then press **Add**. A new event starts
  today at the next half hour and lasts 30 minutes. The box then says, for
  example, "Added “Dentist” to Personal, Mon 16 Nov, 09:00". Only the calendars
  you own that the widget shows are offered. There is no Undo for adding.
- **Edit.** Open the event and press **Edit** to change its name, day or
  times, then **Save**.
- **Delete.** Open the event and press **Delete**. The event leaves the list at
  once and an **Undo** bar shows for five seconds; Google is told only when
  that time is up. If the widget closes within the five seconds, nothing is
  deleted.
- **Move to another day.** Drag the event by its name onto **Today** or
  **Tomorrow**, or onto a day in **Upcoming**, as you drag a task. It keeps its
  time of day and its length.
- **Undo.** Moving or changing an event shows an Undo bar ("Moved “Dentist” to
  Tomorrow", "Changed “Dentist”"). **Undo**, or **Ctrl+Z**, sends the old name
  and times back.
- **A repeating event.** A change, a move or a delete applies to that one
  time only. The rest of the series stays as it was.
- **Add to calendar.** Open a task and press **Add to calendar** to block time
  for it. The add box opens on **Event**, filled in with the task's name, its
  day and its time (or the next half hour from now, for 30 minutes). Change
  what you like and press **Add**. The task is not changed.

Tickpane changes only your own events that have no guests, on calendars you own.
It never sends an invitation or an update. Any other event, such as one with
guests, one someone else organised, one on a calendar shared with you, or a
birthday, is read only, and its details say why. If Google cannot be reached,
the change is refused and nothing changes; events have no waiting list.

## When you are offline

If Todoist, Notion, Google Tasks or Microsoft To Do cannot be reached, you can still tick,
add, edit, reschedule and move tasks, and restore a task from the done list.
Each change shows at once, with a small clock mark on the task, and the bottom
of the widget (and the tray icon's tooltip) says how many are waiting, for
example "2 waiting to send".

Click that count to see the list in place of your tasks: each change, when you
made it, and why it is still waiting ("could not reach Todoist", "Tried 3
times"). **Discard** takes a change out of the queue, and the task goes back to
what the service has. An add that may have reached the service already, because
the answer never came back, asks first. Esc or the count again closes the list.

- The changes are sent in the order you made them as soon as the service can be
  reached again. They are kept on disk, so a restart or a Windows shutdown does
  not lose them.
- A task you added offline cannot be ticked, edited or moved until it has been
  sent; you can discard it from the list.
- If something was changed elsewhere in the meantime, for example you
  rescheduled the same task on your phone, Tickpane does not overwrite it. It
  leaves that part out and a message says which task and why.
- Changes the service refuses, such as a task that no longer exists, are not
  kept: the message says why, as before.
- You cannot switch source, hide a source's tasks (or change the Notion
  database) while changes are waiting. Wait until they are sent, or discard
  them. **Disconnect** goes
  ahead and drops them, and says how many.

## Finding a task

Press **Ctrl+F**, or the magnifier button in the header, to search your tasks.
Ctrl+F works whenever the widget has the keyboard, and while you are peeking.
The search box opens where the add box is, with the cursor in it; press Ctrl+F
again to select what you have typed. The list shows what matches as you type,
in place of the view, and the line under the box says how many tasks match.

The search looks at:

- **Names**, of every open task, subtasks included.
- **Descriptions**, where the source sends them with the task: Todoist, and
  Google Tasks and Microsoft To Do (their notes). Notion's page text is not searched, because Notion
  sends it only when you open a task.
- **Projects**: Todoist projects, the lists of Google Tasks and Microsoft To Do, Notion's project
  property if you have mapped one, and with Markdown notes the note a task is
  in.
- **Labels**: Todoist labels, Notion's tags if you have mapped them, and the
  #tags of a Markdown task. You can type a label with its sign, `#errand` or
  `@phone`, or without it.

Calendar events are not searched, and neither are completed tasks or tasks of
an archived project. Capitals and accents do not matter: "scoala" finds
"Școală". Every word you type must be found somewhere in the task, in any
order. The places where the words are found are highlighted in the name, the
project, the labels and a short piece of the description. The best matches
come first; at most 50 are listed, and if more match, the line says so
("Showing 50 of 120. Type more to narrow it.").

The search runs on the copy of your tasks kept on this PC, so it works when
the internet is down. It finds what the widget had at its last update.

With the search open:

- Type to narrow the list. **Down** goes to the first result, and **Up** from
  the first result goes back to the box. **Enter** in the box opens the first result.
- On a result, **Up**, **Down**, **Home** and **End** move, **Space** completes
  it, and **Right** and **Left** open and close it where it is. **D**,
  **Alt+Down**, **Alt+Up** and **F** work on it as they do on any task (see
  [Moving a task to another day](#moving-a-task-to-another-day) and
  [Focus task and timer](#focus-task-and-timer)).
- **Enter** on a result closes the search and shows the task: the widget opens
  a view that lists it (the view on screen if it lists the task, otherwise
  Today, Upcoming, the task's project or All projects), opens the task there
  and puts the keyboard on it.
- **Esc** clears the search and closes it, and the keyboard goes back to the
  row it was on before. During a peek, Esc does not also put the widget back.
  If you pressed Ctrl+F while typing a new task in the add box, the add box
  comes back with what you had typed.

## Moving a task to another day

**Drag** a task by its text, not its circle or its buttons, onto **Today** or
**Tomorrow**. Those two targets appear at the top of the list while you drag,
in every view. In **Upcoming**, every day of the week gets a heading while you
drag, empty days too, and **No date** takes the task and removes its date. The
drag starts once the mouse (or pen) has moved a few pixels. The list scrolls
by itself when the pointer is near its top or bottom edge. Press **Esc** to
cancel, or let go somewhere that is not a target.

The keyboard does the same on a selected task:

- **D** opens the day picker (**Today**, **Tomorrow**, **Next week**, a
  calendar, **No date**), with the keyboard in it.
- **Alt+↓** moves the task one day later. A task with no date, or an overdue
  one, goes to today.
- **Alt+↑** moves it one day earlier, but never before today, so a task that is
  due today does not move.

Dragging and these keys work on the tasks of a list, not on the subtasks shown
under an opened task.

The keyboard stays on the task after it moves. The time of day and the repeat
rule are kept, as with the reschedule buttons. Google Tasks, Microsoft To Do and Markdown notes
keep only dates, so no time is ever added to one of their tasks. With Markdown
notes a move changes only the date on the task's line; the task stays in its
note.

After any single move (a drag, the keys, the picker or the reschedule buttons)
the **Undo** bar shows for five seconds: "Moved “Write report” to Tomorrow", or
"Removed the date of “Write report”" when it had none. **Undo**, or Ctrl+Z,
puts the old date back. A completion replaces this undo. **Move everything
overdue to today** has no Undo.

## Focus task and timer

Pick the one task you are working on as your focus. Point at a row and press
the target button, **Focus on this**, or select the row and press **F**. Press
them again on the focus task to stop focusing on it. Pinning another task
replaces the focus.

The focus shows as a card between the header and the list: its circle, its
name (a click shows the task in the list), its project, and the timer. It is
kept while you use Todoist, Notion, Google Tasks, Microsoft To Do or Markdown notes, but it shows only while its
own source is shown. In the folded widget, the bar shows the focus
task and the timer in place of the view's title.

**Start timer** on the card offers 25 / 5 minutes, 50 / 10 minutes, the lengths
you started last, and **Custom…**, where you type the focus time (1 to 180
minutes) and the break (0 to 60 minutes; 0 means no break). The timer then
shows, for example, "Focus 18:42", and runs down under the card. While it runs
you can:

- **Pause** it, and **Resume** it later; paused, it shows "Paused 18:42".
- **Stop** it, which clears the timer and keeps the focus task.
- **Skip the break**, during a break.

When the focus time ends, the break starts by itself; when the break ends, the
timer stops. The timer keeps going when you pin another task. The card's **✕**
(Stop focusing) clears the focus and the timer together. A timer can run with no
focus task, and then the card says "Focus time".

Each end is announced with a quiet notification, with no sound: "Time for a
break", "Focus time is up" or "Break is over". Clicking it brings the widget in
front of your windows with the focus task opened. An end that passed while the
PC was asleep, or Tickpane was not running, more than two minutes before
Tickpane noticed it, is not announced; the timer just moves on.

Completing the focus task clears the focus at once, and the timer keeps going.
The **Undo** bar brings the focus task back, as Undo does for a completion. It
also comes back if the completion does not go through, even later, after
waiting to be sent.

The focus and the timer are kept on this PC only, in a file described in
[Where your data is kept](data-and-privacy.md). They are never sent to Todoist,
Notion, Google or Microsoft.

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

**The week.** At the top of the list is a strip of the last seven days, today
last, each with a bar and the number done. Click a day to see what you
completed then, with the time and, for the source in use, the project. Its
heading says "Done yesterday" or "Done on Monday". Earlier days are to read
only: **Restore** is for today. Under the strip, "4 days in a row" counts the
days in a row with at least one completion, up to today (or, while today has
none yet, up to yesterday). Nothing shows for a streak of one day. When nothing
is done yet today but the week has something, the bottom of the widget says
**Done this week**, and opens the same list. The history is kept on this PC
only; see [Where your data is kept](data-and-privacy.md) and
[Settings](settings.md#day-at-a-glance).

<p align="center">
  <img src="screenshots/done-today.png" width="360" alt="The list of what was done today: three tasks, each with the time it was completed, its project and Restore">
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
name and choose the day and, if you like, the time. With Google Tasks or Microsoft To Do, choose the
day and the list. For these and Markdown notes, Tickpane also reads a day,
p1 to p4, #project and @label from the text: see [Typing a
task](#typing-a-task-dates-priority-project-and-labels).) With Todoist, the box says what Todoist
made of the text, for example "Added to Personal · Tomorrow 9:00 AM · P1",
closes by itself, and the keyboard goes back to the window you were in. The
task shows in the widget straight away.

<p align="center">
  <img src="screenshots/quick-add.png" width="600" alt="The quick add box just after adding a task: Added to Home, Tomorrow 10:00 AM, P2">
</p>

- **Esc** closes the box and forgets what you typed. A click anywhere else
  closes it too, and keeps what you typed for the next time.
- If the task could not be added, the box stays open with your text and the
  reason. If you had closed it in the meantime, it comes back to tell you,
  without taking the keyboard away from what you are doing.
- If the chosen source is not connected, the box says so and points you to the widget.
- **Add a task…** in the tray menu opens the same box.

## Typing a task: dates, priority, project and labels

Todoist reads the text of a new task itself (see above). Notion, Google Tasks,
Microsoft To Do and [Markdown notes](markdown.md) do not, so Tickpane reads it for them, in the
add box in the widget and in the quick-add box. It understands a few English
phrases, and shows what it understood under the field before you press
**Enter**.

Type `Call dentist tomorrow 3pm p1 #Personal @phone`, and under the field you
see chips for the day, the time, P1, the project and the label, and a line
"Adds “Call dentist”". Only those parts are taken out of the name.

| You type | It means |
| --- | --- |
| `today` | Today |
| `tomorrow`, `tmr`, `tmrw` | Tomorrow |
| `friday`, `fri`, `tues`, `thurs` | The soonest such day, today included |
| `next friday` | That day in the next week |
| `this friday` | That day this week, if it has not passed |
| `next week` | The first day of next week, by your first day of the week |
| `in 3 days`, `in 2 weeks`, `in a month`, `in 1 year` | That far from today |
| `13 Nov`, `13 November`, `Nov 13`, `November 13th` | That day: the next one on or after today, or add a year, `13 Nov 2027` |
| `13.11.`, `13.11.2027`, `13.11.27` | Day, month and year, in that order. Without the year, put a dot after the month: `3.12` alone stays in the name, as a version number or an amount does |
| `2026-11-13` | That day |
| `3pm`, `3 pm`, `3:30pm`, `15:00`, `at 15:00`, `noon`, `midnight` | A time. With no day, the time is today. `12am` is 00:00 and `12pm` is 12:00 |
| `p1`, `p2`, `p3`, `p4` | The priority: p1 is the most urgent |
| `#Personal` | The project or list with that name (case, accents, spaces and dashes do not matter) |
| `@phone` | A label. With Notion, only a label that already exists. With Markdown notes it is written as a `#phone` tag |

Some rules:

- **Whole words only.** `email@x.com`, `C#`, `p10` and `tomorrowland` are text,
  not a label, a project, a priority or a date. The words `sat`, `sun` and `wed`
  count as days only at the end of the text or after `on`, `next`, `this`, `by`
  or `due`. A month name alone, such as "may" or "march", is never a date.
- **Only one of each.** If you type two dates, the last one is read and the
  first stays in the name. The same goes for the time and the priority.
- **Quotes keep words as typed.** `Buy "tomorrow" candles` keeps the word
  tomorrow in the name. The quote marks are removed. Use `"…"` or `“…”`.
- **Dates with a slash** (`11/13`) are not read, because day and month could be
  either way round. The preview says so; write `13 Nov` or `13.11.`.
- **A date that does not exist**, such as `31 Feb` or `13.13`, stays in the name,
  and the preview says so.
- **The day or time buttons win.** If you choose a day or a time with the buttons
  under the field, the date words in the text are left in the name, and the
  preview says so.
- **English words only.** `mâine` or `morgen` are text. The numeric forms
  (`13.11.`, `2026-11-13`, `15:00`) and `p1` to `p4` work in any language. If the
  reading does not suit you, turn it off (below).

### When the source cannot hold something

Tickpane tells you in a line under the field, and leaves that part out of the
task or in its name:

- **Google Tasks** keeps a day without a time. `15:00` is left out: "Dates in
  Google Tasks have no times, so 15:00 is left out." It has no priorities, so
  `p1` is left out with a hint, and no labels, so `@phone` stays in the name.
  `#List` picks the list.
- **Microsoft To Do** keeps a day without a time, so a time you type is left
  out, and it has no labels, so `@phone` stays in the name. `p1`, `p2` and `p3`
  all mark the task Important (it shows as P1). `#List` picks the list.
- **Markdown notes** have no times either, and have priorities and tags.
  `#word` is a tag when it is not a note's name; `#NoteName` adds the task to
  that note.
- **Notion** takes a time, and the priority, project and labels that its
  mapping has. A priority needs a mapped priority property with an option for
  that level. If the mapping does not have it, the part is left out with a hint.
- A `#project` or `@label` that does not exist stays in the name, with a hint.

### Turning it off

In **Settings → Source**, below the source cards, turn off **Read the text of a
new task**. Every task is then added with exactly the text you typed, and the
day is chosen with the buttons under the field, as before. Todoist is not
affected by this setting: it always reads its own text.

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
- **D** picks a day for the task, and **Alt+Down** and **Alt+Up** move it a day
  later or earlier (see [Moving a task to another day](#moving-a-task-to-another-day)).
- **F** makes the task the focus task, or stops focusing on it (see
  [Focus task and timer](#focus-task-and-timer)).
- **Ctrl+F** opens the search. In its results, **Enter** shows the task in its
  list (see [Finding a task](#finding-a-task)).
- **Tab** reaches the buttons of the tasks, and everything else in the widget,
  as always.

It goes back behind your windows, and the keyboard back to the window you were
in, when you press **Esc** (an open editor, add box, menu, search or question
closes first), click anywhere else, or press **Ctrl+Alt+W** again. It also goes back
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
  <img src="screenshots/reminder.png" width="400" alt="A Tickpane reminder in the corner of the screen: Call the dentist for a check-up, 8:25 PM, Personal, with Done and Snooze 10 min">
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

## The morning summary

Once a day, at 08:00 unless you choose another time, Tickpane shows a quiet
notification (no sound) with what today holds, for example "Today: 4 tasks, 2
events". Under it come up to four items, such as "09:00 Stand-up · Buy milk",
and, when there are any, "2 overdue". With nothing due it says "Nothing due
today". A click brings the widget in front, on the Timeline, as the peek hotkey
does.

It comes once per day, at the set time, after Tickpane has read your tasks. If
the PC was off or asleep then, it comes when Tickpane runs again, up to four
hours late; after that it skips that day. It is made on your PC from what the
widget shows, and sends nothing anywhere. Switch it off, change the time or try
it in [Settings → Day at a glance](settings.md#day-at-a-glance). Like other
notifications, it follows Windows' Do not disturb.

## Skins

Tickpane comes with four skins: Default (the dark smoked glass), Midnight (deep
blue), Paper (light, for light wallpapers) and High contrast.

<p align="center">
  <img src="screenshots/skins.png" width="720" alt="The widget in the Midnight, Paper and High contrast skins">
</p>

Choose one in
Settings, under Skin. To add one, use Install a skin… in the same place, or drop
a `.tickpane-skin.json` file on the settings window. A skin is one JSON file
with colours, glass, font, shape and spacing values, and no code. The guide for
writing one is [docs/skins.md](skins.md).

---

[← Back to the README](../README.md)
