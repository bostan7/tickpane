# On this PC: Markdown notes and Obsidian

[← Back to the README](../README.md)

**No account is needed.** "On this PC" keeps your tasks in a text file on your
own PC. You do not need Todoist, Notion, Google or Obsidian, and no internet.
In Settings and in messages this source is called **Markdown notes**.

At first start, Tickpane asks "Where should Tickpane keep your tasks?" and
"On this PC" is the first choice. Tasks are kept in one text file, `Tickpane.md`,
in a `Tickpane` folder in your Documents. You can open that file in any text
editor, such as Notepad. Obsidian is only an option, for people who already use
it.

Tickpane can also show the tasks in any other folder of Markdown notes, such as
an Obsidian vault. It reads the task lines in your notes, and when you tick,
rename or reschedule a task in the widget, it changes that one line in the note.

It reads the format of the Obsidian **Tasks** plugin, so the notes need no
plugin to work with Tickpane, and a note you change in Tickpane looks the same
in Obsidian. Any folder of `.md` files works, with or without Obsidian.

> **Using a folder you already have? The first time, use a copy.** This is
> about choosing another folder, not about "On this PC". Do not point Tickpane at
> your real vault first. Copy the vault to another folder, or make a new folder with a note or
> two in it, and choose that. Tickpane is careful with your notes (see
> [Safety](#safety)), but a copy lets you see exactly what a tick or an edit
> does before anything touches the notes you care about. When you are happy,
> choose the real folder instead: **Change folder…**.

## Keeping your tasks on this PC

1. At first start the widget asks "Where should Tickpane keep your tasks?". Press
   **Keep my tasks on this PC**. There is no folder dialog: one click is all.
2. Tickpane makes a folder named `Tickpane` in your Documents folder, and in it
   a note, `Tickpane.md`, with two lines of explanation:

   ```
   Tickpane keeps your tasks in this file. Each task is one line: "- [ ]" marks a task to do and "- [x]" one that is done.
   You can open and change this file in any text editor, such as Notepad, or open its folder in Obsidian. Tickpane picks up your changes by itself.
   ```

3. Tickpane uses that folder as its source. New tasks are added at the end of
   `Tickpane.md`.

Documents is the folder Windows calls Documents. If Windows keeps it in OneDrive,
the `Tickpane` folder is in OneDrive too.

**An existing folder is used exactly as it is.** If a `Tickpane` folder is in
your Documents already, Tickpane uses it and makes nothing in it. It never
overwrites or rewrites an existing folder or note. If there is a *file* named
`Tickpane` in Documents, Tickpane says so and asks you to choose another folder.

Copies of Tickpane that already had a source before this version open as they
did and never ask.

### Good to know about On this PC

- **Dates only, no times of day.** So there are no reminders for these tasks.
- **Each file is a list.** To move a task to another list, move its line in a
  text editor.
- **Calendar events still need a Google or Microsoft sign-in.** "On this PC" has no calendar
  of its own.
- **To see your tasks on your phone,** keep the folder in OneDrive or Dropbox,
  and open the file with any Markdown app there.

## Choosing another folder

1. Open **Settings → Source**. On the **Markdown notes** card, press **Choose
   another folder…**. The widget's connect screen and the first-start question
   have the same button.
2. Pick the folder in the Windows folder dialog: an Obsidian vault, or a folder in
   OneDrive or Dropbox. Tickpane reads it at once and the tasks show in the
   widget.
3. Under **Show tasks from**, choose **Markdown notes** if it is not the source
   yet. (The one-click **Keep my tasks on this PC** on the same card makes it the
   source in use for you.)

Once a folder is connected, the card has **Open folder**, which opens it in
Explorer, and **Change folder…**, which points Tickpane at another folder. **Disconnect…** on the card forgets the folder and the copy of
the task lines kept on this PC. Your notes are not touched.

A drive root such as `D:\` is refused, and so is a folder with more than 50,000
notes (see [Limits](#limits)).

### What Tickpane reads

Every `.md` file in the folder and in all its subfolders, and in each file every
list item with a checkbox: `- [ ] Call the dentist`. `*` and `+` lists and
numbered lists (`1.` and `1)`) count too.

These are skipped:

- folders and files whose name starts with `.`, such as `.obsidian`, `.trash`
  and `.git`
- anything that matches one of your [ignore patterns](#options)
- files over 8 MB
- files that are not UTF-8 text
- links to other folders (junctions and symbolic links): Tickpane never follows
  them, and never writes through them
- OneDrive files that are kept only online and not on this PC (Tickpane does not
  download them)

As in Obsidian, task lines are not tasks inside a fenced code block, an indented
code block (4 spaces or a tab after a blank line, outside a list), a `%% … %%`
comment or a `<!-- … -->` comment, and Tickpane never writes there. The Markdown notes card in
Settings says how many notes were skipped, and why (too large, not UTF-8, kept
only online, a folder that could not be opened). It never names them, and nor
does the log (see [Troubleshooting](troubleshooting.md#troubleshooting)).

## The format

Tickpane reads a task line the way the Tasks plugin does: the dates and other
fields stand at the end of the line, and what comes before them is the task's
name.

```
- [ ] Call the dentist #health ⏫ 🔁 every 6 months ⏳ 2026-11-10 📅 2026-11-14
```

| What you write | What it means in Tickpane |
| --- | --- |
| `- [ ]` and any other character in the box, such as `[/]` | An open task |
| `- [x]` or `- [X]` | Done. Not listed, but it shows in Done today if it was ticked with a done date of that day |
| `- [-]` | Cancelled. Not listed |
| 📅 `2026-11-14` | The due date |
| ⏳ `2026-11-14` | The scheduled date. Shown as the task's date when there is no due date |
| 🛫 `2026-11-14` | The start date. Kept and moved with a repeat. Shown only on a repeating task that has no due or scheduled date |
| ✅ `2026-11-14` | The day it was done. Written when you tick a task |
| ➕ `2026-11-14` | The day it was created. Kept as it is |
| ❌ `2026-11-14` | The day it was cancelled. Kept as it is |
| 🔁 `every week` | A repeating task. See [Repeating tasks](#repeating-tasks) |
| 🆔 `abc123` | The task's id in the plugin. Kept as it is |
| 🔺 | Priority 1 (P1) |
| ⏫ | Priority 2 (P2) |
| 🔼 | Priority 3 (P3) |
| no emoji, 🔽 or ⏬ | Priority 4 (P4), the normal one |
| `#health` | A label. Every `#tag` on the line is one |
| `[due:: 2026-11-14]` or `(due:: 2026-11-14)` | The same as 📅, in the Dataview style. Also `scheduled`, `start`, `completion`, `created`, `cancelled`, `repeat`, `priority` and `id` |
| `^abc` at the end | A block id. Kept as it is |

Good to know:

- **Dates only.** The Tasks format has dates without times of day, so tasks from
  notes have no time and no reminders. If a Dataview field has a time after the
  date, only the date is read.
- **What shows where.** The task's date in the widget is the due date, or, with
  none, the scheduled date. The start date is shown only for a repeating task
  that has neither, because the repeat counts from it.
- **Tags.** A `#tag` among the fields at the end of the line shows as a label
  chip and is not part of the name. A `#tag` inside the sentence stays in the
  name as you wrote it and is also a label.
- **Anything else on the line is left alone.** Fields Tickpane does not know,
  such as ⛔ for "depends on", stay where they are.

## Projects, sections and subtasks

| In Tickpane | In your notes |
| --- | --- |
| A project | A note. Its name is the file's name without `.md`. If two notes have the same name, the folder is added: `Plan (Work/2026)` |
| A section | The heading the task is under |
| A subtask | A task line indented under another task line |

Why: a folder of daily notes or of project notes would be one lump if the
folder were the project, and headings such as "Tasks" repeat in every daily
note, so they make poor projects. A note is what most people think of as a place
for tasks, and headings still group the tasks inside it.

The projects listed are the notes that have at least one open task, the inbox
note (always), and any note that was listed earlier in this run, so a project
view does not vanish when you tick its last task. The inbox comes first, then
the others by their path.

**Moving a task to another note is not offered.** The project chooser is not
shown when you edit a task. A move is two writes in two files, and if one
failed, a line of yours could be lost or doubled. Move the line in Obsidian.
**Open in Obsidian** is on every opened task for this.

## What a change in Tickpane writes

Each change in the widget becomes one small edit to the task's line.

| You do this | The line changes like this |
| --- | --- |
| Tick a task | `[ ]` becomes `[x]` and ` ✅ 2026-11-13` (today) is added. A line that uses Dataview dates gets `[completion:: 2026-11-13]` instead |
| Tick a repeating task | The line is ticked as above and the next one is inserted above it. See [Repeating tasks](#repeating-tasks) |
| Rename a task | Only the name changes. Tags, dates and everything after the name stay |
| Reschedule a task | The date is written in the field it came from: 📅, ⏳, or 🛫 for a repeating task that has only a start date. A task with no date gets 📅. Only the day is written, with no time |
| Change the priority | P1, P2 and P3 write 🔺, ⏫ and 🔼 in place of any other priority emoji. P4 removes those three and keeps 🔽 and ⏬, which already mean P4 |
| Restore from Done today | `[x]` becomes `[ ]` again and the ✅ date goes. For a repeating task, the open line that was added is removed and the ticked one is reopened, but only while that line is just as Tickpane wrote it: one you changed since is yours, and the restore is refused |
| Add a task | A new line, `- [ ] Name #tag 🔼 📅 2026-11-14`, at the end of a note. See below |

### Adding a task

- With a project's view showing, the task is added to the end of that note.
- Otherwise it goes in the **inbox note**, `Tickpane.md` in the folder unless
  you chose another one in the [options](#options). The note is made if it is
  not there. If you set a **Heading**, the line goes under it, after the last
  list item of that section; the heading is added at the end of the note if it
  is missing.
- A new line takes the line ending of the note (CRLF or LF) and a note without a
  final newline gets one first.
- The add box reads a day, p1 to p4, `#NoteName` and `@label` from what you
  type: the day becomes the 📅 date, the priority its emoji, `#NoteName` adds
  the task to that note, and `@label` is written as a `#label` tag. Any other
  `#word` stays in the name, where it is a tag as well. See [Typing a
  task](using.md#typing-a-task-dates-priority-project-and-labels).
- A note that ends inside an open code block gets no new line: it would not be
  a task there. The add is refused with a notice.

If a note was removed from the folder while its project was showing, adding to
it says "that note is not in the notes folder any more".

### Repeating tasks

Tickpane completes a repeating task the way the Tasks plugin does, so you can
tick it in the widget or in Obsidian and get the same result. The line is
marked done, and the next occurrence is inserted on the line above it, with its
due, scheduled and start dates moved by the same number of days. The open line
keeps its place in the widget, as a repeating task does in Todoist.

Tickpane works out these rules, in English, in any case, singular or plural, and
each may end with `when done`:

| Rule | Example |
| --- | --- |
| Every day, every N days | `every day`, `every 3 days`, `every other day` |
| Every weekday (Monday to Friday) | `every weekday` |
| Every week, every N weeks, on chosen weekdays | `every week`, `every 2 weeks`, `every week on Monday`, `every 2 weeks on Monday, Thursday`, `every Friday` |
| Every month, every N months, on a day | `every month`, `every 3 months on the 15th`, `every month on the last` |
| Every year, every N years | `every year` |

Weekday names are full or three letters. With `when done`, the next date counts
from the day you tick the task rather than from its own date. Without it, an
overdue task moves on from its own date, as in the plugin. A monthly task on the
31st moves to the last day of a shorter month and then stays on that day, as in
the Tasks plugin: 31 January, 28 February, 28 March. To keep to the last day of
every month, write `every month on the last`. A yearly task on 29 February moves
to the 28th in the same way. `on the 31st` skips months that have no 31st.

Anything else is **refused**, and the line is not touched. Tickpane says why in
the widget, for example "Tickpane cannot work out when “every 2nd Tuesday”
comes next." A repeating task with no due, scheduled or start date is refused
too, because there is no date to count from, and so is a 🔁 with no rule after
it. Tick those in Obsidian.

## Safety

Your notes are yours, so Tickpane writes with care.

- **Only the line changes.** Every other byte of the note stays as it was: other
  lines, line endings, a byte order mark, trailing spaces, tabs, text in any
  language. A repeating task adds one line and changes one.
- **A safe replace.** Tickpane writes the new note to a temporary file in the
  same folder and then swaps it in, moving the old note aside under a name of
  its own first, so a power cut or a failed swap cannot leave half a note or no
  note: if the swap fails, the old note is put back. The note keeps its creation
  time, attributes and permissions. Hidden files of Tickpane's
  (`.<note>.tickpane-….tmp` or `.bak`) left beside a note by a crash are removed
  an hour later, while their note is there.
- **Nobody else writes the note meanwhile.** From the moment Tickpane reads a
  note for a change until it has written it (a few milliseconds), other programs
  can read the note but not write it. If the note changed all the same, nothing
  is written, and the change is tried again on the note as it is then.
- **A line that moved is found again.** Before it writes, Tickpane reads the
  note again. If you edited the note since Tickpane read it, it looks for the
  line by its exact text. If the line is gone, or the same text now appears
  twice and Tickpane cannot tell which you meant, it writes nothing and shows a
  notice, for example "Not changed." followed by the reason.
- **A locked note is tried again.** Obsidian, OneDrive or another program may
  hold a note for a moment. Tickpane then keeps your change, shows it with the
  small "waiting to send" mark like any other change made while offline, and
  tries again until the note is free.
- **Read-only and unreadable notes** are not written; the change is refused
  with a notice. A note Tickpane is not allowed to read or write refuses its own
  change only, and the changes waiting for other notes still go in.
- **Every task line is read back** after an edit, and an edit that would read as
  more than the change you asked for is refused instead of written.
- **A copy on this PC.** Tickpane keeps a copy of the task lines and an index
  file, `markdown-index.json`, in its own data folder, never in your notes (see
  [Where your data is kept](data-and-privacy.md#markdown-notes)). It lets
  Tickpane start fast and know which note changed.

## Options

In **Settings → Source**, on the **Markdown notes** card, **Notes options**:

| Option | What it does |
| --- | --- |
| **Inbox note** | The note that new tasks go to, as a path inside the folder, such as `Inbox/Tasks.md`. Empty means `Tickpane.md`. It must end with `.md` and stay inside the folder |
| **Heading** | Optional. New tasks go under this heading in the inbox note. Empty adds them at the end of the note |
| **Skip notes** | Notes and folders to leave out, one pattern per line |
| **Only lines with** | Optional. A tag, such as `#task`. Only task lines with that tag are shown. Empty shows every `- [ ]` line |

Press **Save** to apply them. Changing **Skip notes** or **Only lines with**
makes Tickpane read the whole folder again.

Patterns work like a simple `.gitignore`. Case does not matter.

| Pattern | Skips |
| --- | --- |
| `Templates/` | Every folder named Templates, at any depth, and what is in it |
| `*.excalidraw.md` | Every note whose name ends in `.excalidraw.md` |
| `Archive/**` | Everything inside the Archive folder |
| `/Journal` | Only the Journal at the top of the folder |
| `# a comment` | Nothing: lines starting with `#` are comments |

`*` matches any characters except `/`, `**` matches anything including `/`, `?`
matches one character. A pattern with a `/` at the end only matches folders. A
pattern with no `/` matches a name at any depth. A pattern starting with `/`
starts from the notes folder. `!` (a pattern that takes a skip back) is not
supported; Settings lists patterns it cannot read under the form. The
`.obsidian`, `.trash` and `.git` folders are always skipped.

## Live updates, big vaults and limits

- **A change in Obsidian shows within a few seconds.** Tickpane watches the
  folder while Markdown notes is the source, and reads only the notes that
  changed.
- **Big vaults.** A note is read again only when its size or its modification
  time changed, and the index makes the first read after a restart quick.
- **Limits.** Up to 50,000 notes. A note over 8 MB is skipped. A folder that is
  missing or cannot be reached (for example an unplugged drive) shows as offline
  and the last copy stays on show.
- **What the source cannot do:** times of day, reminders, descriptions (the
  lines under a task in the note are not read), moving a task to another note,
  and Todoist's filters. Subtasks show, and so do labels and priorities. Adding
  a subtask from the widget is not possible, as with the other sources.

## Open in Obsidian

An opened task has **Open in Obsidian**. It opens the note, using Obsidian's
`obsidian://` link, so the vault must be known to Obsidian. If Obsidian is not
installed, Tickpane says "Obsidian is not installed. Open “<note>.md” in your
notes app."

---

[← Back to the README](../README.md)
