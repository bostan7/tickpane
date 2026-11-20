# Sources: On this PC, Todoist, Notion and Google

[← Back to the README](../README.md)

## Choosing a source

**No account is needed.** The first time Tickpane starts, the widget asks "Where
should Tickpane keep your tasks?". **On this PC** is the first choice: press
**Keep my tasks on this PC** and Tickpane keeps your tasks in a text file on this
PC (see [On this PC](#using-markdown-notes-on-this-pc)). Todoist, Notion and
Google Tasks are offered under it as accounts, under "Or use an account". A
copy of Tickpane that already had a source, for example after an update from an
earlier version, opens as before and never asks.

## Connecting your Todoist account

With Todoist as the source, the widget asks for your Todoist API
token. To use Notion instead, see [Using Notion](#using-notion). To use Google
Tasks, the widget's connect screen says "Sign in to Google" with a button
**Sign in with Google**, or see [Using Google](#using-google-tasks-and-calendar).
If Google is not set up yet, it says "Set up Google in Settings first." with
**Open Settings**.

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

Tickpane shows the tasks of one source at a time: Todoist, Notion, Google
Tasks or Markdown notes, which is "On this PC": a text file or a folder of notes
(such as an Obsidian vault) that needs no account (see
[On this PC: Markdown notes and Obsidian](markdown.md)). Choose it in **Settings → Source**, under **Show tasks from**. Choosing
another one switches the widget to it at once. Any ticked task of the source
you leave is sent first.

Google Calendar is not a task source. Its events show in Today, the Timeline
and Upcoming whichever source is active, beside the tasks, read only unless you
allow changes (see [Using Google](#using-google-tasks-and-calendar)).

Each source keeps its own things:

- its own token, in Windows Credential Manager: "Tickpane: Todoist API token"
  for Todoist, "Tickpane: Notion integration token" for Notion, and
  "Tickpane: Google refresh token" for Google Tasks (the Google sign-in);
- its own copy of the tasks, kept on this PC, so switching back shows them at
  once, before the service has answered.

**Disconnect…** on a source's card removes only that source's token and its
copy of the tasks. Nothing changes in the service, and the other sources stay
connected. The Notion mapping (the database and the properties it uses) is not
secret and stays in the settings, so connecting Notion again with a new token
goes straight back to the same database. On the Google Tasks card, Disconnect
signs you out of Google (see [Signing out of Google](#signing-out-of-google)).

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

## Using Google (Tasks and Calendar)

Tickpane signs in to Google for two things: Google Tasks, as a task source, and
Google Calendar, whose events it shows beside your tasks. By default the
events are read only. If you allow it, Tickpane can also add and change some of
them (see [Adding and changing events](#adding-and-changing-events)). Both use
one sign-in.

Tickpane does not ship a Google client of its own. You make one for yourself,
once, free, in Google Cloud, and paste its ID and secret into Tickpane. The
steps below follow Google's console as it is at the time of writing; its layout
may differ a little, and the names are the ones to look for.

1. **Create a project.** Go to `https://console.cloud.google.com/` and sign in
   with the Google account whose tasks and calendar you want. Open the project
   picker at the top and choose **New project**. Give it any name, such as
   Tickpane.
2. **Turn on the APIs.** Go to **APIs & Services → Library**, search for
   "Google Tasks API" and choose **Enable**. For the calendar, search for
   "Google Calendar API" and choose **Enable**. You need only the one you will
   use.
3. **Set up the consent screen.** Go to **Google Auth Platform** (**APIs &
   Services → OAuth consent screen**) and choose **Get started**. Enter an app
   name, such as Tickpane, and your email address as the support email. Under
   **Audience** choose **External**, enter your email address as the contact,
   agree to the terms and choose **Create**.
4. **Add the scopes.** Under **Data Access**, add the ones Tickpane asks for.
   This is optional, but the consent screen is clearer with them listed:
   - `https://www.googleapis.com/auth/tasks`: see and change your tasks.
   - `https://www.googleapis.com/auth/calendar.calendarlist.readonly`: see which
     calendars you have.
   - `https://www.googleapis.com/auth/calendar.events.readonly`: see events, read
     only.
   - `https://www.googleapis.com/auth/calendar.events.owned`: "See, create,
     change, and delete events on Google calendars you own". This is the one
     that lets Tickpane add and change events. Add it only if you want that.
     Leave it out and the calendar stays read only.

   Tickpane asks for nothing else, and only for the ones you tick when you sign
   in.
5. **Add yourself as a test user.** Under **Audience**, find **Test users**,
   choose **Add users** and enter your Gmail address.
6. **Stay in Testing, or publish the app.** While the publishing status is
   "Testing", Google ends the sign-in after **7 days**. Tickpane then says "Google signed Tickpane out"
   (see [Troubleshooting](troubleshooting.md#troubleshooting)). To avoid that, choose **Publish
   app** under **Audience**, so the status is "In production". You do not need
   Google's verification for your own use. The app stays unverified, which only
   means the warning in step 9. An unverified app lets at most 100 people ever
   sign in to it, which does not matter for one person.
7. **Create the client.** Go to **Clients** (or **APIs & Services → Credentials**),
   choose **Create client**, choose the application type **Desktop app**, give
   it a name and choose **Create**. Copy the **Client ID** and the **Client
   secret** now, or download the JSON. Google may not show the secret again. If
   you lose it, add a new secret to the client, or make a new client.
8. **Paste them in Tickpane.** Go to **Settings → Google**, paste them into
   **OAuth client ID** and **OAuth client secret**, and press **Save client**.
   Tick **Google Tasks** and/or **Google Calendar** under **Sign in for**. If
   you want to add and change events, also tick **Add and change events on my
   own calendars**, under Google Calendar. Leave it unticked to keep the
   calendar read only. Then press **Sign in with Google**. Your browser opens Google's page.
9. **The unverified-app warning.** Google shows "Google hasn't verified this
   app". It is your own app, so this is expected. As a test user, choose
   **Continue**. With a published app, choose **Advanced**, then **Go to
   Tickpane (unsafe)**. Google then lists what Tickpane asks for, with a tick
   box for each. Leave ticked what you want. If you untick the one for events
   you own, Tickpane still works, with the calendar read only. Google sends the browser back to
   Tickpane on your own PC (an address starting `http://127.0.0.1:`). The tab
   says "Tickpane is signed in to Google. You can close this tab.", and
   Settings says "Signed in to Google." with what was allowed.
10. **Show the lists.** For Google Tasks, go to **Settings → Source** and,
    under "Show tasks from", choose **Google Tasks**. For calendar events, go
    to **Settings → Google**
    and, under "Calendars in the widget", tick the calendars you want. All are
    off until you tick them. Calendars Tickpane cannot change are marked "read
    only" when you have allowed changes.

### How the Google parts behave

- **One sign-in for all.** Google does not let a desktop app add permissions
  later. So to add one you did not tick, sign out and sign in again with it
  ticked. Settings says "To add Google Calendar, sign out and sign in again with
  it ticked. Google does not let a desktop app add permissions later." under
  "Signed in to Google.".
- **Google Tasks** works like the other sources, with these differences: a task
  list is a project; the notes are the task's description, which you can edit
  in the widget (Todoist and Notion descriptions cannot be edited there);
  subtasks show, and you can open them, but adding one is not possible, as with
  the others; a due date is a day only, with no time of day, so there are no
  reminders for these tasks; there are no priorities, labels, repeats or
  filters, and the text of a new task is not read for dates or lists. The add
  box and quick add have a date field and a **List** chooser instead.
  Repeating tasks made in Google's own apps show as ordinary tasks, because
  Google's API does not say that they repeat.
  **Open in Google Tasks** opens the task in your browser.
- **Calendar events** show in Today, the Timeline and Upcoming, whatever the
  task source. All-day events are at the top of each day. Click an event for its details, and
  use **Open in Google Calendar** to see it in your browser.
- **Events are not tasks.** They are not counted in the counts, in Done today,
  in the tray tooltip or in reminders, and no key acts on them.
- Declined events, cancelled ones and working-location entries are left out.
  Repeating events show each time they happen.
- Times follow your PC's time zone.
- Events are read every few minutes, and kept on this PC, so they show when you
  are offline.
- Tickpane does not notify you about events. Google Calendar already sends its
  own notifications.
- Without the permission to change events, the widget never changes your
  calendar.

### Adding and changing events

This needs the permission described in step 4 and the box ticked at sign-in.
Settings → Google then says "Tickpane can add and change your own events
without guests, on calendars you own. It never sends invitations or updates to
guests."

**If you are signed in already,** read only, Settings → Google says how to add
it:

1. In Google Cloud, in your own Tickpane project, go to **Google Auth Platform →
   Data Access** and add the scope
   `https://www.googleapis.com/auth/calendar.events.owned`.
2. In Tickpane, press **Sign out of Google**, then sign in again with **Add and
   change events on my own calendars** ticked. A desktop app cannot add a
   permission to a sign-in it already has, so the second sign-in is needed.
   (**Sign in again to add and change events** in Settings → Google starts it.)

What Tickpane changes, and what it leaves alone:

- It adds, renames, moves and deletes **your own events that have no guests,
  on calendars you own**. Your main calendar counts. A secondary calendar
  counts only when you made it.
- Every change is sent with "do not send updates", so no invitation or update
  email goes to anyone.
- Everything else stays **read only**: events with guests, even your own (a
  change without telling the guests would leave their copies wrong); events
  someone else organised; calendars shared with you; birthdays, focus time,
  out-of-office and other special events; and events Google has locked. For
  these, the event's details say "Tickpane changes only your own events
  without guests, on calendars you own. Change this one in Google Calendar."
- A change to one time of a repeating event changes only that time.
- If Google cannot be reached, Tickpane says "Could not reach Google Calendar,
  so the change may not have been made. It shows after the next refresh if it
  was." There is no waiting list for events, as there is for tasks: try again
  once you are online.

### Signing out of Google

**Sign out of Google** (in **Settings → Google**, or **Disconnect…** on the
Google Tasks card: they are the same, because there is one sign-in) does this,
in order:

1. It sends any ticked Google task that is still waiting.
2. It asks Google to revoke Tickpane's access. If Google cannot be reached,
   Tickpane says so, and you can remove the access yourself at
   `https://myaccount.google.com/connections`.
3. It removes the sign-in from Credential Manager, and the copies of the Google
   Tasks and the calendar events kept on this PC.

It asks first, "Sign out of Google?", and says that nothing changes in your
Google account's tasks or calendars. Your OAuth client stays saved. To remove
it as well, use **Forget client** in Settings, which is only possible while
you are signed out.

## Using Markdown notes (On this PC)

"On this PC" is a source with no account and no token. In **Settings → Source**,
press **Keep my tasks on this PC** on the Markdown notes card. Tickpane makes a
`Tickpane` folder in your Documents with `Tickpane.md` in it, and uses it as the
source. Any text editor, such as Notepad, opens that file; Obsidian is only an
option. If the folder is there already, it is used as it is and never
overwritten. To use another folder instead, such as an Obsidian vault or a
folder in OneDrive or Dropbox, press **Choose another folder…**, and try it on a
copy of your notes first. It has dates only, no times of day.
Which lines are read, what a change writes, repeating tasks, the options and
the safety rules are in [Markdown notes and Obsidian](markdown.md).

## What each source can do

| | Todoist | Notion | Google Tasks | Markdown notes (On this PC) |
| --- | --- | --- | --- | --- |
| Projects | Yes | Yes, when the mapping has a project (a select or a relation) | Yes: task lists | Yes: a note is a project, a heading is a section; a task cannot be moved to another note from the widget |
| Labels and tags | Yes, labels | Yes, when the mapping has tags (a multi-select) | No | Yes: `#tags` |
| Priorities | P1 to P4 | P1 to P4, when the mapping has a priority property: each option gets its level | No | P1 to P4: 🔺 ⏫ 🔼 and none |
| Times of day | Yes | Yes | No: a day only, so no reminders | No: a day only, so no reminders |
| Repeating tasks | Yes | No | No (repeats made in Google's apps show as ordinary tasks) | Yes, for the common rules of the Tasks plugin; the rest are refused |
| Subtasks | Yes | No | Yes, shown; adding them is not possible | Yes, shown: tasks indented under a task; adding them is not possible |
| Descriptions | Shown when you open a task | Read from the page's text when you open a task, read-only; **Open in Notion** is there too | Notes, shown and editable from the widget; **Open in Google Tasks** is there too | No; **Open in Obsidian** is there |
| Adding a task | Quick Add: the date, project, priority and labels are read from the text | The name and a date field; Tickpane also reads a day, time, p1 to p4, `#project` and `@label` from the text | The name, a date field and a **List** chooser; Tickpane also reads a day, `#list` and the rest from the text (see [Typing a task](using.md#typing-a-task-dates-priority-project-and-labels)) | A new line in the inbox note, or in the note of the project showing; Tickpane reads a day, p1 to p4 and `#tags` from the text |
| Done today, with Restore | Yes | Yes; the time shown is when the page was last edited, because Notion records no completion time | Yes | Yes, from the ✅ date on the line |
| Saved filters and filter queries | Yes | No | No | No |

The widget hides what the chosen source cannot do, so with Notion there are no
repeat, subtask or filter controls, and no "In Todoist" line. With Google Tasks
there are no priority, label, repeat or filter controls either.

---

[← Back to the README](../README.md)
