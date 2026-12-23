<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    addEvent,
    addTask,
    changeEvent,
    completeTask,
    deleteEvent,
    discardPending,
    dismissSettingsProblem,
    getPending,
    dismissSkinNotice,
    endPeek,
    focusTimer,
    getCalendarEvents,
    getDoneHistory,
    getDoneLists,
    getEventCalendars,
    getFocus,
    getLanes,
    getUiState,
    onCalendarEvents,
    onDoneHistory,
    onDoneToday,
    onFilterResult,
    onFocusChanged,
    onNotice,
    onRevealTask,
    onSyncStatus,
    onTaskData,
    onUiState,
    openLink,
    openSettings,
    openTask,
    refresh,
    refreshDoneToday,
    restoreTask,
    setCompact,
    setDaySummary,
    setDueCounts,
    setFocus,
    setGroupCollapsed,
    setLocked,
    setReminderSchedule,
    setView,
    undoComplete,
    updateTask,
    updateTasks,
    widgetReady,
    type AddExtra,
    type CalendarData,
    getOutlookCalendarEvents,
    onOutlookCalendarEvents,
    type CalendarEvent,
    type CalendarInfo,
    type DoneHistory,
    type DoneToday as DoneList,
    type EventEdit,
    type FilterResult,
    type NewEvent,
    type PendingItem,
    type FocusState,
    type SourceKind,
    type SyncStatus,
    type TimerAction,
    type UiState,
  } from "../lib/backend";
  import { calendarNote as calendarNoteOf, mergeCalendars } from "../lib/calendar-merge";
  import { dayOf, parseDue, type Day } from "../lib/dates";
  import type { EventRow as EventRowModel } from "../lib/events";
  import { doneLabel, doneRows, type DoneRow } from "../lib/done";
  import {
    addTarget,
    addTargets,
    combinedStatus,
    doneNoteOf,
    foldLane,
    laneNotices,
    laneSet,
    leadSource,
    mergeData,
    mergeDone,
    mergeFilter,
    scheduleSyncedAt,
    withBundles,
    withDoneLists,
    type Lane,
    type LaneEvent,
    type LaneNotice,
  } from "../lib/lanes";
  import { isPendingId, markFor, pendingLabel, pendingRows, queuedAddMessage, rowActions, type PendingRow } from "../lib/pending";
  import { reminderSchedule } from "../lib/reminders";
  import { daySummary } from "../lib/summary";
  import { doneStreak, doneWeek, showsWeekButton } from "../lib/history";
  import { moveAllTo, rescheduleEdit } from "../lib/edits";
  import {
    draftForTask,
    eventAddedSummary,
    eventChangeSummary,
    eventDeleteSummary,
    eventMoveSummary,
    localZone,
    moveToDay,
    readOnlyReason,
    undoEditOf,
    type AddMode,
    type EventDraft,
  } from "../lib/event-edits";
  import { DeferredDeletes, draggedEventKey, eventDragId, eventDropDay, stillHidden, visibleEvents, withKey, withoutKey } from "../lib/widget-events";
  import { placeCandidates, sameView, searchStatus, searchTitle } from "../lib/find";
  import { clearedFocus, clearedFocusFate, FOCUS_PRESETS, focusFromTask, focusTaskOf, isClosing, presetsFor, timerLabel, type ClearedFocus } from "../lib/focus";
  import { hotkeyWarning } from "../lib/hotkeys";
  import { afterCompleting, listKey, nextRow, type KeyPlace } from "../lib/keys";
  import { dropDayOf, isDropHover, MOVE_UNDO_MS, moveSummary, nudgeDay, stripDays, undoMoveEdit, type DropTarget } from "../lib/moves";
  import {
    addProjectId,
    addTargetFor,
    capabilitiesFor,
    defaultKind,
    effectiveView,
    filtersHeading,
    searchFieldsFor,
    shownKinds,
    shownLevel,
    sourceNameFor,
    switchOptions,
    unionCapabilities,
    viewOptionsFor,
  } from "../lib/source";
  import { isCompletable, plainText, priorityLevel, type DueInput, type Task, type TaskData } from "../lib/todoist";
  import {
    addedSummary,
    buildView,
    closeFailure,
    countLabel,
    dueCounts,
    moveFailure,
    OVERDUE_GROUP,
    overdueCount,
    placeTask,
    projectOfTask,
    projectsOfSource,
    searchTasks,
    showsToday,
    subtaskRows,
    undoSummary,
    viewTitle,
    whereLabel,
    type Row,
    type SearchRow,
    type View,
  } from "../lib/views";
  import AddBox from "./AddBox.svelte";
  import ConnectPanel from "./ConnectPanel.svelte";
  import SourceChooser from "./SourceChooser.svelte";
  import { showsChooser } from "../lib/local-start";
  import DoneToday from "./DoneToday.svelte";
  import DropStrip from "./DropStrip.svelte";
  import EventRow from "./EventRow.svelte";
  import FocusCard from "./FocusCard.svelte";
  import MoveOverdue from "./MoveOverdue.svelte";
  import PendingList from "./PendingList.svelte";
  import SearchBox from "./SearchBox.svelte";
  import TaskRow from "./TaskRow.svelte";
  import Tick from "./Tick.svelte";
  import Timeline from "./Timeline.svelte";
  import ViewSwitcher from "./ViewSwitcher.svelte";
  import { attachDrag } from "./drag";

  let ui = $state<UiState | null>(null);
  /**
   * Each shown source's part of what the widget shows: its tasks, how it
   * syncs, its filter answer and what was completed in it, as its events and
   * the readings bring them (src/lib/lanes.ts). Raw, never deep state: the
   * lanes' objects are tagged with their source in place, and every lane is
   * replaced wholesale.
   */
  let lanes = $state.raw<readonly Lane[]>([]);
  /** The sources whose tasks show, in order; none until the backend has said. */
  const shown = $derived(shownKinds(ui));
  /** One value that changes only when the shown sources do. */
  const shownKey = $derived(shown.join(","));
  /** Two or more sources are shown: the only time rows have source marks, All projects has source headings, and so on. */
  const multi = $derived(shown.length >= 2);
  const shownLanes = $derived(laneSet(lanes, shown));
  /** The default source, where new tasks go unless another is picked. */
  const fallback = $derived(defaultKind(ui));
  /** The first reading of the lanes is over, whether or not it worked. */
  let lanesStarted = $state(false);
  /** The shown sources the lanes were last read for, as `shownKey`, once that reading is over. */
  let lanesReadFor = $state("");
  /**
   * The shown sources have changed and the lanes are being read for them. A
   * source newly shown sends its events before the window state that shows it,
   * so they are not taken; until the reading brings what they said, its lane
   * knows nothing.
   */
  const rereading = $derived(lanesStarted && shownKey !== "" && shownKey !== lanesReadFor);
  type FromLanes = {
    data: TaskData;
    status: SyncStatus | null;
    filter: FilterResult | null;
    done: DoneList | null;
    doneText: string | null;
    syncedAt: number | null;
    lead: SourceKind;
  };
  /** What the lanes made last: shown on while the lanes are read for other sources. */
  let lastFromLanes: FromLanes | null = null;
  // What the widget shows, merged from the lanes. With one source shown these
  // are that source's own objects, as before; with several, each object is
  // tagged with its source and the body reads one combined status.
  const fromLanes = $derived.by((): FromLanes => {
    const next: FromLanes = {
      data: mergeData(shownLanes),
      status: combinedStatus(shownLanes, fallback),
      filter: mergeFilter(shownLanes),
      done: mergeDone(shownLanes, ui?.sources ?? []),
      doneText: doneNoteOf(shownLanes, ui?.sources ?? []),
      // When the tasks the reminders and the morning summary are read from were synced.
      syncedAt: scheduleSyncedAt(shownLanes),
      lead: leadSource(shownLanes, fallback) ?? fallback,
    };
    // Switched to other sources, the widget goes on showing what it showed
    // until the reading for them is over (one answer away, never longer),
    // rather than an empty widget in between, as one source's switch did.
    if (next.status === null && rereading && lastFromLanes) return lastFromLanes;
    lastFromLanes = next;
    return next;
  });
  const data = $derived(fromLanes.data);
  const status = $derived(fromLanes.status);
  const filter = $derived(fromLanes.filter);
  /** What was completed lately, as the backend lists it; the page keeps today's. */
  const done = $derived(fromLanes.done);
  /** The source the widget as a whole speaks for: the connect, setup and "can't load" screens are about it. */
  const lead = $derived(fromLanes.lead);
  /** What was completed on earlier days, kept on this PC by the backend; null until it has said. */
  let history = $state.raw<DoneHistory | null>(null);
  /** The list of what was completed today shows in place of the tasks. */
  let showDone = $state(false);
  /** The list of changes waiting to be sent shows in place of the tasks. */
  let showPending = $state(false);
  /** What the queue holds; read when the list opens and again whenever the queue changes while it is open. */
  let pendingItems = $state.raw<PendingItem[]>([]);
  let now = $state(new Date());
  /** Calendar events and how reading them goes; never tasks. Only the backend changes them. */
  let calendar = $state.raw<CalendarData | null>(null);
  /** Outlook Calendar events and how reading them goes; merged with Google's below. */
  let outlook = $state.raw<CalendarData | null>(null);
  const merged = $derived(mergeCalendars(calendar, outlook));
  /** The event that is opened, showing its details. One at a time. */
  let eventOpen = $state<string | null>(null);
  /**
   * Events deleted here whose delete waits for its Undo time, or for the
   * backend's answer: hidden from everything that shows events meanwhile.
   */
  let hiddenEvents = $state.raw<ReadonlySet<string>>(new Set());
  /** Those deletes, each sent when its own Undo time is over; nothing is sent for one taken back, or when the widget closes first. */
  const deletes = new DeferredDeletes(MOVE_UNDO_MS);
  /** The calendars an event can be added to (chosen, owned, with the permission to change events), primary first; none without it. */
  let eventCalendars = $state.raw<CalendarInfo[]>([]);
  /** The focus task and its timer, as the backend keeps them; null until it has said. */
  let focus = $state.raw<FocusState | null>(null);
  /** The time the focus timer is read at: moved on once a second while it runs, and whenever the focus changes. */
  let clockNow = $state(Date.now());

  /** The add-task box is showing. */
  let adding = $state(false);
  /** What the add box holds: kept here, so that the search taking the box's place does not lose it. */
  let addText = $state("");
  /** Whether the add box adds a task or a calendar event, kept here for the same reason. */
  let addMode = $state<AddMode>("task");
  /** The event "Add to calendar" made for a task, which the add box shows in Event mode; null otherwise. */
  let eventDraft = $state.raw<EventDraft | null>(null);
  /**
   * Multi mode: the source picked in the add box for new tasks; null until one
   * is picked, and the box starts on the viewed project's source, else the
   * default. A pick lasts while the box is open and the source can take tasks.
   */
  let pickedTarget = $state<SourceKind | null>(null);
  /** The add box held typed text when the search took its place: it comes back with it when the search closes. */
  let addBeforeSearch = false;
  /** The search box is showing, and the list shows what it finds in place of the view. */
  let searching = $state(false);
  let query = $state("");
  let searchBox = $state<ReturnType<typeof SearchBox>>();
  /** The task the keyboard was on when the search opened, to go back to when it closes. */
  let beforeSearch: string | null = null;
  /** The one row that has something open under it: the reschedule buttons or the editor. */
  let open = $state<{ id: string; what: "schedule" | "edit" } | null>(null);
  /** The task that is opened, showing its description, subtasks and link. One at a time. */
  let detailsFor = $state<string | null>(null);
  /** The list, for finding the rows the arrow keys move between. */
  let list = $state<HTMLElement>();
  /** The task the keyboard was last on, to come back to at the next peek. */
  let keyboardTask: string | null = null;
  /** Something that went wrong with a change, said once and then cleared. */
  let notice = $state<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const NOTICE_MS = 10_000;

  /**
   * The task or the event being dragged to another day; null while none is.
   * `id` is the task's id, or for an event `eventDragId` of its key.
   */
  let dragging = $state.raw<{ id: string; name: string } | null>(null);
  /** The key of the event being dragged, while it is one. */
  const draggingEvent = $derived(dragging ? draggedEventKey(dragging.id) : null);
  /** The drop target under the pointer while a task is dragged. */
  let dropHover = $state.raw<DropTarget | null>(null);
  /** Where the label that follows the pointer is. */
  let ghostAt = $state.raw({ x: 0, y: 0 });

  /**
   * The newest thing other than a completion that Undo can take back, for
   * MOVE_UNDO_MS: a task's move, an event's change or move, or an event's
   * delete. What the Undo bar says, and what taking it back does.
   */
  let undoAction = $state.raw<{ text: string; serial: number; run: () => void } | null>(null);
  let undoSerial = 0;
  let undoTimer: ReturnType<typeof setTimeout> | undefined;
  /** The focus task that completing it took away, to put back if the completion is undone or fails. */
  let focusCleared = $state.raw<ClearedFocus | null>(null);
  /** Its closing entry has been seen, so once that is gone the completion has gone through or failed. */
  let focusClearedSeen = false;

  /** The last thing the user did was press a key, not the pointer: a move made then is followed by the keyboard. */
  let keyed = false;
  /**
   * The task the keyboard follows for a while after it moves or is shown in
   * the list: its row is focused whenever the list changes. A task that moved
   * out of the list sends the keyboard on to the row that took its place
   * (`fallback`, for a move). The user's next key or press ends it.
   */
  let follow = $state.raw<{ id: string; moved: boolean; fallback: string | null; until: number } | null>(null);
  const FOLLOW_MS = 5000;

  /** What the footer says during a peek; the whole of it is in its tooltip. */
  const PEEK_HINT = "↑↓ Space → D F Alt+↓↑ Ctrl+F · Esc puts it back";
  const PEEK_KEYS =
    "Up and Down move between the tasks, Space or Enter completes one, Right opens it and Left closes it, Ctrl+Z undoes. " +
    "D picks a day for it, Alt+Down and Alt+Up move it a day later or earlier, and F makes it the focus task. " +
    "Ctrl+F searches; in the results Enter shows the task in its list. " +
    "Esc, a click elsewhere or the peek hotkey puts the widget back behind your windows.";

  const clockFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

  // Until the backend answers, behave as locked so nothing can be dragged by accident.
  const locked = $derived(ui?.locked ?? true);
  /** In front of the windows for a look, with the keyboard, until Esc or a click elsewhere. */
  const peeking = $derived(ui?.peeking ?? false);
  /**
   * Folded down to the title and a task count. The backend sizes the window to
   * match; a peek opens it out for as long as it lasts, since it is for the list.
   */
  const compact = $derived((ui?.compact ?? false) && !peeking);
  /**
   * What the shown sources can do between them, for the choices about the
   * whole widget (which views there are, Done today, the Timeline); with one
   * source shown, its own. Todoist's until the backend has said. Anything done
   * to a task goes by its own source's (`capabilitiesFor(ui, task.source)`).
   */
  const caps = $derived(unionCapabilities(ui));
  /** What the source the widget speaks for is called. */
  const sourceName = $derived(sourceNameFor(ui, lead));
  const options = $derived(viewOptionsFor(ui));
  const view = $derived<View>(effectiveView(ui?.view ?? { kind: "today" }, caps));
  const connected = $derived(status?.auth === "ok");
  const collapsed = $derived(new Set(ui?.collapsedGroups ?? []));
  const title = $derived(viewTitle(view, data, options));
  const today = $derived(dayOf(now));
  /** Set while a ticked task can still be brought back. */
  const undoText = $derived(undoSummary(data));
  /** Changes with each newly ticked task, which restarts the countdown line. */
  const undoKey = $derived(data.closing.filter((each) => each.undoable).at(-1)?.id ?? "");
  /**
   * What the Undo bar offers: the newest of `undoAction` (a move, an event's
   * change or delete) and a completion, since a completion takes away the
   * other's Undo. A completion's countdown is the stylesheet's own; the
   * other's is MOVE_UNDO_MS.
   */
  const undoBar = $derived(
    undoAction
      ? { text: undoAction.text, key: `action:${undoAction.serial}`, length: `${MOVE_UNDO_MS}ms` }
      : undoText
        ? { text: undoText, key: `done:${undoKey}`, length: null }
        : null,
  );

  /** Multi mode: the sources a new task can go to, offered in the add box when there are two or more. */
  const targets = $derived(multi ? addTargets(ui, shownLanes) : []);
  /**
   * Everything the add box shows and sends, for the source the task goes to:
   * with one source shown, that source, exactly as before.
   */
  const addTo = $derived(addTargetFor(ui, addTarget(ui, shownLanes, view, pickedTarget), view, data.projects));

  /** The filter answer on hand belongs to the filter being shown. */
  const filterAnswer = $derived(view.kind === "filter" && filter !== null && filter.query === view.query ? filter : null);
  /**
   * The calendars' events (Google's and Outlook's, merged) as everything in
   * the widget shows them: without those whose delete is waiting or under way.
   */
  const shownEvents = $derived(visibleEvents(merged?.events ?? [], hiddenEvents));
  // While a task or an event is dragged, Upcoming lists all its days, empty ones too, so that each can take it.
  const model = $derived(
    buildView(view, data, filterAnswer?.tasks ?? null, collapsed, now, dragging ? { ...options, allDays: view.kind === "upcoming" } : options, shownEvents),
  );
  /** Events are showing in this view, whether or not there are tasks. */
  const hasEvents = $derived(model.groups.some((each) => each.events.length > 0));
  /** What the footer says about the calendar, only when the user has to know; the cached events stay shown. */
  const calendarNote = $derived(calendarNoteOf(calendar, outlook));
  /** The tasks can be searched: the source is connected and set up, and has sent its tasks. */
  const canSearch = $derived(connected && (status?.hasSnapshot ?? false) && !status?.setup);
  /** What a search looks in besides the names, as the shown sources have it. */
  const searchFields = $derived(searchFieldsFor(ui));
  /** The list shows what the search finds, in place of the view. */
  const showingResults = $derived(searching && canSearch);
  const results = $derived(showingResults ? searchTasks(data, query, now, options, searchFields) : { rows: [] as SearchRow[], total: 0 });
  const searchLine = $derived(searchStatus(query, results.rows.length, results.total));

  /** The focus task, while its source is shown and it is in the list of tasks. */
  const focusTask = $derived(connected && status?.hasSnapshot && ui ? focusTaskOf(focus, data, shown) : null);
  const focusName = $derived(focusTask ? plainText(focusTask.content) : "Focus time");
  /** What the focus task's own source can do. */
  const focusCaps = $derived(capabilitiesFor(ui, focusTask?.source));
  const focusProject = $derived(focusTask && focusCaps.projects ? projectOfTask(data.projects, focusTask) : null);
  /** In multi mode, where the focus task is: "Todoist · Work", or its source's name alone. */
  const focusWhere = $derived(multi && focusTask?.source ? whereLabel(focusProject, focusTask.source, options) : null);
  /** The focus timer, running or paused; null while there is none. */
  const timerState = $derived(focus?.timer ?? null);
  const timerRunning = $derived(timerState !== null && timerState.endsAt !== null);
  /** The focus card shows: there is a focus task to show, or a timer. */
  const focusShown = $derived(focusTask !== null || timerState !== null);

  type Body = "starting" | "connect" | "setup" | "loading" | "unreachable" | "filter-loading" | "filter-error" | "empty" | "list";

  // Decides what the body shows. An empty list is only ever shown when the source
  // has actually told us there is nothing: never while loading or after a failure.
  // A source that has to be set up in Settings first says so instead of a list.
  const body = $derived.by<Body>(() => {
    if (!status) return "starting";
    if (status.auth !== "ok") return "connect";
    if (status.setup) return "setup";
    if (!status.hasSnapshot) return status.phase === "offline" || status.phase === "error" ? "unreachable" : "loading";
    if (view.kind === "filter") {
      if (!filterAnswer) return "filter-loading";
      if (filterAnswer.tasks === null) return "filter-error";
    }
    // Events are shown even when no task is.
    return model.total === 0 && !hasEvents ? "empty" : "list";
  });

  /** An account was picked from the first-start chooser in this page session: its own connect screen shows. */
  let pickedAccount = $state(false);
  const chooserShown = $derived(!!ui && showsChooser(ui.chooseSource, body, pickedAccount));

  const dateLabel = $derived(
    now.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" }),
  );

  const subtitle = $derived.by(() => {
    if (body !== "list" && body !== "empty") return dateLabel;
    const count = `${model.total} ${model.total === 1 ? "task" : "tasks"}`;
    return showsToday(view) ? `${dateLabel} · ${count}` : count;
  });

  const statusLine = $derived.by((): { tone: "ok" | "warn" | "idle"; text: string } => {
    if (peeking) return { tone: "ok", text: PEEK_HINT };
    // A first start is unlocked, so the chooser's line comes before the drag hint.
    if (chooserShown) return { tone: "idle", text: "Choose where to keep your tasks" };
    if (!locked) return { tone: "ok", text: "Drag the header to move, an edge to resize" };
    if (!status) return { tone: "idle", text: "Starting…" };
    if (status.auth !== "ok") return { tone: "idle", text: "Not connected" };
    const time = status.syncedAt === null ? null : clockFormat.format(status.syncedAt);
    if (status.phase === "offline") return { tone: "warn", text: time ? `offline · last updated ${time}` : "offline" };
    if (status.phase === "error") return { tone: "warn", text: time ? `sync problem · last updated ${time}` : "sync problem" };
    return time ? { tone: "ok", text: `Synced ${time}` } : { tone: "idle", text: "Syncing…" };
  });

  /** Set while a hotkey does not work, so that it never fails unnoticed. */
  const hotkeyProblem = $derived(ui ? hotkeyWarning(ui.hotkey, ui.peekHotkey) : null);

  /** What the folded widget says next to its title: how many tasks the view holds, or why it holds none. */
  const summary = $derived.by((): { text: string; overdue: number; warn: boolean } => {
    const instead = (text: string, warn = false) => ({ text, overdue: 0, warn });
    switch (body) {
      case "starting":
        return instead("Starting…");
      case "connect":
        return instead(status?.auth === "invalid" ? "Reconnect needed" : "Not connected", true);
      case "setup":
        return instead("Needs setting up", true);
      case "loading":
        return instead("Loading…");
      case "unreachable":
        return instead("Can't load tasks", true);
      case "filter-loading":
        return instead("Running filter…");
      case "filter-error":
        return instead("Filter problem", true);
      default:
        return { text: countLabel(model.total), overdue: overdueCount(model), warn: false };
    }
  });

  /**
   * Multi mode only: one line for each shown source in trouble (offline,
   * signed out, needing setup), under the header. None with one source, whose
   * trouble the body and the footer say as before.
   */
  const notices = $derived(multi ? laneNotices(shownLanes, ui?.sources ?? [], now) : []);

  /** Something the folded widget would otherwise keep to itself; shown as a dot with the text behind it. */
  const foldedAlert = $derived(
    notice ?? ui?.settingsProblem ?? ui?.skinNotice ?? (statusLine.tone === "warn" ? statusLine.text : null) ?? notices[0]?.text ?? hotkeyProblem?.detail ?? null,
  );

  /** The folded bar shows the focus task, or the timer, in place of the view's title. */
  const barFocus = $derived(focusShown);
  /** The folded bar offers Undo: while it shows the focus, or just after the focus task was completed. */
  const barUndo = $derived(undoBar !== null && (barFocus || focusCleared !== null));

  /** Today's completions, the same today as the Today view's. */
  const doneToday = $derived(connected && caps.completedToday ? doneRows(done, now) : []);
  /** How many were completed today; null until the source has been asked, and for a source that has no such list. */
  const doneCount = $derived(connected && caps.completedToday && done?.ready ? doneToday.length : null);
  /** Where the list of completions comes from, when it is not simply the service's own; with several sources, each one's. */
  const doneText = $derived(fromLanes.doneText);
  /** The seven days ending today, over the list of what was done: today's count is the live list's, the earlier days' the history's. */
  const doneDays = $derived(connected && caps.completedToday ? doneWeek(history, doneCount, today) : []);
  const doneRun = $derived(doneDays.length > 0 ? doneStreak(history, doneCount, today) : 0);
  /** The footer offers the week when today has nothing to count yet but the week has. */
  const weekButton = $derived(showsWeekButton(doneCount, doneDays));

  /** How many changes wait to be sent; 0 for a backend that does not say. */
  const pendingCount = $derived(connected ? (status?.pending ?? 0) : 0);
  const pendingText = $derived(pendingLabel(pendingCount));
  /** Each waiting change names its own source. */
  const pendingListRows = $derived(pendingRows(pendingItems, (kind) => sourceNameFor(ui, kind)));
  let pendingRequest = 0;

  // The list is read when it opens, and again when the queue changes under it.
  $effect(() => {
    void status?.pending;
    void data.pending;
    if (!showPending) return;
    const request = ++pendingRequest;
    getPending().then(
      (items) => {
        if (request === pendingRequest) pendingItems = items;
      },
      (reason) => console.error("could not read the pending changes", reason),
    );
  });

  /**
   * What the tray icon's tooltip is told: how many tasks are due today and how
   * many are overdue, whichever view is showing, and how many were completed
   * today. Nothing while there are no tasks to count.
   */
  const counts = $derived(
    connected && status?.hasSnapshot ? { ...dueCounts(data, now, options), done: doneCount ?? 0, pending: pendingCount } : null,
  );
  let reported: string | undefined;
  $effect(() => {
    const key = counts ? `${counts.today}/${counts.overdue}/${counts.done}/${counts.pending}` : "none";
    if (key === reported) return;
    reported = key;
    void setDueCounts(counts);
  });

  // The reminders keep time in the backend, which is told what is due by the
  // same reading of the dates as the lists use: whenever the tasks change,
  // and every ten minutes, for a PC whose time zone or daylight saving moved.
  // The sync time goes along, so that the backend decides what was missed
  // while the PC slept only on a list made after it woke. The status comes
  // after the tasks it describes, so this time is never newer than the list.
  // With several sources, it is the oldest of the sources the tasks came from.
  const scheduleTick = $derived(Math.floor(now.getTime() / 600_000));
  // Plain values, so that a change of the sync phase alone sends nothing, and
  // a sync that changed none of the list sends only its time.
  const scheduleLive = $derived(connected && (status?.hasSnapshot ?? false));
  const scheduleSynced = $derived(fromLanes.syncedAt);
  let sentSchedule: string | undefined;
  $effect(() => {
    void scheduleTick;
    const entries = scheduleLive ? reminderSchedule(data, new Date(), options) : [];
    const key = JSON.stringify(entries);
    const changed = key !== sentSchedule;
    sentSchedule = key;
    void setReminderSchedule(changed ? entries : null, scheduleLive ? scheduleSynced : null);
  });

  // The morning summary is shown by the backend at the set time, from what
  // the page says today holds: the Today view's tasks and the calendar's
  // events, whatever view is showing, read the same way. It goes over like
  // the reminders' list: when it changes, and every ten minutes (`null`
  // when unchanged keeps what was sent), with the sync time; and nothing
  // while there are no tasks to read it from.
  let sentDaySummary: string | undefined;
  $effect(() => {
    void scheduleTick;
    if (!scheduleLive) {
      sentDaySummary = undefined;
      void setDaySummary(null, null);
      return;
    }
    const at = new Date();
    const events = shownEvents;
    const todayModel = buildView({ kind: "today" }, data, null, new Set(), at, options, events);
    const day = daySummary(todayModel, events, dayOf(at), at, { timesOfDay: caps.timesOfDay });
    const key = JSON.stringify(day);
    const changed = key !== sentDaySummary;
    sentDaySummary = key;
    void setDaySummary(changed ? day : null, scheduleSynced);
  });

  /** Adding and changing events was allowed at the Google sign-in. */
  const writeAllowed = $derived(ui?.google.calendarWriteAllowed ?? false);
  /** The calendars chosen for the widget, as one value that changes only when they do. */
  const chosenCalendars = $derived(ui?.google.calendars.join("\n") ?? "");
  let calendarsRequest = 0;

  // The calendars an event can be added to are read at the start, and again
  // whenever the permission, the chosen calendars or the calendar's data
  // change. The backend answers from memory, without asking Google.
  $effect(() => {
    void chosenCalendars;
    void calendar;
    const request = ++calendarsRequest;
    if (!writeAllowed) {
      if (untrack(() => eventCalendars.length) > 0) eventCalendars = [];
      return;
    }
    getEventCalendars().then(
      (calendars) => {
        if (request === calendarsRequest) eventCalendars = calendars;
      },
      (error) => console.error("could not read the calendars for events", error),
    );
  });

  // An event the calendar no longer has (deleted here, or elsewhere) has
  // nothing left to hide, unless its delete is still waiting for its time.
  $effect(() => {
    const all = calendar?.events ?? [];
    untrack(() => {
      const kept = stillHidden(hiddenEvents, all, (key) => deletes.waiting(key));
      if (kept !== hiddenEvents) hiddenEvents = kept;
    });
  });

  /** The shown sources a reading of the lanes was last asked for. */
  let lanesAskedFor = "";
  let lanesRequest = 0;

  // When the shown sources change after the start, the lanes are read again:
  // what a newly shown source said before the window state showed it. The
  // reading never goes over what an event has brought since.
  $effect(() => {
    const key = shownKey;
    if (!lanesStarted || key === "" || key === lanesAskedFor) return;
    lanesAskedFor = key;
    const request = ++lanesRequest;
    Promise.all([getLanes(), getDoneLists()])
      .then(
        ([bundles, lists]) => {
          if (request !== lanesRequest) return;
          const kinds = shown;
          lanes = withDoneLists(withBundles(lanes, bundles, kinds), lists, kinds);
        },
        (error) => console.error("could not read the shown sources", error),
      )
      .finally(() => {
        if (request === lanesRequest) lanesReadFor = key;
      });
  });

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then((stop) => (disposed ? stop() : stops.push(stop)));

    // What an event has brought before the first reading came back is newer
    // than that reading: the first sync can end while the page starts. Each
    // source's events go to its own lane, which keeps the newer of its tasks
    // (a large reading can arrive late) and what an event brought over a
    // reading (src/lib/lanes.ts).
    const heard = { ui: false };
    keep(onUiState((next) => ((heard.ui = true), (ui = next))));
    const fold = (update: LaneEvent) => (lanes = foldLane(lanes, update, untrack(() => shown)));
    keep(onSyncStatus((payload) => fold({ event: "sync-status", payload })));
    keep(onTaskData((payload) => fold({ event: "tasks-data", payload })));
    keep(onFilterResult((payload) => fold({ event: "filter-result", payload })));
    keep(onDoneToday((payload) => fold({ event: "done-today", payload })));
    // The done history has a reading of its own too: only the week over Done today needs it.
    let heardHistory = false;
    keep(onDoneHistory((next) => ((heardHistory = true), (history = next))));
    getDoneHistory()
      .then((initial) => {
        if (!heardHistory) history = initial;
      })
      .catch((error) => console.error("could not read the done history", error));
    // The calendar has a reading of its own, so that a failure there never holds the widget back.
    let heardCalendar = false;
    keep(onCalendarEvents((next) => ((heardCalendar = true), (calendar = next))));
    getCalendarEvents()
      .then((initial) => {
        if (!heardCalendar) calendar = initial;
      })
      .catch((error) => console.error("could not read the calendar events", error));
    // Outlook's events likewise: a failure there never holds the widget back.
    let heardOutlook = false;
    keep(onOutlookCalendarEvents((next) => ((heardOutlook = true), (outlook = next))));
    getOutlookCalendarEvents()
      .then((initial) => {
        if (!heardOutlook) outlook = initial;
      })
      .catch((error) => console.error("could not read the Outlook events", error));
    // So has the focus task, kept on this PC by the backend.
    let heardFocus = false;
    keep(onFocusChanged((next) => ((heardFocus = true), applyFocus(next))));
    getFocus()
      .then((initial) => {
        if (!heardFocus) applyFocus(initial);
      })
      .catch((error) => console.error("could not read the focus task", error));
    keep(onRevealTask((id) => revealTask(id)));
    // A ticked task that could not be completed is back in the list; say why.
    keep(onNotice((next) => say(closeFailure(next.tasks, next.reason))));

    Promise.all([getUiState(), getLanes(), getDoneLists()])
      .then(([initialUi, bundles, lists]) => {
        if (!heard.ui) ui = initialUi;
        const kinds = shownKinds(ui);
        lanes = withDoneLists(withBundles(lanes, bundles, kinds), lists, kinds);
        // What the backend showed when it answered; if the shown sources have changed since, they are read again.
        lanesAskedFor = shownKinds(initialUi).join(",");
        lanesReadFor = lanesAskedFor;
      })
      .catch((error) => console.error("could not read the widget state", error))
      .finally(() => {
        lanesStarted = true;
        void widgetReady();
      });

    // Keeps "today", overdue marks and the date line right as time passes.
    const clock = setInterval(() => (now = new Date()), 30_000);

    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      clearInterval(clock);
      clearTimeout(noticeTimer);
      clearTimeout(undoTimer);
      // A widget closed within an event's Undo time deletes nothing.
      deletes.dropAll();
    };
  });

  /** Shows a problem for a while; one that has to be read, such as which tasks were not moved, until it is dismissed. */
  function say(text: string, untilDismissed = false) {
    notice = text;
    clearTimeout(noticeTimer);
    if (!untilDismissed) noticeTimer = setTimeout(() => (notice = null), NOTICE_MS);
  }

  /** A source's notice in full, with the service's own words under it: the line itself may be cut short. */
  const noticeTitle = (each: LaneNotice) => (each.detail && each.detail !== each.text ? `${each.text}\n${each.detail}` : each.text);

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");
  const sayFailure = (reason: unknown) => say(messageOf(reason));

  /** The widget has the keyboard: it is peeking, or its window is the one being typed in. */
  const hasKeyboard = () => peeking || document.hasFocus();

  function chooseView(next: View) {
    open = null;
    detailsFor = null;
    eventOpen = null;
    showDone = false;
    showPending = false;
    endSearch();
    void setView(next);
  }

  /** Opens the list of what was completed today in place of the tasks, or goes back. */
  function toggleDone() {
    showDone = !showDone;
    if (!showDone) return;
    showPending = false;
    open = null;
    adding = false;
    endSearch();
    void refreshDoneToday();
  }

  /** Opens the list of changes waiting to be sent in place of the tasks, or goes back. */
  function togglePending() {
    showPending = !showPending;
    if (!showPending) return;
    showDone = false;
    open = null;
    adding = false;
    endSearch();
  }

  async function discard(row: PendingRow): Promise<void> {
    try {
      await discardPending(row.id, row.source);
    } catch (reason) {
      say(messageOf(reason));
      throw reason;
    }
  }

  function restore(row: DoneRow) {
    restoreTask(row.key, row.source).catch(sayFailure);
  }

  // The search. It finds in the tasks the widget already has (src/lib/views.ts),
  // so it works offline too; the list shows what it finds in place of the view.

  /** Opens the search box with the keyboard in it; when it is open already, the keyboard goes back to it with what is typed selected. */
  function openSearch() {
    // A task being edited keeps the editor: closing it would lose what was typed.
    if (!canSearch || compact || open?.what === "edit") return;
    if (searching) {
      searchBox?.focusField(true);
      return;
    }
    const active = document.activeElement instanceof Element ? document.activeElement.closest<HTMLElement>("[data-row]") : null;
    beforeSearch = active?.dataset.taskId ?? null;
    // The search box sits where the add box does, and stands in for the other
    // lists. What is typed in the add box waits for it (Ctrl+F works there too).
    addBeforeSearch = adding && addText.trim() !== "";
    adding = false;
    showDone = false;
    showPending = false;
    open = null;
    eventOpen = null;
    // The box takes the keyboard as it shows.
    searching = true;
  }

  /** Forgets the search, and what is opened under one of its results. */
  function endSearch() {
    if (!untrack(() => searching)) return;
    searching = false;
    query = "";
    open = null;
    addBeforeSearch = false;
  }

  /**
   * Closes the search, and the keyboard goes back to the row it was on before
   * (during a peek, to a row in any case), or to the add box, with what was
   * typed in it, when the search took its place.
   */
  function closeSearch() {
    const back = beforeSearch;
    const backToAdding = addBeforeSearch;
    endSearch();
    if (backToAdding) {
      // The box takes the keyboard as it shows.
      adding = true;
      return;
    }
    if (!hasKeyboard()) return;
    void tick().then(() => {
      const all = rows();
      const row = all.find((each) => each.dataset.taskId === back) ?? (peeking ? (all.find((each) => each.dataset.taskId === keyboardTask) ?? all[0]) : undefined);
      focusRow(row);
    });
  }

  function toggleSearch() {
    if (searching) closeSearch();
    else openSearch();
  }

  function toggleAdding() {
    adding = !adding;
    if (adding) endSearch();
  }

  /** "Add to calendar" in an opened task: the add box opens, or stays open, on an event for the task, in Event mode. */
  function blockTime(task: Task) {
    eventDraft = draftForTask(task, today, new Date());
    if (adding) return;
    adding = true;
    endSearch();
  }

  // Folded away, the search box is gone, and so is the search.
  $effect(() => {
    if (compact) untrack(endSearch);
  });

  // The add box's text lasts while the box shows, or while the search stands
  // in for it; closed any other way, the box lets its text go, as it did
  // before, and opens next time on a task.
  $effect(() => {
    if (adding || searching) return;
    untrack(() => {
      addText = "";
      addMode = "task";
      eventDraft = null;
      // Opened again, the box starts on the viewed project's source or the default.
      pickedTarget = null;
    });
  });

  /**
   * Shows a task in the widget: in the view on screen if it lists it, else in
   * Today, Upcoming, its project or All projects, whichever lists it first (or
   * the task it is under), unfolding its group if need be. The row opens and
   * the keyboard goes to the task's own row, which may be a subtask's under it.
   * Used by a search result, the focus card and a clicked reminder.
   */
  function showInList(id: string): boolean {
    const task = data.tasks.find((each) => each.id === id);
    // Its own project, where its own source has projects.
    const candidates = placeCandidates(view, task, projectsOfSource(data.projects, task?.source), capabilitiesFor(ui, task?.source).projects);
    const place = placeTask(id, data, candidates, collapsed, new Date(), options, filterAnswer?.tasks ?? null);
    if (!place) {
      say(task ? `“${plainText(task.content)}” is not in any of the widget's lists.` : "That task is not in the widget's lists any more.");
      return false;
    }
    endSearch();
    showDone = false;
    showPending = false;
    adding = false;
    open = null;
    if (!sameView(place.view, view)) chooseView(place.view);
    if (place.expand) void setGroupCollapsed(place.expand, false);
    detailsFor = place.rowId;
    keyboardTask = id;
    follow = { id, moved: false, fallback: null, until: Date.now() + FOLLOW_MS };
    return true;
  }

  /** A reminder or the focus timer's notification was clicked, and the widget is coming to the front: the task opens, in a view that lists it. */
  function revealTask(id: string) {
    showDone = false;
    showPending = false;
    adding = false;
    open = null;
    showInList(id);
  }

  // While the keyboard follows a task (see `follow`), each change of the list
  // puts it back on the task's row, which a move may have made anew. Only
  // while the widget has the keyboard; a peek that starts later picks it up.
  $effect(() => {
    void model;
    void results;
    const target = follow;
    if (target === null || !hasKeyboard()) return;
    void tick().then(() => {
      if (follow !== target) return;
      if (Date.now() > target.until) {
        follow = null;
        return;
      }
      // A row sliding out of the list (the task's old place, after a move) is
      // inert while it does, as Svelte makes it, and cannot take the keyboard:
      // the task's row is its new one, if the list still has it.
      const all = rows().filter((each) => !each.closest("[inert]"));
      const row = all.find((each) => each.dataset.taskId === target.id);
      if (row) {
        if (document.activeElement !== row) focusRow(row);
        return;
      }
      // A task that was shown waits for its view; one that moved out of the list hands the keyboard on.
      if (!target.moved) return;
      follow = null;
      focusRow(all.find((each) => each.dataset.taskId === target.fallback));
    });
  });

  /** Follows a task the keyboard moved; if it leaves the list, the keyboard goes on to the row after it (or before it, at the end). */
  function followMoved(id: string) {
    const all = rows();
    const at = all.findIndex((each) => each.dataset.taskId === id);
    const next = at < 0 ? undefined : all[afterCompleting(all.map((each) => Number(each.dataset.depth ?? 0)), at)];
    follow = { id, moved: true, fallback: next?.dataset.taskId ?? null, until: Date.now() + FOLLOW_MS };
  }

  // The backend hides the task at once and tells Todoist a few seconds later,
  // which is what makes Undo possible. `row` is the row the keyboard left it
  // from, which takes part in the list again if the task stays. Completing the
  // focus task takes the focus away at once; Undo, or a failure, puts it back.
  function complete(task: Task, row?: HTMLElement) {
    if (open?.id === task.id) open = null;
    const pinned = focusTask?.id === task.id ? (focus?.task ?? null) : null;
    const cleared = pinned ? clearedFocus(pinned, task, data) : null;
    if (cleared) {
      focusCleared = cleared;
      focusClearedSeen = false;
      setFocus(null).then(applyFocus, sayFailure);
    }
    completeTask(task.id, task.source).catch((reason) => {
      if (row) delete row.dataset.leaving;
      if (cleared && focusCleared === cleared) putFocusBack();
      say(messageOf(reason));
    });
  }

  // A focus task taken away by completing it is kept until its completion has
  // gone through or failed, which may be long after, from the offline queue
  // (src/lib/focus.ts). A task that comes back brings its focus with it,
  // unless another has been pinned meanwhile.
  $effect(() => {
    const cleared = focusCleared;
    if (cleared === null) return;
    if (isClosing(cleared, data)) focusClearedSeen = true;
    const fate = clearedFocusFate(cleared, focusClearedSeen, data);
    if (fate === "wait") return;
    // Until the backend has answered, the pinned task can still be the cleared one itself.
    const pinned = untrack(() => focus?.task);
    const another = !!pinned && (pinned.id !== cleared.task.id || pinned.source !== cleared.task.source);
    if (fate === "back" && !another) putFocusBack();
    else focusCleared = null;
  });

  function putFocusBack() {
    const cleared = focusCleared;
    focusCleared = null;
    if (cleared) setFocus(cleared.task).then(applyFocus, sayFailure);
  }

  /**
   * Takes back what the Undo bar offers: a move, an event's change or its
   * delete (`undoAction`), or else the completions, with the focus task if
   * completing it took it away.
   */
  function undo() {
    const action = undoAction;
    if (action) {
      clearUndoAction();
      action.run();
      return;
    }
    if (!undoText) return;
    const cleared = focusCleared;
    if (cleared && data.closing.some((each) => each.id === cleared.task.id && each.undoable)) putFocusBack();
    void undoComplete();
  }

  /**
   * The Undo bar offers to take back what was just done, for MOVE_UNDO_MS, in
   * place of whatever it offered before. Returns its serial, by which the one
   * who offered it can tell whether the bar is still theirs.
   */
  function offerUndo(text: string, run: () => void): number {
    const serial = ++undoSerial;
    clearTimeout(undoTimer);
    undoAction = { text, serial, run };
    undoTimer = setTimeout(() => {
      if (undoAction?.serial === serial) undoAction = null;
    }, MOVE_UNDO_MS);
    return serial;
  }

  function clearUndoAction() {
    clearTimeout(undoTimer);
    undoAction = null;
  }

  /** Takes the Undo bar away if it is still the one with `serial`. */
  function withdrawUndo(serial: number) {
    if (undoAction?.serial === serial) clearUndoAction();
  }

  // A completion takes away the other Undo: the bar offers the newest.
  let lastUndoKey = "";
  $effect(() => {
    const key = undoKey;
    if (key !== "" && key !== lastUndoKey) clearUndoAction();
    lastUndoKey = key;
  });

  function toggleDetails(task: Task) {
    detailsFor = detailsFor === task.id ? null : task.id;
  }

  function openInSource(task: Task) {
    openTask(task.id, task.source).catch(sayFailure);
  }

  function openAddress(url: string) {
    openLink(url).catch(sayFailure);
  }

  // The focus task and its timer. The backend keeps both, and the time.

  function applyFocus(next: FocusState) {
    focus = next;
    clockNow = Date.now();
  }

  /** Makes the task the focus task, or stops focusing on it if it is. */
  function toggleFocus(task: Task) {
    // A task still waiting to be added has an id of its own making until it is sent.
    if (!ui || !rowActions(task.id).edit) return;
    focusCleared = null;
    // Pinned with its own source, which it shows for.
    setFocus(focusTask?.id === task.id && focusTask.source === task.source ? null : focusFromTask(task, ui.source.kind)).then(applyFocus, sayFailure);
  }

  function timerAction(action: TimerAction) {
    focusTimer(action).then(applyFocus, sayFailure);
  }

  /** The card's ✕: no focus task (of a shown source) and no timer. One after the other, so that the last answer is the newest. */
  async function stopFocusing() {
    focusCleared = null;
    try {
      if (focus?.task && ui && shown.includes(focus.task.source)) applyFocus(await setFocus(null));
      if (focus?.timer) applyFocus(await focusTimer({ kind: "stop" }));
    } catch (reason) {
      say(messageOf(reason));
    }
  }

  // The timer's clock moves once a second while it runs, always read from when the phase ends.
  $effect(() => {
    if (!timerRunning) return;
    clockNow = Date.now();
    const second = setInterval(() => (clockNow = Date.now()), 1000);
    return () => clearInterval(second);
  });

  // The keyboard in the list. The rules are in src/lib/keys.ts; this finds the rows.

  /** The rows the arrow keys move between, in the order they show: the tasks, and the subtasks of an opened one. */
  function rows(): HTMLElement[] {
    if (!list) return [];
    return [...list.querySelectorAll<HTMLElement>("[data-row]:not([data-leaving]):not([data-leaving] [data-row])")];
  }

  function placeOf(target: EventTarget | null): KeyPlace {
    if (!(target instanceof Element) || target === document.body) return "elsewhere";
    if (target.closest("input, textarea, select, [contenteditable], form, [role='menu'], [role='listbox'], [data-keys='own']")) return "own";
    if (target.matches("[data-row]")) return "row";
    return target.closest("[data-row]") ? "control" : "elsewhere";
  }

  function focusRow(row: HTMLElement | undefined) {
    if (!row) return;
    row.focus({ preventScroll: true });
    row.scrollIntoView({ block: "nearest" });
  }

  function taskOf(row: HTMLElement | undefined): Task | undefined {
    const id = row?.dataset.taskId;
    return id ? data.tasks.find((each) => each.id === id) : undefined;
  }

  /** The task of the row the keyboard is on, if it is on one. */
  function activeTaskId(): string | null {
    const active = document.activeElement;
    return active instanceof Element ? (active.closest<HTMLElement>("[data-row]")?.dataset.taskId ?? null) : null;
  }

  /** What the user did last, for whether the keyboard follows a move; either also ends following a task. */
  function noteKey() {
    keyed = true;
    follow = null;
  }

  function notePointer() {
    keyed = false;
    follow = null;
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape") {
      escape(event);
      return;
    }
    const action = listKey(event, placeOf(event.target), peeking, showingResults ? "search" : "list");
    if (action.kind === "search") {
      // Always taken, so that the web view's own find bar never opens.
      event.preventDefault();
      openSearch();
      return;
    }
    if (body !== "list" && !showingResults) return;
    if (action.kind === "none") return;
    if (action.kind === "undo") {
      if (!undoBar) return;
      event.preventDefault();
      undo();
      return;
    }
    // Arrows and Space would otherwise scroll the list as well.
    event.preventDefault();
    const all = rows();
    const current = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-row]") : null;
    const at = current ? all.indexOf(current) : -1;
    switch (action.kind) {
      case "move":
        // Up from the first result goes back to the search field.
        if (showingResults && action.to === "previous" && at === 0) searchBox?.focusField(false);
        else focusRow(all[nextRow(at, all.length, action.to)]);
        break;
      case "complete":
        completeRow(all, at);
        break;
      case "open":
      case "close":
        openOrClose(all[at], action.kind);
        break;
      case "openInView": {
        const task = taskOf(all[at]);
        if (task) showInList(task.id);
        break;
      }
      case "pickDay":
        pickDay(all[at]);
        break;
      case "nudge":
        nudge(all[at], action.by);
        break;
      case "focus": {
        const task = taskOf(all[at]);
        if (task) toggleFocus(task);
        break;
      }
    }
  }

  /** Completes the task of a row and moves the keyboard on to the row after what leaves with it. */
  function completeRow(all: HTMLElement[], at: number) {
    const row = all[at];
    const task = taskOf(row);
    if (!row || !task || !isCompletable(task) || !rowActions(task.id).tick) return;
    const next = all[afterCompleting(all.map((each) => Number(each.dataset.depth ?? 0)), at)];
    row.dataset.leaving = "";
    complete(task, row);
    focusRow(next);
  }

  function openOrClose(row: HTMLElement | undefined, what: "open" | "close") {
    const task = taskOf(row);
    if (!row || !task) return;
    if (row.dataset.depth === "0") {
      // A task in the list opens and closes in place, and the keyboard stays on it.
      if (what === "open") detailsFor = task.id;
      else if (detailsFor === task.id) detailsFor = null;
    } else if (what === "close") {
      // On a subtask, left goes back up to the task it is shown under.
      focusRow(row.parentElement?.closest<HTMLElement>("[data-row]") ?? undefined);
    }
  }

  /** D: the row's reschedule buttons open, with the keyboard on the first. Esc closes them and comes back to the row. */
  function pickDay(row: HTMLElement | undefined) {
    const task = taskOf(row);
    if (!row || !task || row.dataset.depth !== "0" || !rowActions(task.id).edit) return;
    open = { id: task.id, what: "schedule" };
    void tick().then(() => row.querySelector<HTMLElement>("[data-keys='own'] button")?.focus());
  }

  /**
   * Alt+Down and Alt+Up: a day later (an overdue or undated task to today) or
   * a day earlier, never before today. Like D and a drag, not for a subtask
   * shown under an opened task.
   */
  function nudge(row: HTMLElement | undefined, by: 1 | -1) {
    const task = taskOf(row);
    if (!row || !task || row.dataset.depth !== "0") return;
    const day = nudgeDay(parseDue(task.due)?.day ?? null, today, by);
    if (day !== null) reschedule(task, day, true);
  }

  /** The task the keyboard is on, so that the next peek comes back to it. */
  function rememberRow(event: FocusEvent) {
    const row = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-row]") : null;
    if (row?.dataset.taskId) keyboardTask = row.dataset.taskId;
  }

  /**
   * Esc closes what is open first: the reschedule buttons here; the editor,
   * the add box, the search box, the timer menu, the view menu and the
   * question before moving overdue tasks in their own components, which say
   * they have dealt with the key. Then the search, then the list of what was
   * done today or an event. Once they have all had it, a peek ends with an
   * Esc nothing else wanted.
   */
  function escape(event: KeyboardEvent) {
    if (open?.what === "schedule") {
      event.preventDefault();
      const id = open.id;
      const fromPicker = activeTaskId() === id;
      open = null;
      if (fromPicker) void tick().then(() => focusRow(rows().find((each) => each.dataset.taskId === id)));
      return;
    }
    if (searching) {
      // The view menu has its own use for Esc and says so after this has run; the search stays then. Either way the peek does.
      setTimeout(() => {
        if (!event.defaultPrevented && searching) closeSearch();
      }, 0);
      return;
    }
    if (showDone && !event.defaultPrevented) {
      event.preventDefault();
      showDone = false;
      return;
    }
    if (showPending && !event.defaultPrevented) {
      // A question in the list itself took this Esc already (defaultPrevented).
      event.preventDefault();
      showPending = false;
      return;
    }
    if (eventOpen !== null && !event.defaultPrevented) {
      event.preventDefault();
      eventOpen = null;
      return;
    }
    if (!peeking) return;
    setTimeout(() => {
      if (!event.defaultPrevented && ui?.peeking) void endPeek();
    }, 0);
  }

  // A peek gives the widget the keyboard, and the list takes it: the task the
  // keyboard was last on, or the first. When the peek ends the list lets go,
  // so that a key meant for another window cannot complete a task in a
  // widget that is behind the windows again. A text field keeps it, and what
  // is typed in it.
  let wasPeeking = false;
  $effect(() => {
    const now = peeking;
    if (now === wasPeeking) return;
    wasPeeking = now;
    const active = document.activeElement;
    const typing = active instanceof HTMLElement && active.matches("input, textarea");
    if (now && !typing) {
      void tick().then(() => {
        const all = rows();
        focusRow(all.find((row) => row.dataset.taskId === keyboardTask) ?? all[0]);
      });
    } else if (!now && !typing && active instanceof HTMLElement && active.closest("[data-row]")) {
      active.blur();
    }
  });

  /**
   * Moves a task to a day, or takes its date away (null): from a drag, the
   * keyboard, the reschedule buttons or the calendar. Its time of day, repeat
   * rule and time zone are kept. The Undo bar offers to put it back for a
   * while; a move made from the keyboard keeps the keyboard on the task.
   */
  function reschedule(task: Task, day: Day | null, fromKeyboard = keyed) {
    open = null;
    // A task still waiting to be added cannot be moved until it is sent (src/lib/pending.ts).
    if (!rowActions(task.id).edit) return;
    const edit = rescheduleEdit(task, day);
    if (!edit) return;
    const back = undoMoveEdit(task);
    // Undo sends the old date back; the keyboard follows the task if it is still on it.
    const serial = offerUndo(moveSummary(task, day, today), () => {
      if (keyed && hasKeyboard() && activeTaskId() === back.id) followMoved(back.id);
      updateTask(back).catch(sayFailure);
    });
    if (fromKeyboard && hasKeyboard()) followMoved(task.id);
    updateTask(edit).catch((reason) => {
      withdrawUndo(serial);
      say(messageOf(reason));
    });
  }

  /**
   * Moves every overdue task to today, once the user has confirmed it. Each
   * goes the way the Today button sends one task, so its time of day and its
   * repeat rule are kept. The ones that could not be moved are named, and
   * stay under Overdue.
   */
  async function moveOverdue(tasks: Task[]) {
    open = null;
    const edits = moveAllTo(tasks, today);
    if (edits.length === 0) return;
    try {
      const unchanged = await updateTasks(edits);
      if (unchanged.length > 0) say(moveFailure(unchanged, edits.length), true);
    } catch (reason) {
      say(messageOf(reason), true);
    }
  }

  // Changing calendar events. Only the backend changes them, and only an
  // `editable` one; the page shows a change once Google has taken it, as the
  // backend then sends the events anew. Undo sends the old name, start and end
  // back. A delete is held back for the Undo time, the event hidden meanwhile.

  /**
   * Sends a change to `event`, made in its details or by a drag. Once Google
   * has taken it, the Undo bar says `text` and offers to put the event back as
   * it was. Rejects with the backend's sentence; nothing is offered then.
   */
  async function changeCalendarEvent(event: CalendarEvent, edit: EventEdit, text = eventChangeSummary(event, edit)): Promise<void> {
    try {
      await changeEvent(event.key, edit);
    } catch (reason) {
      throw messageOf(reason);
    }
    const back = undoEditOf(event, edit);
    offerUndo(text, () => {
      changeEvent(event.key, back).catch(sayFailure);
    });
  }

  /** An event dropped on a day starts on it, at the same local time and for as long as before. On that day already, nothing is sent. */
  function moveEventTo(event: CalendarEvent, day: Day) {
    const edit = moveToDay(event, day, localZone());
    if (!edit) return;
    changeCalendarEvent(event, edit, eventMoveSummary(event, day, today)).catch(sayFailure);
  }

  /**
   * Delete in an event's details. The event is hidden at once and the Undo bar
   * offers it back; only when the Undo time is over is the delete sent, so a
   * widget closed before then deletes nothing. If Google refuses it, the event
   * shows again and the widget says why.
   */
  function deleteCalendarEvent(event: CalendarEvent) {
    const key = event.key;
    let serial = 0;
    const deferred = deletes.defer(key, () => {
      // Its time is over: the bar has nothing left to take back. Once it is
      // deleted, the backend sends the events without it, which takes it off
      // the hidden ones (the effect above).
      withdrawUndo(serial);
      deleteEvent(key).catch((reason) => {
        hiddenEvents = withoutKey(hiddenEvents, key);
        say(messageOf(reason));
      });
    });
    if (!deferred) return;
    if (eventOpen === key) eventOpen = null;
    hiddenEvents = withKey(hiddenEvents, key);
    serial = offerUndo(eventDeleteSummary(event), () => {
      if (deletes.cancel(key)) hiddenEvents = withoutKey(hiddenEvents, key);
    });
  }

  /** The event the widget shows by `key`, if it does. */
  const shownEvent = (key: string | null | undefined) => (key ? shownEvents.find((each) => each.key === key) : undefined);

  // Dragging a task or an event to another day (see drag.ts). While it
  // lasts, the list shows where it can go; a drop moves a task the way the
  // reschedule buttons do, and an event to start on that day (an event
  // cannot lose its date, so No date takes none). An event is known by
  // `eventDragId` of its key, which no task's id can be.
  $effect(() => {
    const element = list;
    if (!element) return;
    return attachDrag(element, {
      pick: (row, kind) => {
        if (kind === "event") {
          const event = shownEvent(row.dataset.eventKey);
          return event?.editable ? eventDragId(event.key) : null;
        }
        const id = taskOf(row)?.id ?? null;
        return id !== null && rowActions(id).edit ? id : null;
      },
      begin: (id, x, y) => {
        const eventKey = draggedEventKey(id);
        if (eventKey !== null) {
          dragging = { id, name: shownEvent(eventKey)?.title ?? "" };
        } else {
          const task = data.tasks.find((each) => each.id === id);
          dragging = { id, name: task ? plainText(task.content) : "" };
        }
        dropHover = null;
        ghostAt = { x, y };
      },
      move: (x, y, target) => {
        ghostAt = { x, y };
        if (target?.day !== dropHover?.day || target?.strip !== dropHover?.strip) dropHover = target;
      },
      drop: (id, target) => {
        const eventKey = draggedEventKey(id);
        if (eventKey !== null) {
          const day = eventDropDay(target);
          const event = shownEvent(eventKey);
          if (day !== undefined && event?.editable) moveEventTo(event, day);
          return;
        }
        const day = dropDayOf(target);
        const task = data.tasks.find((each) => each.id === id);
        if (day !== undefined && task) reschedule(task, day, false);
      },
      end: () => {
        dragging = null;
        dropHover = null;
      },
    });
  });

  async function add(text: string, due: DueInput | null, chosen: string | null, extra?: AddExtra): Promise<string> {
    // It goes to the source the box is set for (`addTo`): the default source, or the one picked in multi mode.
    const target = addTo;
    // Todoist reads the text and ignores both; a source that does not read it takes the date, and the list chosen in the add box (Google Tasks) or else the project being viewed.
    // In multi mode the viewed project is taken only when it is the target's own.
    const added = await addTask(text, due, chosen ?? addProjectId(view, target.caps, multi ? target.projects : undefined), extra, target.kind);
    // The service could not be reached: the add is kept and sent later.
    if (added && isPendingId(added.id)) return queuedAddMessage(target.name);
    return addedSummary(added, data, new Date(), target.kind);
  }

  /** The add box in Event mode. Resolves to what the box says it added; rejects with the backend's sentence, which the form shows. No Undo, as for a task. */
  async function addCalendarEvent(event: NewEvent): Promise<string> {
    try {
      return eventAddedSummary(await addEvent(event), today);
    } catch (reason) {
      throw messageOf(reason);
    }
  }

  function fold() {
    adding = false;
    open = null;
    endSearch();
    void setCompact(true);
    // Folding it is done looking: a peek ends, and the widget goes back folded.
    if (peeking) void endPeek();
  }

  /** A click anywhere on the folded widget opens it. While it is unlocked the bar is for dragging, and the button does it. */
  function unfoldFromBar(event: MouseEvent) {
    if (!locked || (event.target as HTMLElement).closest("button")) return;
    void setCompact(false);
  }

  function expand(task: Task, what: "none" | "schedule" | "edit") {
    open = what === "none" ? null : { id: task.id, what };
  }

  function beginDrag(event: MouseEvent) {
    if (locked || event.button !== 0) return;
    if ((event.target as HTMLElement).closest("button, input, [role='menu']")) return;
    void getCurrentWindow().startDragging();
  }

  // Clicking anywhere on the widget asks for fresh data, at most every ten seconds.
  let lastClickRefresh = 0;
  function refreshOnPress() {
    if (!connected || Date.now() - lastClickRefresh < 10_000) return;
    lastClickRefresh = Date.now();
    void refresh();
  }

  function refreshNow() {
    lastClickRefresh = Date.now();
    void refresh();
  }
</script>

<svelte:window oncontextmenu={(event) => event.preventDefault()} onkeydown={onKey} onkeydowncapture={noteKey} onpointerdowncapture={notePointer} />

<!-- A task row, as a view lists it, or as a search result with what was found in it. Each task goes by its own source's rules. -->
{#snippet taskRow(row: Row, found: SearchRow | null)}
  {@const rowCaps = capabilitiesFor(ui, row.task.source)}
  <TaskRow
    {row}
    {found}
    {today}
    weekStart={ui?.firstWeekday ?? 1}
    projects={data.projects}
    caps={rowCaps}
    sourceName={sourceNameFor(ui, row.task.source)}
    pending={markFor(data.pending, row.task.id, row.task.source)}
    expanded={open?.id === row.task.id ? open.what : "none"}
    details={detailsFor === row.task.id}
    subtasks={detailsFor === row.task.id ? rowCaps.subtasks ? subtaskRows(data, row.task.id, now, options) : [] : []}
    dragging={dragging?.id === row.task.id}
    focused={focusTask?.id === row.task.id}
    oncomplete={() => complete(row.task)}
    onexpand={(what) => expand(row.task, what)}
    onreschedule={(day) => reschedule(row.task, day)}
    onsave={updateTask}
    ontoggledetails={() => toggleDetails(row.task)}
    ontogglefocus={() => toggleFocus(row.task)}
    oncompletesubtask={(task) => complete(task)}
    onopenlink={openAddress}
    onopentask={() => openInSource(row.task)}
    onblocktime={eventCalendars.length > 0 ? () => blockTime(row.task) : undefined}
  />
{/snippet}

<!-- A calendar event in a day's list, Today's, Upcoming's or the Timeline's: opened, changed, deleted and dragged the same way in each. -->
{#snippet eventRow(event: EventRowModel)}
  <EventRow
    row={event}
    {today}
    open={eventOpen === event.key}
    ontoggle={() => (eventOpen = eventOpen === event.key ? null : event.key)}
    onopenlink={openAddress}
    readOnlyReason={readOnlyReason(event.event, ui?.google)}
    onchange={(edit) => changeCalendarEvent(event.event, edit)}
    ondelete={() => deleteCalendarEvent(event.event)}
    draggable={event.event.editable}
    dragging={draggingEvent === event.key}
  />
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<main
  class="card"
  class:compact
  class:unlocked={!locked}
  class:no-backdrop={ui?.backdrop === "none"}
  style:--glass-opacity={ui ? ui.glassOpacity / 100 : null}
  style:--text-scale={ui ? ui.textSize / 100 : null}
  onpointerdown={refreshOnPress}
>
  {#if compact}
    <!-- The button opens the widget from the keyboard; the click on the bar is the same thing for the mouse. -->
    <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
    <header class="bar" class:focusing={barFocus || barUndo} onmousedown={beginDrag} onclick={unfoldFromBar}>
      {#if barUndo && undoBar}
        <!-- What can still be taken back, in place of the focus task's name. -->
        <span class="bar-name" title={undoBar.text}>{undoBar.text}</span>
        <button class="toast-button" type="button" onclick={undo}>Undo</button>
      {:else if barFocus}
        {#if focusTask}
          <Tick level={shownLevel(priorityLevel(focusTask), focusCaps)} label={focusName} completable={isCompletable(focusTask)} oncomplete={() => focusTask && complete(focusTask)} />
        {/if}
        <span class="bar-name" class:plain={!focusTask} title={focusName}>{focusName}</span>
      {:else}
        <h1>{connected ? title : "Tickpane"}</h1>
      {/if}
      {#if barFocus && timerState}
        <span class="bar-timer" class:paused={!timerRunning} role="timer">{timerLabel(timerState, clockNow)}</span>
      {/if}
      <p class="bar-count" class:warn={summary.warn} aria-live="polite">
        {summary.text}{#if summary.overdue > 0}<span class="bar-overdue">&nbsp;· {summary.overdue} overdue</span>{/if}{#if doneCount}<span class="bar-done">&nbsp;· {doneCount} done</span>{/if}{#if pendingCount}<span class="bar-pending">&nbsp;· {pendingCount} waiting</span>{/if}
      </p>
      {#if foldedAlert}<span class="status-dot warn" role="img" aria-label={foldedAlert} title={foldedAlert}></span>{/if}
      <button class="icon-button" type="button" title="Show the list" aria-label="Show the list" aria-expanded="false" onclick={() => void setCompact(false)}>
        <svg width="14" height="14" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M2.5 4.5 6 8l3.5-3.5" />
        </svg>
      </button>
    </header>
  {:else}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="header" onmousedown={beginDrag}>
    <div class="titles">
      {#if connected}
        <ViewSwitcher {view} {title} projects={data.projects} {options} filters={data.filters} showProjects={caps.projects} showFilters={caps.filters} filtersTitle={filtersHeading(ui)} onselect={chooseView} />
      {:else}
        <h1>Tickpane</h1>
      {/if}
      <p class="subtitle">{subtitle}</p>
    </div>

    <div class="actions">
      {#if connected}
        <button
          class="icon-button"
          class:active={searching}
          type="button"
          title="Search tasks (Ctrl+F)"
          aria-label="Search tasks"
          aria-expanded={searching}
          disabled={!canSearch && !searching}
          onclick={toggleSearch}
        >
          <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true">
            <circle cx="7" cy="7" r="4.4" />
            <path d="M10.3 10.3 13.5 13.5" />
          </svg>
        </button>
        <button class="icon-button" class:active={adding} type="button" title="Add a task" aria-label="Add a task" aria-expanded={adding} onclick={toggleAdding}>
          <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true">
            <path d="M8 3.2v9.6M3.2 8h9.6" />
          </svg>
        </button>
        <button class="icon-button" type="button" title="Refresh" aria-label="Refresh" onclick={refreshNow}>
          <svg class:spinning={status?.phase === "syncing"} width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M13.2 8a5.2 5.2 0 1 1-1.6-3.75" />
            <path d="M13.3 2.6v2.9h-2.9" />
          </svg>
        </button>
      {/if}
      <button
        class="icon-button"
        class:active={!locked}
        type="button"
        title={locked ? "Unlock to move and resize" : "Lock position"}
        aria-label={locked ? "Unlock to move and resize" : "Lock position"}
        aria-pressed={!locked}
        onclick={() => ui && void setLocked(!ui.locked)}
      >
        <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="3.5" y="7.5" width="9" height="6" rx="1.5" />
          {#if locked}
            <path d="M5.5 7.5V5.2a2.5 2.5 0 0 1 5 0v2.3" />
          {:else}
            <path d="M5.5 7.5V5.2a2.5 2.5 0 0 1 4.85-.85" />
          {/if}
        </svg>
      </button>
      <button class="icon-button" type="button" title="Fold away: show only the title and a task count" aria-label="Fold away" aria-expanded="true" onclick={fold}>
        <svg width="14" height="14" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M2.5 7.5 6 4l3.5 3.5" />
        </svg>
      </button>
    </div>
  </header>

  {#if notices.length > 0}
    <!-- Multi mode only: a line for each shown source in trouble, the others' tasks showing as usual. -->
    <ul class="lane-notices" aria-label="Sources with a problem">
      {#each notices as each (each.source)}
        {@const name = sourceNameFor(ui, each.source)}
        <li class="lane-notice" title={noticeTitle(each)}>
          <span class="source-mark" style:background="var(--source-{each.source})" role="img" aria-label={name} title={name}></span>
          <span class="lane-notice-text">{each.text}</span>
          {#if each.settings}
            <button class="lane-notice-button" type="button" onclick={() => void openSettings()}>Settings</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if focusShown}
    <FocusCard
      task={focusTask}
      project={focusProject}
      caps={focusCaps}
      source={focusWhere !== null ? focusTask?.source : undefined}
      sourceName={sourceNameFor(ui, focusTask?.source)}
      where={focusWhere}
      timer={timerState}
      now={clockNow}
      presets={focus ? presetsFor(focus) : FOCUS_PRESETS}
      custom={{ work: focus?.workMinutes ?? 25, break: focus?.breakMinutes ?? 5 }}
      oncomplete={() => focusTask && complete(focusTask)}
      onopen={() => focusTask && showInList(focusTask.id)}
      onstop={stopFocusing}
      ontimer={timerAction}
    />
  {/if}

  {#if connected && adding}
    <AddBox
      bind:text={addText}
      onadd={add}
      onclose={() => (adding = false)}
      plainDate={!addTo.caps.naturalLanguageAdd}
      timesOfDay={addTo.caps.timesOfDay}
      chooseProject={addTo.caps.chooseProjectOnAdd}
      projects={addTo.projects}
      viewedProject={addTo.viewedProject}
      listHeading={multi ? addTo.name : null}
      {today}
      weekStart={ui?.firstWeekday ?? 1}
      title={addTo.title}
      placeholder={addTo.placeholder}
      reading={addTo.parses ? { caps: addTo.caps, kind: addTo.kind, name: addTo.name } : null}
      {targets}
      target={addTo.kind}
      ontarget={(kind) => (pickedTarget = kind)}
      {eventCalendars}
      onaddevent={addCalendarEvent}
      {eventDraft}
      bind:mode={addMode}
    />
  {:else if connected && searching}
    <SearchBox
      bind:this={searchBox}
      bind:query
      status={searchLine}
      title={searchTitle(fallback, searchFields)}
      onclose={closeSearch}
      ondown={() => focusRow(rows()[0])}
      onenter={() => results.rows[0] && showInList(results.rows[0].task.id)}
    />
  {/if}

  <section class="body" aria-live="polite" bind:this={list} onfocusin={rememberRow}>
    {#if dragging}
      <DropStrip days={stripDays(today)} hover={dropHover} name={dragging.name} />
    {/if}
    {#if showPending && connected}
      <PendingList rows={pendingListRows} {multi} ondiscard={discard} onclose={() => (showPending = false)} />
    {:else if showingResults}
      {#if results.rows.length > 0}
        <ul class="rows results" aria-label="Search results">
          {#each results.rows as row (`${row.task.source ?? ""}|${row.task.id}`)}
            {@render taskRow(row, row)}
          {/each}
        </ul>
      {/if}
    {:else if showDone && connected && caps.completedToday}
      <DoneToday
        rows={doneToday}
        projects={data.projects}
        note={doneText}
        nameOf={(kind) => sourceNameFor(ui, kind)}
        {options}
        week={doneDays}
        streak={doneRun}
        {history}
        {today}
        {shown}
        onrestore={restore}
        onclose={() => (showDone = false)}
      />
    {:else if body === "connect"}
      {#if ui && chooserShown}
        <SourceChooser {ui} onpick={() => (pickedAccount = true)} />
      {:else}
        <ConnectPanel invalid={status?.auth === "invalid"} kind={lead} others={switchOptions(ui?.sources ?? [], lead)} pending={status?.pending ?? 0} onback={ui?.chooseSource && pickedAccount ? () => (pickedAccount = false) : undefined} />
      {/if}
    {:else if body === "list" && view.kind === "day"}
      <!-- The Timeline: Today's tasks and events laid out by time, each task in the same row as everywhere. -->
      <Timeline
        {model}
        events={shownEvents}
        {today}
        {now}
        timesOfDay={caps.timesOfDay}
        {taskRow}
        {eventOpen}
        ontoggleevent={(key) => (eventOpen = eventOpen === key ? null : key)}
        onopenlink={openAddress}
        onmoveoverdue={moveOverdue}
        readOnlyReasonOf={(event) => readOnlyReason(event, ui?.google)}
        onchangeevent={changeCalendarEvent}
        ondeleteevent={deleteCalendarEvent}
        {draggingEvent}
      />
    {:else if body === "list"}
      {#each model.groups as group (group.id)}
        <!-- While a task is dragged, a day's heading takes it (No date's takes its date away); an event, only a day's. -->
        {@const target = dragging && group.dropDay !== null && !(draggingEvent !== null && group.dropDay === "none") ? group.dropDay : null}
        {#if group.heading}
          <!-- Multi mode's All projects: the source whose groups follow. A heading only: no rows, no fold, no drop. -->
          <h2 class="source-head">
            <span class="source-mark" style:background="var(--source-{group.heading})" aria-hidden="true"></span>
            <span class="group-title">{group.title}</span>
          </h2>
        {:else}
        <section class="group" class:overdue={group.tone === "overdue"} class:muted={group.tone === "muted"}>
          {#if group.title !== null}
            {#if group.collapsible}
              <button
                class="group-head"
                class:drop-target={target !== null}
                class:drop-hover={isDropHover(dropHover, target, false)}
                class:roomy={target !== null && group.count === 0 && group.events.length === 0}
                data-drop-day={target ?? undefined}
                type="button"
                aria-expanded={!group.collapsed}
                style:padding-left={target !== null ? null : `${group.depth * 12}px`}
                onclick={() => void setGroupCollapsed(group.id, !group.collapsed)}
              >
                <svg class="fold" class:folded={group.collapsed} width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M2.5 4.5 6 8l3.5-3.5" />
                </svg>
                {#if group.color}<span class="dot" style:background={group.color}></span>{/if}
                <span class="group-title">{group.title}</span>
                <span class="count">{group.count}</span>
              </button>
            {:else}
              <h2
                class="group-head"
                class:with-action={group.id === OVERDUE_GROUP}
                class:drop-target={target !== null}
                class:drop-hover={isDropHover(dropHover, target, false)}
                class:roomy={target !== null && group.count === 0 && group.events.length === 0}
                data-drop-day={target ?? undefined}
              >
                <span class="group-title">{group.title}</span>
                <!-- A day that only has events has no tasks to count. -->
                <span class="count">{group.count > 0 || group.events.length === 0 ? group.count : ""}</span>
                {#if group.id === OVERDUE_GROUP}
                  <MoveOverdue count={group.count} onmove={() => moveOverdue(group.rows.map((each) => each.task))} />
                {/if}
              </h2>
            {/if}
          {/if}
          {#if group.events.length > 0}
            <!-- Calendar events, above the tasks of the day: reached with Tab, never counted. -->
            <ul class="rows events">
              {#each group.events as event (event.key)}
                {@render eventRow(event)}
              {/each}
            </ul>
          {/if}
          {#if !group.collapsed && group.rows.length > 0}
            <ul class="rows">
              {#each group.rows as row (`${row.task.source ?? ""}|${row.task.id}`)}
                {@render taskRow(row, null)}
              {/each}
            </ul>
          {/if}
        </section>
        {/if}
      {/each}
      {#if model.total === 0 && hasEvents && view.kind === "today"}
        <p class="events-only">{model.emptyMessage}</p>
      {/if}
    {:else}
      <div class="notice" class:pulse={body === "loading" || body === "filter-loading" || body === "starting"}>
        {#if body === "empty"}
          <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="12" cy="12" r="8.5" />
            <path d="M8.4 12.3l2.4 2.4 4.8-5.2" />
          </svg>
          <p class="notice-title">{model.emptyMessage}</p>
        {:else if body === "setup"}
          <p class="notice-title">{sourceName} needs setting up</p>
          <p class="notice-text">{status?.setup}</p>
          <button class="text-button" type="button" onclick={() => void openSettings()}>Open settings</button>
        {:else if body === "unreachable"}
          <p class="notice-title">Can't load your tasks yet</p>
          <p class="notice-text">{status?.error ?? `${sourceName} could not be reached.`}</p>
          <button class="text-button" type="button" onclick={refreshNow}>Try again</button>
        {:else if body === "filter-error"}
          <p class="notice-title">This filter could not be run</p>
          <p class="notice-text">{filterAnswer?.error ?? `${sourceNameFor(ui, filterAnswer?.source ?? lead)} did not accept the query.`}</p>
        {:else if body === "filter-loading"}
          <p class="notice-title">Running filter…</p>
        {:else if body === "loading"}
          <p class="notice-title">Loading your tasks…</p>
        {/if}
      </div>
    {/if}
  </section>

  {#if undoBar}
    <div class="toast" role="status">
      <span class="toast-text" title={undoBar.text}>{undoBar.text}</span>
      <button class="toast-button" type="button" onclick={undo}>Undo</button>
      {#key undoBar.key}
        <span class="countdown" style:--countdown-length={undoBar.length}></span>
      {/key}
    </div>
  {/if}
  {#if notice}
    <div class="toast problem" role="alert">
      <span class="toast-text">{notice}</span>
      <button class="toast-button quiet" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => (notice = null)}>
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
          <path d="M3 3l6 6M9 3l-6 6" />
        </svg>
      </button>
    </div>
  {/if}
  {#if ui?.settingsProblem}
    <!-- Stays until it is dismissed: it says where the user's own settings file went. -->
    <div class="toast problem settings-problem" role="alert">
      <span class="toast-text">{ui.settingsProblem}</span>
      <button class="toast-button quiet" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => void dismissSettingsProblem()}>
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
          <path d="M3 3l6 6M9 3l-6 6" />
        </svg>
      </button>
    </div>
  {/if}

  {#if ui?.skinNotice}
    <!-- Stays until it is dismissed: it says why the chosen skin is not in use. -->
    <div class="toast problem settings-problem" role="alert">
      <span class="toast-text">{ui.skinNotice}</span>
      <button class="toast-button quiet" type="button" aria-label="Dismiss" title="Dismiss" onclick={() => void dismissSkinNotice()}>
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
          <path d="M3 3l6 6M9 3l-6 6" />
        </svg>
      </button>
    </div>
  {/if}

  <footer class="footer">
    <span class="status-dot {statusLine.tone}"></span>
    <span class="status" title={peeking ? PEEK_KEYS : (status?.error ?? undefined)}>{statusLine.text}</span>
    {#if hotkeyProblem}<span class="hotkey-problem" title={hotkeyProblem.detail}>{hotkeyProblem.label}</span>{/if}
    <!-- During a peek the keys need the room. -->
    {#if calendarNote && !peeking}<span class="calendar-note" title={calendarNote}>{calendarNote}</span>{/if}
    {#if pendingText}
      <button
        class="pending-button"
        class:active={showPending}
        type="button"
        aria-expanded={showPending}
        title={showPending ? "Back to the tasks" : multi ? "Changes the sources have not been told about yet" : `Changes ${sourceName} has not been told about yet`}
        onclick={togglePending}
      >
        {pendingText}
      </button>
    {/if}
    {#if doneCount}
      <button class="done-button" class:active={showDone} type="button" aria-expanded={showDone} title={showDone ? "Back to the tasks" : "What was completed today"} onclick={toggleDone}>
        {doneLabel(doneCount)}
      </button>
    {:else if weekButton}
      <!-- Nothing done yet today, but the week has some: the same list, with the week over it. -->
      <button class="done-button" class:active={showDone} type="button" aria-expanded={showDone} title={showDone ? "Back to the tasks" : "What was completed in the last seven days"} onclick={toggleDone}>
        Done this week
      </button>
    {/if}
    <!-- During a peek the keys need the room. -->
    {#if ui && !peeking}<span class="version">v{ui.version}</span>{/if}
    <button class="footer-button" type="button" title="Settings" aria-label="Settings" onclick={() => void openSettings()}>
      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="8" cy="8" r="2.1" />
        <path d="M8 1.8v1.7M8 12.5v1.7M1.8 8h1.7M12.5 8h1.7M3.6 3.6l1.2 1.2M11.2 11.2l1.2 1.2M12.4 3.6l-1.2 1.2M4.8 11.2l-1.2 1.2" />
      </svg>
    </button>
  </footer>

  {#if dragging}
    <!-- The name of the task or the event follows the pointer while it is dragged. -->
    <div class="ghost" aria-hidden="true" style:transform="translate({ghostAt.x + 14}px, {ghostAt.y + 10}px)">{dragging.name}</div>
  {/if}
  {/if}
</main>

<style>
  .card {
    display: flex;
    flex-direction: column;
    height: 100%;
    border-radius: var(--radius-window);
    /* A faint sheen at the top edge; the acrylic backdrop supplies the body colour. */
    background: linear-gradient(180deg, var(--sheen) 0, transparent 140px);
    box-shadow: inset 0 0 0 1px var(--hairline);
    transition: box-shadow 160ms ease;
  }

  /* No blur available: carry the darkness ourselves so text stays readable.
     How much follows the opacity setting, squeezed towards solid because text
     needs more darkness with nothing blurred behind it: the normal 0.6 gives
     the 0.86 this has always been, and 1 gives 1. */
  .card.no-backdrop {
    background-color: rgba(var(--solid), calc(1 - (1 - var(--glass-opacity)) * 0.35));
  }

  /* Folded: one line with the title, how much there is to do, and the way back. */
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 100%;
    padding: 0 9px 0 var(--window-padding);
  }

  .bar h1 {
    flex: none;
    max-width: 55%;
    overflow: hidden;
    font-size: var(--text-size-heading);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar-count {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: var(--text-size-small);
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar-count.warn {
    color: var(--warn);
  }

  .bar-overdue {
    color: var(--overdue);
  }

  .bar-done {
    color: var(--text-3);
  }
  .bar-pending {
    color: var(--pending-count);
  }

  /* With a focus task or a timer, the bar shows them in place of the view's title: the name gives way first. */
  .bar-name {
    flex: 0 1000 auto;
    min-width: 2em;
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar-name.plain {
    color: var(--text-2);
  }

  .bar-timer {
    flex: none;
    font-size: var(--text-size-small);
    font-variant-numeric: tabular-nums;
    color: var(--focus-task-accent);
  }

  .bar-timer.paused {
    color: var(--text-2);
  }

  .bar.focusing {
    gap: 8px;
  }

  .bar.focusing .bar-count {
    flex: 1 1 auto;
  }

  .unlocked .bar {
    cursor: grab;
  }

  .unlocked .bar:active {
    cursor: grabbing;
  }

  .card.unlocked {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 70%, transparent);
  }

  .header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 16px 12px 10px var(--window-padding);
  }

  .unlocked .header {
    cursor: grab;
  }

  .unlocked .header:active {
    cursor: grabbing;
  }

  .titles {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    min-width: 0;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--text-size-title);
    font-weight: 600;
    line-height: 1.25;
  }

  .subtitle {
    max-width: 100%;
    margin: 2px 0 0;
    overflow: hidden;
    font-size: var(--text-size-small);
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    display: flex;
    flex: none;
    gap: 2px;
  }

  .icon-button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .icon-button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .icon-button:active {
    background: var(--fill-active);
  }

  .icon-button.active {
    color: var(--accent);
  }

  .icon-button:disabled {
    opacity: 0.4;
    pointer-events: none;
  }

  .icon-button:focus-visible,
  .group-head:focus-visible,
  .text-button:focus-visible,
  .footer-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .spinning {
    animation: spin 900ms linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 2px var(--window-padding) 8px;
    overflow-y: auto;
    scrollbar-gutter: stable;
  }

  .group + .group {
    margin-top: 10px;
  }

  .group-head {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    margin: 0 0 2px;
    padding: 4px 0;
    border: 0;
    border-bottom: 1px solid var(--hairline);
    border-radius: 0;
    background: transparent;
    font-size: var(--text-size-small);
    font-weight: 600;
    color: var(--text-2);
    text-align: left;
    cursor: default;
  }

  button.group-head:hover {
    color: var(--text);
  }

  .overdue > .group-head {
    color: var(--overdue);
  }

  /* While a task is dragged: a heading it can be dropped on, and the one under the pointer. */
  .group-head.drop-target {
    margin: 0 -6px 4px;
    padding-right: 6px;
    padding-left: 6px;
    border-bottom-color: transparent;
    border-radius: var(--radius-control);
    background: var(--drop-surface);
    outline: 1px dashed var(--drop-edge);
    outline-offset: -1px;
  }

  .group-head.drop-hover {
    background: var(--drop-hover);
  }

  /* An empty day, listed only while a task is dragged, is big enough to hit. */
  .group-head.roomy {
    min-height: var(--drop-empty-height);
  }

  /* A heading with a control at its end: on a narrow widget the control goes to a line of its own. */
  .group-head.with-action {
    flex-wrap: wrap;
    row-gap: 2px;
  }

  .with-action .group-title {
    flex: none;
  }

  .with-action .count {
    flex: 1;
  }

  .group-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .count {
    flex: none;
    font-weight: 400;
    color: var(--text-3);
  }

  .fold {
    flex: none;
    transition: transform 140ms ease;
  }

  .fold.folded {
    transform: rotate(-90deg);
  }

  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  /* Several sources shown: the dot that marks a source, the heading over a
     source's groups in All projects, and the one-line notices under the
     header for a source in trouble. */
  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  .source-head {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: var(--source-heading-gap) 0 4px;
    font-size: var(--text-size-small);
    font-weight: 600;
    color: var(--text);
  }

  .source-head:first-child {
    margin-top: 0;
  }

  .lane-notices {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: var(--lane-notice-gap);
    margin: var(--lane-notice-margin);
    padding: 0;
    list-style: none;
  }

  .lane-notice {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
    padding: var(--lane-notice-padding);
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--warn) 45%, transparent);
    font-size: var(--text-size-smaller);
    color: var(--warn);
  }

  .lane-notice-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lane-notice-button {
    flex: none;
    padding: 0 6px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-size: inherit;
    font-weight: 600;
    color: var(--accent);
    cursor: default;
  }

  .lane-notice-button:hover {
    background: var(--fill-hover);
  }

  .lane-notice-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: var(--row-gap);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .muted .rows {
    color: var(--text-2);
  }

  /* Calendar events sit above the day's tasks, a little apart from them. */
  .rows.events {
    margin-bottom: 4px;
  }

  /* Said small, under events that stand in for an empty list of tasks. */
  .events-only {
    margin: 6px 0 0;
    font-size: var(--text-size-small);
    color: var(--text-3);
  }

  .notice {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 34px 8px 8px;
    color: var(--text-2);
    text-align: center;
  }

  .notice svg {
    margin-bottom: 6px;
    color: var(--text-3);
  }

  .notice-title {
    margin: 0;
    font-size: calc(var(--text-size) + 1px);
    font-weight: 600;
    color: var(--text);
  }

  .notice-text {
    margin: 0;
    font-size: var(--text-size-small);
  }

  .pulse .notice-title {
    font-weight: 400;
    color: var(--text-2);
    animation: pulse 1.6s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.45;
    }
  }

  .text-button {
    margin-top: 8px;
    padding: 5px 12px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    cursor: default;
  }

  .text-button:hover {
    background: var(--fill-active);
  }

  /* The Undo bar and the error notice sit between the list and the footer. */
  .toast {
    position: relative;
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    margin: 4px 12px 0;
    padding: 5px 6px 6px 12px;
    overflow: hidden;
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    box-shadow: inset 0 0 0 1px var(--hairline);
    font-size: var(--text-size-small);
  }

  .toast-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .toast.problem {
    align-items: flex-start;
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--overdue) 45%, transparent);
  }

  .problem .toast-text {
    padding: 2px 0;
    color: var(--overdue);
    white-space: normal;
  }

  .toast-button {
    flex: none;
    padding: 2px 9px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-weight: 600;
    color: var(--accent);
    cursor: default;
  }

  .toast-button:hover {
    background: var(--fill-hover);
  }

  .toast-button.quiet {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    color: var(--text-2);
  }

  .toast-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  /* Runs out as the time to undo does: for a completion 5 s, kept in step with
     UNDO_WINDOW in src-tauri/src/sync/actions.rs; for a move the page sets
     --countdown-length from MOVE_UNDO_MS in src/lib/moves.ts. */
  .countdown {
    position: absolute;
    bottom: 0;
    left: 0;
    width: 100%;
    height: 2px;
    background: var(--accent);
    opacity: 0.75;
    transform-origin: left;
    animation: countdown var(--countdown-length, 5s) linear forwards;
  }

  @keyframes countdown {
    to {
      transform: scaleX(0);
    }
  }

  .footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 9px var(--window-padding) 12px;
    font-size: var(--text-size-smaller);
    color: var(--text-3);
  }

  .status-dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-3);
  }

  .status-dot.ok {
    background: var(--ok);
  }

  .status-dot.warn {
    background: var(--warn);
  }

  .status {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hotkey-problem {
    flex: none;
    color: var(--warn);
  }

  .calendar-note {
    flex: 0 1 auto;
    min-width: 0;
    max-width: var(--footer-note-max-width);
    overflow: hidden;
    color: var(--warn);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .version {
    flex: none;
  }

  .footer-button {
    display: grid;
    flex: none;
    place-items: center;
    width: 20px;
    height: 20px;
    margin: -4px -5px -4px -2px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-3);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .footer-button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  /* How many were completed today; it opens the list of them. */
  .done-button,
  .pending-button {
    flex: none;
    margin: -3px 0;
    padding: 2px 6px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-size: inherit;
    color: var(--text-3);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .done-button:hover,
  .pending-button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .done-button.active {
    color: var(--done-mark);
  }

  .pending-button.active {
    color: var(--pending-count);
  }

  .done-button:focus-visible,
  .pending-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  /* It names a file and a folder, which are worth copying. */
  .settings-problem .toast-text {
    overflow-wrap: anywhere;
    color: var(--warn);
    user-select: text;
    -webkit-user-select: text;
  }

  .toast.settings-problem {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--warn) 45%, transparent);
  }

  /* The name of the task being dragged, following the pointer. */
  .ghost {
    position: fixed;
    z-index: 10;
    top: 0;
    left: 0;
    max-width: var(--drag-ghost-max-width);
    padding: var(--drag-ghost-padding);
    overflow: hidden;
    border-radius: var(--radius-control);
    background: var(--drag-surface);
    box-shadow:
      0 0 0 1px var(--hairline-strong),
      0 4px 14px var(--shadow-strong);
    font-size: var(--text-size-small);
    text-overflow: ellipsis;
    white-space: nowrap;
    pointer-events: none;
  }

  :global(html.dragging-task),
  :global(html.dragging-task *) {
    cursor: grabbing !important;
  }

  @media (prefers-reduced-motion: reduce) {
    .spinning,
    .pulse .notice-title {
      animation: none;
    }

    .countdown {
      display: none;
    }
  }
</style>
