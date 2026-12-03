// Typed bridge to the Rust side. Keep it in step with `app::UiState` (src-tauri/src/app.rs)
// and the payloads in src-tauri/src/sync.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ReminderEntry } from "./reminders";
import type { DueInput, Project, Task, TaskData } from "./todoist";
import type { UpdateState } from "./updates";
import type { View } from "./views";

export type PinMode = "desktop" | "fallback" | "disabled";
export type Backdrop = "acrylic" | "blur" | "system" | "none";
/**
 * Whether the hotkey for quick add works: registered, switched off (an empty
 * setting), held by another program, not a usable combination, or refused by
 * Windows for another reason.
 */
export type HotkeyState = "active" | "off" | "taken" | "invalid" | "failed";
/** What a hotkey does: opens quick add, or brings the widget in front of the windows. Mirrors `Action` in src-tauri/src/hotkey.rs. */
export type HotkeyAction = "quickAdd" | "peek";

/** Mirrors `HotkeyStatus` in src-tauri/src/hotkey.rs. */
export interface HotkeyStatus {
  /** The combination, such as "Ctrl+Alt+T"; empty when there is none. */
  combination: string;
  state: HotkeyState;
  /** Why the hotkey does not work, as a sentence for the user. */
  problem: string | null;
}

/** How many tasks are due, as the Today view lists them, and how many were completed today. */
export interface DueCounts {
  today: number;
  overdue: number;
  done: number;
  /** Changes waiting to be sent to the service. */
  pending: number;
}

/** What a queued change does. Mirrors `PendingMark` / `PendingItem` in src-tauri/src/sync. */
export type PendingKind = "close" | "edit" | "move" | "add" | "restore";

/** A task in `TaskData.tasks` (or a temporary one) that has a change waiting to be sent. */
export interface PendingMark {
  /** The task's id, or the temporary id ("pending:…") of a task still to be added. */
  id: string;
  kind: PendingKind;
  /** The queue item it belongs to; what `discardPending` takes. */
  queueId: string;
  /** The source whose queue holds it; set by the page when it merges the sources' data (src/lib/lanes.ts). */
  source?: SourceKind;
}

/** One item of the queue, for the pending list. */
export interface PendingItem {
  /** The queue item's id. */
  id: string;
  kind: PendingKind;
  /** Words for the row, such as "Complete “Buy milk”", built from the task's name. */
  label: string;
  taskId: string | null;
  /** When the change was made, in Unix milliseconds. */
  madeAt: number;
  attempts: number;
  /** Why the last attempt failed, as a sentence; null before the first attempt. */
  lastError: string | null;
  /** An attempt may have reached the service without its answer coming back. */
  uncertain: boolean;
  /** The source whose queue holds it: what `discardPending` is sent with. Always set from 0.19.0 on; absent from an older payload. */
  source?: SourceKind;
}

/**
 * Where the tasks come from. Mirrors `SourceKind` in src-tauri/src/source/mod.rs.
 * The strings are also the names of the source colours, `var(--source-<kind>)`.
 */
export type SourceKind = "todoist" | "notion" | "googletasks" | "markdown" | "microsofttodo";
/** How a source gives a task's description: with the task, when the task is opened, or not at all. */
export type Descriptions = "inline" | "onDemand" | "none";

/** What a source can do; the pages hide what it cannot. Mirrors `Capabilities` in src-tauri/src/source/mod.rs. */
export interface Capabilities {
  projects: boolean;
  labels: boolean;
  priorities: boolean;
  timesOfDay: boolean;
  repeating: boolean;
  subtasks: boolean;
  descriptions: Descriptions;
  /** The text of a new task is read for dates, projects and so on by the service. */
  naturalLanguageAdd: boolean;
  completedToday: boolean;
  filters: boolean;
  /** The description (Google Tasks' notes) can be changed from the widget. */
  editDescriptions: boolean;
  /** Every task must be in a project (a Google task list), so adding offers a choice of one. */
  chooseProjectOnAdd: boolean;
  /** A task can be moved to another project; false where a project is a file (Markdown notes). */
  moveTasks: boolean;
}

/**
 * The Google sign-in, shared by Google Tasks and Google Calendar. Mirrors
 * `GoogleStatus` in src-tauri/src/google/mod.rs. Never holds a token or the
 * client secret.
 */
export interface GoogleStatus {
  /** An OAuth client ID and secret are saved. */
  clientSaved: boolean;
  /** The start and end of the saved client ID, for the user to recognise it; never the secret. */
  clientIdHint: string | null;
  signedIn: boolean;
  /** Google Tasks was allowed at sign-in. */
  tasksAllowed: boolean;
  /** Google Calendar (both read-only permissions) was allowed at sign-in. */
  calendarAllowed: boolean;
  /** Adding and changing events on the user's own calendars (calendar.events.owned) was allowed too. */
  calendarWriteAllowed: boolean;
  /**
   * The saved sign-in has that permission, also once Google has refused the
   * sign-in (`calendarWriteAllowed` is then false): signing in again asks for it again.
   */
  calendarWriteGranted: boolean;
  /** A sign-in is waiting for the browser. */
  signingIn: boolean;
  /** Why Google cannot be used now, as a sentence (signed out by Google, client refused); null when nothing. */
  problem: string | null;
  /** The Credential Manager entry names, for Settings to show. */
  clientEntry: string;
  tokenEntry: string;
  /** The calendars chosen for the widget, by id. */
  calendars: string[];
}

/**
 * The Microsoft sign-in, shared by Microsoft To Do and Outlook Calendar. Mirrors
 * `MicrosoftStatus` in src-tauri/src/microsoft/mod.rs. Never holds a token.
 */
export interface MicrosoftStatus {
  /** An app registration (Application (client) ID and directory) is saved. */
  clientSaved: boolean;
  /** The start and end of the Application (client) ID. */
  clientIdHint: string | null;
  /** "common" unless another directory was saved. */
  tenant: string;
  signedIn: boolean;
  tasksAllowed: boolean;
  calendarAllowed: boolean;
  account: "personal" | "work" | null;
  /** A sign-in is waiting for the browser. */
  signingIn: boolean;
  /** Why Microsoft cannot be used now, as a sentence; null when nothing. */
  problem: string | null;
  /** The Credential Manager entry names, for Settings to show. */
  clientEntry: string;
  tokenEntry: string;
  /** The Outlook calendars chosen for the widget, by id. */
  calendars: string[];
}

/** How a Microsoft sign-in ended. Sent as `microsoft-sign-in`. */
export interface MicrosoftSignIn {
  state: "done" | "failed" | "cancelled";
  message: string | null;
  tasksAllowed: boolean;
  calendarAllowed: boolean;
}

/** How a sign-in ended. Sent as `google-sign-in`. */
export interface GoogleSignIn {
  state: "done" | "failed" | "cancelled";
  /** What to tell the user, as a sentence; on "done" a note such as a Setup sentence, or null. */
  message: string | null;
  tasksAllowed: boolean;
  calendarAllowed: boolean;
  /** Adding and changing events on the user's own calendars was allowed. */
  calendarWriteAllowed: boolean;
}

/** One of the user's Google calendars. Mirrors `CalendarInfo` in src-tauri/src/google/calendar.rs. */
export interface CalendarInfo {
  id: string;
  /** The user's own name for it, else Google's. */
  name: string;
  /** "#rrggbb", or null. */
  color: string | null;
  primary: boolean;
  /** Chosen for the widget. */
  chosen: boolean;
  /** Tickpane may add and change events on it now: a calendar the user owns, and the write permission granted. */
  writable: boolean;
}

/** Which service an event comes from. Mirrors `CalendarProvider` in src-tauri/src/google/calendar.rs. */
export type CalendarProvider = "google" | "outlook";

/** A start or end as Google gives it: `date` for an all-day event, else `dateTime` with its offset. */
export interface EventTime {
  date: string | null;
  dateTime: string | null;
  timeZone: string | null;
}

/** A calendar event the widget shows. Mirrors `CalendarEvent` in src-tauri/src/google/calendar.rs. */
export interface CalendarEvent {
  /** Opaque: what `openEvent`, `changeEvent` and `deleteEvent` take. Google's are "<calendarId>|<eventId>", Outlook's start with "outlook|". */
  key: string;
  provider: CalendarProvider;
  /**
   * Tickpane may change it: a Google event of the user's own, without guests,
   * on a calendar they own, with the write permission granted. False for
   * everything else, Outlook events included.
   */
  editable: boolean;
  calendarId: string;
  calendarName: string;
  /** Its calendar's colour, "#rrggbb", or null. */
  color: string | null;
  /** "(No title)" when it has none. */
  title: string;
  start: EventTime;
  /** For an all-day event the day after its last day, as Google gives it. */
  end: EventTime;
  allDay: boolean;
  location: string | null;
  /** Plain text, links as [text](https://…), at most 4000 characters. */
  description: string | null;
  /** One occurrence of a repeating event. */
  recurring: boolean;
  /** Not confirmed, or the user answered "maybe". */
  tentative: boolean;
  /** "Open in Google Calendar" (or "Open in Outlook") can open it. */
  hasLink: boolean;
}

export type CalendarState = "off" | "ok" | "syncing" | "offline" | "error" | "signedOut";

/** The events to show and how reading them goes. Mirrors `CalendarData` in src-tauri/src/calendar.rs. */
export interface CalendarData {
  /** From yesterday to nine days ahead, sorted by start; declined, cancelled and working-location events left out. */
  events: CalendarEvent[];
  /** "off" when Calendar is not allowed or no calendar is chosen: nothing to show and nothing to say. */
  state: CalendarState;
  /** Why, as a sentence, for "offline", "error" and "signedOut"; null otherwise. */
  message: string | null;
  /** When the events were last read, in Unix milliseconds. */
  syncedAt: number | null;
}

/** One source of tasks. Mirrors `SourceInfo` in src-tauri/src/app.rs. */
export interface SourceInfo {
  kind: SourceKind;
  /** "Todoist" or "Notion". */
  name: string;
  capabilities: Capabilities;
  /** The name of its entry in Windows Credential Manager. */
  tokenEntry: string;
  /** A secret is saved for it. */
  connected: boolean;
  /** Its tasks are shown (one of the shown sources). */
  active: boolean;
  /** New tasks go to it unless the user picks another source: the default source. Always set from 0.19.0 on; absent from an older payload, where the active source is the default. */
  isDefault?: boolean;
  /** What must be done in Settings before it can sync, as a sentence; null when nothing. */
  setup: string | null;
}

/** How the Markdown notes source reads and adds. Mirrors `MarkdownOptions` in src-tauri/src/settings.rs. */
export interface MarkdownOptions {
  /** The note, relative to the folder, that new tasks go to; "Tickpane.md" by default. */
  inbox: string;
  /** A heading in the inbox note to add under; empty adds at the end of the note. */
  heading: string;
  /** Patterns of notes and folders to skip, one each, as in a .gitignore. */
  ignore: string[];
  /** Only lines with this tag are tasks ("#task" or "task"); empty reads every task line. */
  tagFilter: string;
}

/** The Markdown notes source. Mirrors `MarkdownUi` in src-tauri/src/app.rs. */
export interface MarkdownUi {
  /** The notes folder, as a path; null before one is chosen. */
  folder: string | null;
  /** In a test run, the only folder a notes folder may be inside; null in the real program. */
  testRoot: string | null;
  /** The folder "On this PC" uses (Documents\Tickpane, or inside the test root in a test run); null when it cannot be known. */
  thisPcFolder: string | null;
  options: MarkdownOptions;
  /** What is wrong with the options (unreadable ignore patterns, a bad inbox path), as sentences. */
  problems: string[];
}

/** Window and preference state. */
export interface UiState {
  /** No source has been chosen or connected yet: the connect screen offers the first-start chooser. */
  chooseSource: boolean;
  /** Position and size are frozen. */
  locked: boolean;
  /** The user has not hidden the widget from the tray. */
  visible: boolean;
  pin: {
    mode: PinMode;
    /** "Show desktop" (Win+D) is currently active. */
    showDesktop: boolean;
  };
  /** Monitor the widget is on, or null if it could not be read. */
  monitor: { name: string; scale: number } | null;
  backdrop: Backdrop;
  view: View;
  /** Ids of the groups the user folded away. */
  collapsedGroups: string[];
  /** The day weeks start on in Windows' regional settings, 0 (Sunday) to 6. */
  firstWeekday: number;
  /** The hotkey that opens quick add from anywhere, and whether it works. */
  hotkey: HotkeyStatus;
  /** The hotkey that brings the widget in front of the windows, and whether it works. */
  peekHotkey: HotkeyStatus;
  /** The widget is in front of the windows for a look, with the keyboard, until Esc or a click elsewhere. */
  peeking: boolean;
  /** How dense the widget's glass is, in percent: 100 is a solid colour. The user's slider. */
  opacity: number;
  /**
   * How dense the glass is drawn, 0 to 100: the slider and the skin's own
   * density together. The page sets `--glass-opacity` from this, divided by 100.
   */
  glassOpacity: number;
  /** Why the chosen skin could not be loaded at startup, until it is dismissed. */
  skinNotice: string | null;
  /** The size of what the widget shows, in percent of the normal size. */
  textSize: number;
  /** The widget is folded down to its title and a count of its tasks. */
  compact: boolean;
  /** The widget's width in logical pixels, as it is saved. */
  width: number;
  /** A Windows notification when a task with a time of day comes due. */
  reminders: boolean;
  /** How long before the task's time it comes, in minutes: 0, 5, 10, 15, 30 or 60. */
  reminderLead: number;
  /** Why reminders cannot show, when Windows will not show them. */
  reminderNote: string | null;
  /** A quiet notification once a day saying what the day holds. */
  morningSummary: boolean;
  /** When it comes, in minutes after midnight (480 is 08:00). */
  morningSummaryMinutes: number;
  /** What the tray tooltip says is due; null while there is nothing to count. */
  counts: DueCounts | null;
  /** Set when the settings file could not be read at startup, until it is dismissed. */
  settingsProblem: string | null;
  /** The name of the default source's token entry in Windows Credential Manager. */
  tokenEntry: string;
  /**
   * The default source: where new tasks go unless the user picks another. With
   * one source shown, the source the tasks come from, as before.
   */
  source: SourceInfo;
  /** Every source, Todoist first (the order of `shown`). */
  sources: SourceInfo[];
  /**
   * The sources whose tasks the widget shows, 1 to 5, in the order of `sources`.
   * Two or more is "multi mode", the only time the pages show source marks,
   * "Todoist · Work" labels, source headings and a choice of where to add.
   */
  shown: SourceKind[];
  /** The Google sign-in, for Google Tasks and Google Calendar. */
  google: GoogleStatus;
  /** The Microsoft sign-in, for Microsoft To Do and Outlook Calendar. */
  microsoft: MicrosoftStatus;
  /** The typed text of a new task is read for a day, a priority, #project and @label by the page, for a source that does not read it. */
  parseAddText: boolean;
  /** The Markdown notes source: its folder and options. */
  markdown: MarkdownUi;
  /** A test run against a stand-in for the Todoist API. */
  mockApi: boolean;
  version: string;
}

/**
 * Whether Windows starts Tickpane when the user signs in: not at all, this
 * copy, another copy of the program, or an entry the user switched off in
 * Windows' own list of startup apps.
 */
export type AutostartState = "off" | "on" | "elsewhere" | "disabled";

/** Mirrors `Autostart` in src-tauri/src/autostart.rs. Read from the registry, never remembered. */
export interface Autostart {
  state: AutostartState;
  /** The program the entry starts, when that is not the one that is running. */
  otherProgram: string | null;
  /** The name of the entry in the registry. */
  entry: string;
}

export type Auth = "missing" | "ok" | "invalid";
export type Phase = "idle" | "syncing" | "offline" | "error";

export interface SyncStatus {
  auth: Auth;
  phase: Phase;
  error: string | null;
  /** When the last successful sync finished, in Unix milliseconds. */
  syncedAt: number | null;
  /** False until the first successful sync, when there is nothing real to show. */
  hasSnapshot: boolean;
  /** What must be done in Settings before the source can sync, as a sentence; null when nothing. */
  setup: string | null;
  /** How many changes wait in the queue to be sent; absent from an older payload. */
  pending?: number;
  /** Why the latest of them could not be sent; null when none failed. */
  pendingError?: string | null;
  /** The source this is the status of; each shown source sends its own. Unset in a status the page combines from several (src/lib/lanes.ts) only when there is no source to name. */
  source?: SourceKind;
}

/** What Todoist said about one filter query. */
export interface FilterResult {
  query: string;
  /** Null when the filter could not be run; see `error`. */
  tasks: Task[] | null;
  error: string | null;
  /** The source that ran it (Todoist, the only one with filters). */
  source?: SourceKind;
}

/** One shown source's state, as `getLanes` gives it. */
export interface DataBundle {
  source: SourceKind;
  status: SyncStatus;
  data: TaskData;
  filter: FilterResult | null;
}

/** A change to one task. Fields that are left out stay as they are. */
export interface TaskEdit {
  id: string;
  content?: string;
  /** As Todoist stores it: 1 (normal) to 4 (urgent, "P1" in the apps). */
  priority?: number;
  /** `null` removes the date. */
  due?: DueInput | null;
  /** Moves the task to the top level of this project. */
  projectId?: string;
  /** The new description (Google Tasks' notes). Only for a source with `editDescriptions`. */
  description?: string;
  /** The source the task belongs to, which the change is sent to; the backend finds it by the id when it is left out. */
  source?: SourceKind;
}

/** A task that one of several changes did not reach. */
export interface Unchanged {
  id: string;
  /** Its name, as Todoist holds it; empty if the task is not known any more. */
  name: string;
  /** Why, as a sentence for the user. */
  reason: string;
}

/** One completion. Mirrors `DoneEntry` in src-tauri/src/sync/done.rs. */
export interface DoneEntry {
  /** The task and the time it was completed, which tell this completion from another of the same task. */
  key: string;
  id: string;
  /** The task's name, as Todoist holds it (Markdown and all). */
  content: string;
  projectId: string | null;
  /** When it was completed, in milliseconds since the epoch. */
  completedAt: number;
  repeats: boolean;
  /** Why it cannot be restored from the widget, as a sentence; null when it can. */
  noRestore: string | null;
  /** The source it was completed in; set by the page from its list's `sourceKind` (src/lib/lanes.ts). */
  source?: SourceKind;
}

/** What was completed lately. Mirrors `DoneToday` in src-tauri/src/sync/done.rs. */
export interface DoneToday {
  /** Newest first, over the last day and a half; the page keeps today's. */
  items: DoneEntry[];
  /** "source" lists what was completed anywhere, as the service lists it; "widget" only what was completed here. */
  source: "source" | "widget";
  /** Why the list is not, or not quite, Todoist's, as a sentence. */
  problem: string | null;
  /** When Todoist's list was read, if Todoist could not be reached since. */
  staleSince: number | null;
  /** False until Todoist has been asked once: there is no count to show yet. */
  ready: boolean;
  /** The source the list was read for; always set from 0.19.0 on. */
  sourceKind?: SourceKind;
}

/**
 * What a page applies for the skin in use. Mirrors `SkinLook` in
 * src-tauri/src/skins.rs. `vars` holds only names from
 * src/lib/skin-variables.json, in the forms the backend emits; the page checks
 * both again before setting them.
 */
export interface SkinLook {
  id: string;
  name: string;
  vars: Record<string, string>;
}

/** One skin on offer. Mirrors `SkinSummary` in src-tauri/src/skins.rs. */
export interface SkinSummary {
  /** `builtin:<name>` or `installed:<file name>`. */
  id: string;
  /** For a broken file, its file name. */
  name: string;
  author: string;
  version: string;
  description: string | null;
  builtIn: boolean;
  /** For a live preview; empty for a broken file. */
  vars: Record<string, string>;
  /** What is wrong with a broken file in the skins folder, as sentences for the user. */
  problem: string | null;
}

/** What `installSkin` did. */
export interface InstalledSkin {
  skin: SkinSummary;
  /** A skin of the same name was there already and has been replaced. */
  updated: boolean;
}

/** Tasks that had been hidden as done are back, because completing them failed. */
export interface Notice {
  /** Their names, as Todoist holds them (Markdown and all). */
  tasks: string[];
  reason: string;
}

export const getUiState = () => invoke<UiState>("get_ui_state");
export const setLocked = (locked: boolean) => invoke<void>("set_locked", { locked });
/** Tells the backend the first frame is ready, so it can show the window. */
export const widgetReady = () => invoke<void>("widget_ready");

/**
 * The arguments of a command, with `source` only when it is given: a call
 * without one is the call there always was, and the backend then finds the
 * source by the id, or takes the default source.
 */
const routed = (args: Record<string, unknown>, source: SourceKind | null | undefined): Record<string, unknown> =>
  source ? { ...args, source } : args;

/**
 * Each shown source's tasks, sync status and filter answer, in the order of
 * `UiState.shown`. Read at the start and again whenever the shown sources
 * change; afterwards each source's events (`tasks-data`, `sync-status`,
 * `filter-result`, `done-today`, each naming its `source`) keep them up to date.
 */
export const getLanes = () => invoke<DataBundle[]>("get_lanes");
/**
 * Shows the tasks of `kinds` (one to five sources) and makes `defaultSource`,
 * one of them, where new tasks go. Rejects with a message for the user, as when
 * a source to show is not connected or one to hide still has ticked tasks to
 * send; the sources that are shown afterwards come with the next UI state.
 */
export const setShownSources = (kinds: SourceKind[], defaultSource: SourceKind) =>
  invoke<void>("set_shown_sources", { kinds, defaultSource });
/**
 * The projects (task lists) alone, in their order: far less than `getLanes`, for
 * quick add's list chooser. Those of `source`, else of the default source.
 */
export const getProjects = (source?: SourceKind | null) =>
  source ? invoke<Project[]>("get_projects", { source }) : invoke<Project[]>("get_projects");
/**
 * Shows the tasks of `kind` alone, and makes it the default; the one already
 * shown alone changes nothing. Rejects with a message for the user, and then
 * nothing has changed, as when tasks just ticked could not be sent to the
 * source in use yet.
 */
export const setSource = (kind: SourceKind) => invoke<void>("set_source", { kind });
/** Checks and saves a source's token; works for the source that is not in use too. Rejects with a message for the user. */
export const connectSource = (kind: SourceKind, token: string) => invoke<void>("connect_source", { kind, token });
/**
 * Forgets one source's token and its copy of the tasks on this PC. Resolves
 * to a note if something did not go cleanly, such as tasks just ticked that
 * could not be sent first; rejects with a message for the user.
 */
export const disconnectSource = (kind: SourceKind) => invoke<string | null>("disconnect_source", { kind });
/** Rejects with a message for the user if Todoist does not accept the token. */
export const connectTodoist = (token: string) => invoke<void>("connect_todoist", { token });
/** Has every shown source read again. */
export const refresh = () => invoke<void>("refresh");

/**
 * Hides the task as done. Its source (`source`, else the one that holds the id)
 * is told a few seconds later, unless `undoComplete` comes first.
 */
export const completeTask = (id: string, source?: SourceKind | null) => invoke<void>("complete_task", routed({ id }, source));
/** Brings back the ticked tasks no source has been told about yet, in every shown source. */
export const undoComplete = () => invoke<void>("undo_complete");
/** Sent to `edit.source`. Rejects with a message for the user if the change does not go through. */
export const updateTask = (edit: TaskEdit) => invoke<void>("update_task", { edit });
/**
 * Changes several tasks in one go, each in its own `source`. Resolves to the
 * ones that were not changed, each with the reason; rejects with a message for
 * the user when nothing could be tried at all.
 */
export const updateTasks = (edits: TaskEdit[]) => invoke<Unchanged[]>("update_tasks", { edits });
/** What the quick-add parser found besides the name and the day; each is sent only when it has something. */
export interface AddExtra {
  /** As Task.priority: 1 (normal) to 4 (urgent). */
  priority?: number | null;
  /** Label names without "@" or "#". */
  labels?: string[] | null;
}

/**
 * Adds a task from one line of text. Todoist reads it with its Quick Add and
 * ignores `due`, `projectId` and `extra`; a source that does not read the text
 * takes them. `extra` is for the text the page has read itself: `priority` and
 * `labels` go to the backend only when given, so a call without them is the
 * call there always was. Resolves to the task it made, or null if the service
 * did not describe it; when the service could not be reached the add is queued
 * and it is a temporary task whose id starts with "pending:". Rejects with a
 * message for the user. `source` is where it goes; without it, the default source.
 */
export const addTask = (text: string, due?: DueInput | null, projectId?: string | null, extra?: AddExtra, source?: SourceKind | null) => {
  const args: Record<string, unknown> = { text, due: due ?? null, projectId: projectId ?? null };
  if (extra?.priority != null) args.priority = extra.priority;
  if (extra?.labels != null && extra.labels.length > 0) args.labels = extra.labels;
  return invoke<Task | null>("add_task", routed(args, source));
};
/**
 * The label names a source knows (its labels and those on its tasks, sorted),
 * for quick add's parser, which does not read every task: those of `source`,
 * else of the default source. Rejects with a message.
 */
export const getLabels = (source?: SourceKind | null) =>
  source ? invoke<string[]>("get_labels", { source }) : invoke<string[]>("get_labels");
/**
 * The description of a task, for a source whose descriptions come on demand
 * (`descriptions: "onDemand"`), in the light Markdown `description.ts` reads.
 * Null when it has none. Rejects with a message for the user.
 */
export const taskDescription = (id: string, source?: SourceKind | null) =>
  invoke<string | null>("task_description", routed({ id }, source));

/**
 * What was completed lately in each shown source, from the service's list and
 * from this widget: one list per shown source, each with its `sourceKind`.
 * `mergeDone` (src/lib/lanes.ts) makes them one.
 */
export const getDoneLists = () => invoke<DoneToday[]>("get_done_today");
/** Has every shown source's list of completed tasks read again; the answers come as events. */
export const refreshDoneToday = () => invoke<void>("refresh_done_today");
/** The changes waiting to be sent in every shown source, each with its `source`, oldest first in each. */
export const getPending = () => invoke<PendingItem[]>("get_pending");
/** Drops one waiting change (the data is sent again without it). Rejects with a message for the user. */
export const discardPending = (id: string, source?: SourceKind | null) => invoke<void>("discard_pending", routed({ id }, source));
/** Takes a completion back in the service. Rejects with a message for the user, and then the task is as it was. */
export const restoreTask = (key: string, source?: SourceKind | null) => invoke<void>("restore_task", routed({ key }, source));

// Reminders.
/**
 * The tasks with a time of day, for the backend to keep time by, and when the
 * tasks they were read from were synced (`SyncStatus.syncedAt`). `null` keeps
 * the list sent last, for a sync that changed none of it.
 */
export const setReminderSchedule = (entries: ReminderEntry[] | null, syncedAt: number | null) =>
  invoke<void>("set_reminder_schedule", { entries, syncedAt });
export const setReminders = (enabled: boolean) => invoke<void>("set_reminders", { enabled });
/** How long before a task's time its reminder comes, in minutes. */
export const setReminderLead = (minutes: number) => invoke<void>("set_reminder_lead", { minutes });
/** Shows a notification for a try. */
export const testReminder = () => invoke<void>("test_reminder");
/** Asks Windows again whether it shows Tickpane's notifications; a change comes with the next UI state. */
export const checkReminders = () => invoke<void>("check_reminders");

// The morning summary (milestone 15). Mirrors src-tauri/src/summary.rs.

/** What today holds, as the page reads it, for the morning summary. */
export interface DaySummary {
  /** The page's today, "YYYY-MM-DD". */
  day: string;
  /** Tasks due today (the Today view's today, not the overdue ones). */
  tasks: number;
  overdue: number;
  /** Calendar events on that day, all-day ones included. */
  events: number;
  /** At most four short lines in the day's order, such as "09:00 Stand-up" or "Buy milk". */
  items: string[];
}
/**
 * Today's summary, for the backend to show at the set time, and when the tasks
 * it was read from were synced. `null` with a sync time keeps the summary sent
 * last; `null` with no sync time (no source connected, nothing read yet)
 * forgets it, so that no summary of a source no longer in use is shown.
 */
export const setDaySummary = (summary: DaySummary | null, syncedAt: number | null) =>
  invoke<void>("set_day_summary", { summary, syncedAt });
/** Switches the morning summary on or off and sets its time, in minutes after midnight. */
export const setMorningSummary = (enabled: boolean, minutes: number) => invoke<void>("set_morning_summary", { enabled, minutes });
/** Shows the morning summary now, for a try. */
export const testMorningSummary = () => invoke<void>("test_morning_summary");

// Done history (milestone 15): what was completed each day, kept on this PC
// only from what Done today reads. Mirrors src-tauri/src/history.rs.

/** One completion as the history keeps it. */
export interface HistoryEntry {
  /** The source it was completed in. */
  source: SourceKind;
  /** As `DoneEntry.key`. */
  key: string;
  id: string;
  content: string;
  projectId: string | null;
  /** Unix milliseconds. */
  completedAt: number;
}
export interface DoneHistory {
  /** The completions of the last 14 days, newest first. */
  entries: HistoryEntry[];
  /** Older days by count only, oldest first. */
  counts: { day: string; count: number }[];
}
export const getDoneHistory = () => invoke<DoneHistory>("get_done_history");
/** Forgets the whole history on this PC. */
export const clearDoneHistory = () => invoke<void>("clear_done_history");

export const setView = (view: View) => invoke<void>("set_view", { view });
export const setGroupCollapsed = (group: string, collapsed: boolean) =>
  invoke<void>("set_group_collapsed", { group, collapsed });

/**
 * Changes the hotkey for quick add or for peeking, written like "Ctrl+Alt+T";
 * an empty text switches it off. Rejects with a message for the user if the
 * combination cannot be used, another program holds it or the other hotkey
 * has it, and then the hotkey in use stays.
 */
export const setHotkey = (action: HotkeyAction, combination: string) => invoke<void>("set_hotkey", { action, combination });
/**
 * A warning to show with a combination that works but may get in the way,
 * such as one that types a character on one of the user's keyboards.
 */
export const hotkeyCaution = (action: HotkeyAction, combination: string) =>
  invoke<string | null>("hotkey_caution", { action, combination });

/** Ends a peek: the widget goes back above the desktop, the keyboard to the window that had it. */
export const endPeek = () => invoke<void>("end_peek");
/**
 * Opens a task in the task source's desktop app if it is installed, otherwise
 * in the browser. Rejects with a message for the user.
 */
export const openTask = (id: string, source?: SourceKind | null) => invoke<void>("open_task", routed({ id }, source));
/** Opens a web address (http or https only) in the default browser. Rejects with a message for the user. */
export const openLink = (url: string) => invoke<void>("open_link", { url });

// The settings. Each applies at once. `keep` is false while a slider is still
// moving: the change shows, and is written to disk where the slider stops.
export const setOpacity = (opacity: number, keep: boolean) => invoke<void>("set_opacity", { opacity, keep });
export const setWidth = (width: number, keep: boolean) => invoke<void>("set_width", { width, keep });
export const setTextSize = (percent: number) => invoke<void>("set_text_size", { percent });
/** Folds the widget down to its title and a task count, or opens it again. */
export const setCompact = (compact: boolean) => invoke<void>("set_compact", { compact });
/** Tells the tray tooltip how many tasks are due; null while there is nothing to count. */
export const setDueCounts = (counts: DueCounts | null) => invoke<void>("set_due_counts", { counts });
export const getAutostart = () => invoke<Autostart>("get_autostart");
/** Resolves to what is registered afterwards; rejects with a message for the user. */
export const setAutostart = (enabled: boolean) => invoke<Autostart>("set_autostart", { enabled });
/** Why the glass is a solid colour for now, when Windows is the reason. */
export const glassNote = () => invoke<string | null>("glass_note");
/**
 * Forgets the default source's account on this PC and takes the widget back to its
 * connect screen. Resolves to a note if something did not go cleanly; rejects
 * with a message for the user, and then nothing has changed.
 */
export const disconnectAccount = () => invoke<string | null>("disconnect");
export const dismissSettingsProblem = () => invoke<void>("dismiss_settings_problem");

// Skins.
/** The skin in use, for a page to apply as it starts; later changes come as `onSkinChanged`. */
export const skinLook = () => invoke<SkinLook>("skin_look");
/** The built-in skins, then the installed ones by name, broken files included. */
export const listSkins = () => invoke<SkinSummary[]>("list_skins");
/**
 * Puts a skin in use; every page then gets `skin-changed`. Rejects with a
 * message for the user, and then the look in use stays.
 */
export const setSkin = (id: string) => invoke<SkinLook>("set_skin", { id });
/**
 * Checks a skin file and copies it into the skins folder (it is not put in
 * use). Rejects with a message for the user, and then nothing has changed.
 */
export const installSkin = (path: string) => invoke<InstalledSkin>("install_skin", { path });
/** Windows' open-file dialog for a skin file, over the settings window. Null when cancelled. */
export const pickSkinFile = () => invoke<string | null>("pick_skin_file");
/** Removes an installed skin; Default is put in use first if it was in use. Rejects with a message. */
export const removeSkin = (id: string) => invoke<void>("remove_skin", { id });
/** Opens the skins folder in Explorer, making it first if needed. Rejects with a message. */
export const openSkinsFolder = () => invoke<void>("open_skins_folder");
export const dismissSkinNotice = () => invoke<void>("dismiss_skin_notice");

// Notion: the database and how its properties map onto tasks. Mirrors src-tauri/src/notion.

/** A data source shared with the integration. */
export interface NotionDatabase {
  dataSourceId: string;
  databaseId: string;
  name: string;
}
export interface NotionOption {
  id: string;
  name: string;
  color: string;
}
export interface NotionProperty {
  id: string;
  name: string;
  /** Notion's type: "title", "date", "checkbox", "status", "select", "multi_select", "relation" and others. */
  type: string;
  /** For select, multi_select and status; else empty. */
  options: NotionOption[];
  /** For status; else empty. */
  groups: { id: string; name: string; optionIds: string[] }[];
}
export interface NotionSchema {
  dataSourceId: string;
  databaseId: string;
  name: string;
  properties: NotionProperty[];
  /** A mapping complete as far as the schema allows. */
  suggested: NotionMapping;
  /** What is missing, as sentences, such as "This database has no date property, which Tickpane needs.". */
  problems: string[];
}
/** A property by Notion's id, which a rename does not change, with its name as last seen. */
export interface PropertyRef {
  id: string;
  name: string;
}
export type DoneMapping =
  | { kind: "checkbox"; property: PropertyRef }
  | { kind: "status"; property: PropertyRef; doneOptionIds: string[]; setDoneOptionId: string; setOpenOptionId: string };
export interface NotionMapping {
  dataSourceId: string;
  databaseId: string;
  databaseName: string;
  title: PropertyRef;
  date: PropertyRef;
  done: DoneMapping;
  /** Level as the apps number it: 1 is P1, urgent. */
  priority: { property: PropertyRef; levels: { optionId: string; level: 1 | 2 | 3 | 4 }[] } | null;
  project: { kind: "select" | "relation"; property: PropertyRef } | null;
  tags: { property: PropertyRef } | null;
}

/** The data sources shared with the integration. Notion must be connected. Rejects with a message for the user. */
export const notionDatabases = () => invoke<NotionDatabase[]>("notion_databases");
/** The properties of a data source and a suggested mapping. Rejects with a message for the user. */
export const notionSchema = (dataSourceId: string) => invoke<NotionSchema>("notion_schema", { dataSourceId });
/** The saved mapping, or null when none is chosen yet. */
export const getNotionMapping = () => invoke<NotionMapping | null>("get_notion_mapping");
/**
 * Checks the mapping against Notion and saves it. Rejects with a message for
 * the user, and then nothing has changed, as when another database is chosen
 * while tasks just ticked could not be sent to Notion yet.
 */
export const setNotionMapping = (mapping: NotionMapping) => invoke<void>("set_notion_mapping", { mapping });

// Markdown notes: a folder of .md files. Mirrors src-tauri/src/markdown and source/markdown.rs.

/** Windows' folder dialog for the notes folder. Resolves to the path chosen, or null when cancelled. Connect it with `connectSource("markdown", path)`. */
export const pickMarkdownFolder = () => invoke<string | null>("pick_markdown_folder");
/** What "On this PC" made. Mirrors `ThisPc` in src-tauri/src/main.rs. */
export interface ThisPc {
  folder: string;
  note: string | null;
  madeFolder: boolean;
  madeNote: boolean;
}
/**
 * Keeps the tasks on this PC: with null, makes Documents\Tickpane (when it is not there yet) and uses it;
 * with a folder from the dialog, uses that. Makes Markdown notes the source in use. Rejects with a message for the user.
 */
export const useThisPc = (folder: string | null) => invoke<ThisPc>("use_this_pc", { folder });
/** Opens the connected notes folder in Explorer. Rejects with a message for the user. */
export const openMarkdownFolder = () => invoke<void>("open_markdown_folder");
/** Checks and saves the notes options; the next read is a full one if the ignore patterns or the tag changed. Rejects with a message for the user. */
export const setMarkdownOptions = (options: MarkdownOptions) => invoke<void>("set_markdown_options", { options });
/** Turns reading the typed text of a new task on or off, for the sources that do not read it. */
export const setParseAddText = (on: boolean) => invoke<void>("set_parse_add_text", { on });

// Google: one sign-in for Google Tasks and Google Calendar. Mirrors src-tauri/src/google.

/**
 * Saves the user's own OAuth client (a "Desktop app" client from Google Cloud)
 * in Credential Manager. Rejects with a message for the user, as while signed in.
 */
export const googleSaveClient = (clientId: string, clientSecret: string) =>
  invoke<void>("google_save_client", { clientId, clientSecret });
/** Forgets the saved OAuth client. Rejects with a message for the user, as while signed in. */
export const googleForgetClient = () => invoke<void>("google_forget_client");
/**
 * Starts a sign-in in the browser for Tasks, Calendar or both, and resolves
 * to the address of Google's page, to offer opening it again. How it ends
 * comes as `onGoogleSignIn`. Rejects with a message for the user.
 */
export const googleSignIn = (tasks: boolean, calendar: boolean, calendarWrite = false) =>
  invoke<string>("google_sign_in", { tasks, calendar, calendarWrite: calendar && calendarWrite });
/** Stops a sign-in that is waiting for the browser. */
export const googleCancelSignIn = () => invoke<void>("google_cancel_sign_in");
/**
 * Signs out of Google: tasks just ticked are sent first, the sign-in is
 * revoked at Google when it can be, and the sign-in and both copies on this
 * PC are removed. Resolves to a note if something did not go cleanly.
 */
export const googleSignOut = () => invoke<string | null>("google_sign_out");
/** The user's calendars, read from Google now, with which are chosen. Rejects with a message for the user. */
export const googleCalendars = () => invoke<CalendarInfo[]>("google_calendars");
/** Chooses the calendars whose events the widget shows. */
export const setGoogleCalendars = (ids: string[]) => invoke<void>("set_google_calendars", { ids });
export const getCalendarEvents = () => invoke<CalendarData>("get_calendar_events");
/** Opens an event in Google Calendar in the browser. Rejects with a message for the user. */
export const openEvent = (key: string) => invoke<void>("open_event", { key });

// Microsoft: one sign-in for Microsoft To Do and Outlook Calendar. Mirrors src-tauri/src/microsoft.

/** Saves the user's own app registration (Application (client) ID, directory; empty = common). Rejects with a message for the user. */
export const microsoftSaveClient = (clientId: string, tenant: string) => invoke<void>("microsoft_save_client", { clientId, tenant });
/** Forgets the saved app registration. Rejects with a message for the user, as while signed in. */
export const microsoftForgetClient = () => invoke<void>("microsoft_forget_client");
/** Starts a sign-in in the browser; resolves to the sign-in page's address. The end comes as `onMicrosoftSignIn`. */
export const microsoftSignIn = (tasks: boolean, calendar: boolean) => invoke<string>("microsoft_sign_in", { tasks, calendar });
export const microsoftCancelSignIn = () => invoke<void>("microsoft_cancel_sign_in");
/** Signs out of Microsoft on this PC. Resolves to a note (Microsoft keeps the permission until removed). */
export const microsoftSignOut = () => invoke<string | null>("microsoft_sign_out");
/** The user's Outlook calendars, read from Microsoft now, with which are chosen. */
export const microsoftCalendars = () => invoke<CalendarInfo[]>("microsoft_calendars");
export const setMicrosoftCalendars = (ids: string[]) => invoke<void>("set_microsoft_calendars", { ids });
/** Outlook's events and how reading them goes; merged with Google's by the page. */
export const getOutlookCalendarEvents = () => invoke<CalendarData>("get_outlook_calendar_events");
// Changing Google Calendar events (milestone 15). Never sends invitations or
// updates to guests; only `editable` events, and only on calendars the user owns.

/** A new event. All-day when `start.date` is set (with `end.date` the day after its last day), else timed. */
export interface NewEvent {
  calendarId: string;
  title: string;
  start: EventTime;
  end: EventTime;
}
/** A change to one event. Fields left out stay as they are; `start` and `end` come together. */
export interface EventEdit {
  title?: string;
  start?: EventTime;
  end?: EventTime;
}
/** The calendars an event can be added to: chosen for the widget, owned, the write permission granted. Primary first. */
export const getEventCalendars = () => invoke<CalendarInfo[]>("get_event_calendars");
/** Adds an event; resolves to it as the widget shows it. Rejects with a message for the user. */
export const addEvent = (event: NewEvent) => invoke<CalendarEvent>("add_event", { event });
/** Changes an event (one occurrence of a repeating one); resolves to it as it is now. Rejects with a message for the user. */
export const changeEvent = (key: string, edit: EventEdit) => invoke<CalendarEvent>("change_event", { key, edit });
/** Deletes an event (cancels one occurrence of a repeating one). Rejects with a message for the user. */
export const deleteEvent = (key: string) => invoke<void>("delete_event", { key });

// The focus task and its timer: kept on this PC only, never in the service.
// Mirrors src-tauri/src/focus.rs.

/** Focus time, or the break after it. */
export type TimerPhase = "work" | "break";

/** The task pinned as the focus, as the page pinned it. */
export interface FocusTask {
  /** The source it belongs to: it shows only while that source is shown. */
  source: SourceKind;
  id: string;
  /** Its name as plain text when it was pinned, for the notification. */
  title: string;
}

export interface FocusTimer {
  phase: TimerPhase;
  /** When this phase ends, in Unix milliseconds, while it runs; null while paused. */
  endsAt: number | null;
  /** How much of this phase is left, in milliseconds, while paused; null while it runs. */
  remaining: number | null;
  /** How long this phase is, in milliseconds, for the line that runs down. */
  length: number;
  workMinutes: number;
  /** 0 for no break. */
  breakMinutes: number;
}

export interface FocusState {
  task: FocusTask | null;
  /** Null while no timer runs or waits paused. */
  timer: FocusTimer | null;
  /** The lengths last started with, offered first: 25 and 5 until then. */
  workMinutes: number;
  breakMinutes: number;
}

/** What the timer is asked to do. Lengths are whole minutes: focus 1 to 180, break 0 to 60. */
export type TimerAction =
  | { kind: "start"; workMinutes: number; breakMinutes: number }
  | { kind: "pause" }
  | { kind: "resume" }
  | { kind: "stop" }
  | { kind: "skipBreak" };

export const getFocus = () => invoke<FocusState>("get_focus");
/** Pins a task as the focus, or none; the timer is left as it is. Rejects with a message for the user. */
export const setFocus = (task: FocusTask | null) => invoke<FocusState>("set_focus", { task });
/** Starts, pauses, resumes or stops the timer, or skips the break. Rejects with a message for the user. */
export const focusTimer = (action: TimerAction) => invoke<FocusState>("focus_timer", { action });

// The settings window.
export const openSettings = () => invoke<void>("open_settings");
/** Tells the backend the settings page has drawn, so it can show the window. */
export const settingsReady = () => invoke<void>("settings_ready");
export const closeSettings = () => invoke<void>("settings_close");

// Updates (src-tauri/src/updates.rs).
export const getUpdateState = () => invoke<UpdateState>("get_update_state");
export const setCheckForUpdates = (on: boolean) => invoke<UpdateState>("set_check_for_updates", { on });
export const checkForUpdate = () => invoke<UpdateState>("check_for_update");
export const installUpdate = () => invoke<void>("install_update");
/** What the settings page should show first: "updates" scrolls to the Updates block. Said once. */
export const takeSettingsFocus = () => invoke<string | null>("take_settings_focus");

// The quick-add popup, for its own page.
/** Hides the popup and gives the keyboard back to the window that had it. */
export const closeQuickAdd = () => invoke<void>("quick_add_close");
/** Brings the popup back, without the keyboard, to say that a task was not added. */
export const revealQuickAdd = () => invoke<void>("quick_add_reveal");
/** Tells the window how tall the page's content is, in CSS pixels. */
export const resizeQuickAdd = (height: number) => invoke<void>("quick_add_resize", { height });

const on =
  <T>(event: string) =>
  (handler: (payload: T) => void): Promise<UnlistenFn> =>
    listen<T>(event, (message) => handler(message.payload));

export const onUiState = on<UiState>("ui-state");
export const onUpdateState = on<UpdateState>("update-state");
export const onSettingsFocus = on<null>("settings-focus");
// Each shown source sends its own `sync-status`, `tasks-data`, `filter-result`
// and `done-today`, naming itself (`source`, or `sourceKind` for a done list);
// src/lib/lanes.ts folds them into one lane per source. A `filter-result` of
// null names no source: it clears the filter answer.
export const onSyncStatus = on<SyncStatus>("sync-status");
export const onTaskData = on<TaskData>("tasks-data");
export const onFilterResult = on<FilterResult | null>("filter-result");
export const onNotice = on<Notice>("task-notice");
export const onDoneToday = on<DoneToday>("done-today");
/** Another skin is in use; sent to every window. */
export const onSkinChanged = on<SkinLook>("skin-changed");
/** A reminder was clicked: the widget is coming to the front, and this task should open. */
export const onRevealTask = on<string>("reveal-task");
/** A Google sign-in has ended. */
export const onGoogleSignIn = on<GoogleSignIn>("google-sign-in");
/** A Microsoft sign-in has ended. */
export const onMicrosoftSignIn = on<MicrosoftSignIn>("microsoft-sign-in");
/** Outlook's events or how reading them goes have changed. */
export const onOutlookCalendarEvents = on<CalendarData>("outlook-calendar-events");
/** The calendar events or how reading them goes have changed. */
export const onCalendarEvents = on<CalendarData>("calendar-events");
/** The focus task or its timer has changed: from a command, or because a phase ended. */
export const onFocusChanged = on<FocusState>("focus-changed");
/** The done history has changed. */
export const onDoneHistory = on<DoneHistory>("done-history");
/**
 * The quick-add popup is on screen. `focused` is false when it does not have
 * the keyboard: Windows would not hand it over, or the popup came back by
 * itself to report a failure.
 */
export const onQuickAddShown = on<{ focused: boolean }>("quick-add-shown");
export const onQuickAddHidden = on<null>("quick-add-hidden");

// Diagnostics and backups (milestone 12). Mirror the commands in src-tauri.

/** Plain text for a bug report: versions, sync and queue state, recent errors. No tokens, task names or notes. */
export const diagnosticsReport = () => invoke<string>("diagnostics_report");
/** Opens the log folder in Explorer, making it first. Rejects with a message. */
export const openLogFolder = () => invoke<void>("open_log_folder");

/** One setting a backup would change, as readable labels and values. */
export interface BackupChange {
  setting: string;
  from: string;
  to: string;
}
export interface BackupSkin {
  name: string;
  file: string;
  ok: boolean;
  problem: string | null;
  /** A skin with this file name is installed already and would be replaced. */
  replaces: boolean;
}
/** What happens to the Notion mapping: "none" is not in the file. */
export type NotionMappingChange = "none" | "same" | "new" | "invalid";
export interface BackupPreview {
  /** File name only. */
  file: string;
  /** The Tickpane version that wrote the file. */
  app: string;
  /** RFC 3339, as in the file. */
  exportedAt: string;
  changes: BackupChange[];
  skins: BackupSkin[];
  notionMapping: NotionMappingChange;
  /** Calendars chosen in the file. */
  calendars: number;
  /** Settings in the file that could not be read, as labels. */
  ignored: string[];
  sourceNote: string | null;
}
/** Windows' save dialog over the settings window. Resolves to the saved file's NAME, or null when cancelled. */
export const exportBackup = () => invoke<string | null>("export_backup");
/** Windows' open dialog for a backup file. Resolves to the path chosen, or null when cancelled. */
export const pickBackup = () => invoke<string | null>("pick_backup");
export const previewBackup = (path: string) => invoke<BackupPreview>("preview_backup", { path });
/** Applies the previewed file. Resolves to a note (for example a skin that could not be installed), or null. */
export const applyBackup = (path: string) => invoke<string | null>("apply_backup", { path });
