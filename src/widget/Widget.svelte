<script lang="ts">
  import { onMount, tick } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    addTask,
    completeTask,
    discardPending,
    dismissSettingsProblem,
    getPending,
    dismissSkinNotice,
    endPeek,
    getCalendarEvents,
    getData,
    getDoneToday,
    getUiState,
    onCalendarEvents,
    onDoneToday,
    onFilterResult,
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
    setDueCounts,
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
    type DoneToday as DoneList,
    type FilterResult,
    type PendingItem,
    type SyncStatus,
    type UiState,
  } from "../lib/backend";
  import { dayOf, type Day } from "../lib/dates";
  import { doneLabel, doneNote, doneRows, type DoneRow } from "../lib/done";
  import { isPendingId, markFor, pendingLabel, pendingRows, queuedAddMessage, rowActions, type PendingRow } from "../lib/pending";
  import { reminderSchedule } from "../lib/reminders";
  import { moveAllTo, rescheduleEdit } from "../lib/edits";
  import { hotkeyWarning } from "../lib/hotkeys";
  import { afterCompleting, listKey, nextRow, type KeyPlace } from "../lib/keys";
  import { addProjectId, addPlaceholder, addTitle, capabilitiesOf, readsAddText, effectiveView, sourceNameOf, switchOptions, viewedProjectId, viewOptions } from "../lib/source";
  import { EMPTY_DATA, isCompletable, isNewerData, type DueInput, type Task, type TaskData } from "../lib/todoist";
  import {
    addedSummary,
    buildView,
    closeFailure,
    countLabel,
    dueCounts,
    moveFailure,
    OVERDUE_GROUP,
    overdueCount,
    subtaskRows,
    undoSummary,
    viewTitle,
    type View,
  } from "../lib/views";
  import AddBox from "./AddBox.svelte";
  import ConnectPanel from "./ConnectPanel.svelte";
  import DoneToday from "./DoneToday.svelte";
  import EventRow from "./EventRow.svelte";
  import MoveOverdue from "./MoveOverdue.svelte";
  import PendingList from "./PendingList.svelte";
  import TaskRow from "./TaskRow.svelte";
  import ViewSwitcher from "./ViewSwitcher.svelte";

  let ui = $state<UiState | null>(null);
  let status = $state<SyncStatus | null>(null);
  // Replaced wholesale on every update, so there is no need to track them deeply.
  let data = $state.raw<TaskData>(EMPTY_DATA);
  let filter = $state.raw<FilterResult | null>(null);
  /** What was completed lately, as the backend lists it; the page keeps today's. */
  let done = $state.raw<DoneList | null>(null);
  /** The list of what was completed today shows in place of the tasks. */
  let showDone = $state(false);
  /** The list of changes waiting to be sent shows in place of the tasks. */
  let showPending = $state(false);
  /** What the queue holds; read when the list opens and again whenever the queue changes while it is open. */
  let pendingItems = $state.raw<PendingItem[]>([]);
  let now = $state(new Date());
  /** Google Calendar events and how reading them goes; read-only, and never tasks. */
  let calendar = $state.raw<CalendarData | null>(null);
  /** The event that is opened, showing its details. One at a time. */
  let eventOpen = $state<string | null>(null);

  /** The add-task box is showing. */
  let adding = $state(false);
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

  /** What the footer says during a peek; the whole of it is in its tooltip. */
  const PEEK_HINT = "↑↓ Space → · Esc puts it back";
  const PEEK_KEYS =
    "Up and Down move between the tasks, Space or Enter completes one, Right opens it and Left closes it, Ctrl+Z undoes. " +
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
  /** What the source can do, and what it is called. Todoist's until the backend has said. */
  const caps = $derived(capabilitiesOf(ui?.source));
  const sourceName = $derived(sourceNameOf(ui?.source));
  const options = $derived(viewOptions(ui?.source));
  /** The page reads the typed text of a new task itself (the quick-add parser). */
  const parses = $derived(readsAddText(caps, ui?.parseAddText ?? true));
  const view = $derived<View>(effectiveView(ui?.view ?? { kind: "today" }, caps));
  const connected = $derived(status?.auth === "ok");
  const collapsed = $derived(new Set(ui?.collapsedGroups ?? []));
  const title = $derived(viewTitle(view, data, options));
  const today = $derived(dayOf(now));
  /** Set while a ticked task can still be brought back. */
  const undoText = $derived(undoSummary(data));
  /** Changes with each newly ticked task, which restarts the countdown line. */
  const undoKey = $derived(data.closing.filter((each) => each.undoable).at(-1)?.id ?? "");

  /** The filter answer on hand belongs to the filter being shown. */
  const filterAnswer = $derived(view.kind === "filter" && filter !== null && filter.query === view.query ? filter : null);
  const model = $derived(buildView(view, data, filterAnswer?.tasks ?? null, collapsed, now, options, calendar?.events ?? []));
  /** Events are showing in this view, whether or not there are tasks. */
  const hasEvents = $derived(model.groups.some((each) => each.events.length > 0));
  /** What the footer says about the calendar, only when the user has to know; the cached events stay shown. */
  const calendarNote = $derived.by(() => {
    if (calendar?.state === "signedOut") return "Google Calendar: sign in to Google again in Settings.";
    if (calendar?.state === "error") return calendar.message ?? "Google Calendar could not be read.";
    return null;
  });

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

  const dateLabel = $derived(
    now.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" }),
  );

  const subtitle = $derived.by(() => {
    if (body !== "list" && body !== "empty") return dateLabel;
    const count = `${model.total} ${model.total === 1 ? "task" : "tasks"}`;
    return view.kind === "today" ? `${dateLabel} · ${count}` : count;
  });

  const statusLine = $derived.by((): { tone: "ok" | "warn" | "idle"; text: string } => {
    if (peeking) return { tone: "ok", text: PEEK_HINT };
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

  /** Something the folded widget would otherwise keep to itself; shown as a dot with the text behind it. */
  const foldedAlert = $derived(notice ?? ui?.settingsProblem ?? ui?.skinNotice ?? (statusLine.tone === "warn" ? statusLine.text : null) ?? hotkeyProblem?.detail ?? null);

  /** Today's completions, the same today as the Today view's. */
  const doneToday = $derived(connected && caps.completedToday ? doneRows(done, now) : []);
  /** How many were completed today; null until the source has been asked, and for a source that has no such list. */
  const doneCount = $derived(connected && caps.completedToday && done?.ready ? doneToday.length : null);
  /** Where the list of completions comes from, when it is not simply the service's own. */
  const doneText = $derived(doneNote(done));

  /** How many changes wait to be sent; 0 for a backend that does not say. */
  const pendingCount = $derived(connected ? (status?.pending ?? 0) : 0);
  const pendingText = $derived(pendingLabel(pendingCount));
  const pendingListRows = $derived(pendingRows(pendingItems, sourceName));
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
  const scheduleTick = $derived(Math.floor(now.getTime() / 600_000));
  // Plain values, so that a change of the sync phase alone sends nothing, and
  // a sync that changed none of the list sends only its time.
  const scheduleLive = $derived(connected && (status?.hasSnapshot ?? false));
  const scheduleSynced = $derived(status?.syncedAt ?? null);
  let sentSchedule: string | undefined;
  $effect(() => {
    void scheduleTick;
    const entries = scheduleLive ? reminderSchedule(data, new Date(), options) : [];
    const key = JSON.stringify(entries);
    const changed = key !== sentSchedule;
    sentSchedule = key;
    void setReminderSchedule(changed ? entries : null, scheduleLive ? scheduleSynced : null);
  });

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then((stop) => (disposed ? stop() : stops.push(stop)));

    // What an event has brought before the first reading came back is newer
    // than that reading: the first sync can end while the page starts.
    const heard = { ui: false, status: false, data: false, filter: false };
    keep(onUiState((next) => ((heard.ui = true), (ui = next))));
    keep(onSyncStatus((next) => ((heard.status = true), (status = next))));
    // Never an older reading over a newer one (a large one can arrive late).
    keep(onTaskData((next) => ((heard.data = true), isNewerData(data, next) && (data = next))));
    keep(onFilterResult((next) => ((heard.filter = true), (filter = next))));
    keep(onDoneToday((next) => (done = next)));
    // The calendar has a reading of its own, so that a failure there never holds the widget back.
    let heardCalendar = false;
    keep(onCalendarEvents((next) => ((heardCalendar = true), (calendar = next))));
    getCalendarEvents()
      .then((initial) => {
        if (!heardCalendar) calendar = initial;
      })
      .catch((error) => console.error("could not read the calendar events", error));
    keep(onRevealTask((id) => revealTask(id)));
    // A ticked task that could not be completed is back in the list; say why.
    keep(onNotice((next) => say(closeFailure(next.tasks, next.reason))));

    Promise.all([getUiState(), getData(), getDoneToday()])
      .then(([initialUi, bundle, completions]) => {
        if (!heard.ui) ui = initialUi;
        if (!heard.status) status = bundle.status;
        if (!heard.data) data = bundle.data;
        if (!heard.filter) filter = bundle.filter;
        // Unless an update has already come in, which is newer.
        done ??= completions;
      })
      .catch((error) => console.error("could not read the widget state", error))
      .finally(() => widgetReady());

    // Keeps "today", overdue marks and the date line right as time passes.
    const clock = setInterval(() => (now = new Date()), 30_000);

    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      clearInterval(clock);
      clearTimeout(noticeTimer);
    };
  });

  /** Shows a problem for a while; one that has to be read, such as which tasks were not moved, until it is dismissed. */
  function say(text: string, untilDismissed = false) {
    notice = text;
    clearTimeout(noticeTimer);
    if (!untilDismissed) noticeTimer = setTimeout(() => (notice = null), NOTICE_MS);
  }

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  function chooseView(next: View) {
    open = null;
    detailsFor = null;
    eventOpen = null;
    showDone = false;
    showPending = false;
    void setView(next);
  }

  /** Opens the list of what was completed today in place of the tasks, or goes back. */
  function toggleDone() {
    showDone = !showDone;
    if (!showDone) return;
    showPending = false;
    open = null;
    adding = false;
    void refreshDoneToday();
  }

  /** Opens the list of changes waiting to be sent in place of the tasks, or goes back. */
  function togglePending() {
    showPending = !showPending;
    if (!showPending) return;
    showDone = false;
    open = null;
    adding = false;
  }

  async function discard(row: PendingRow): Promise<void> {
    try {
      await discardPending(row.id);
    } catch (reason) {
      say(messageOf(reason));
      throw reason;
    }
  }

  function restore(row: DoneRow) {
    restoreTask(row.key).catch((reason) => say(messageOf(reason)));
  }

  /** The task a reminder opened, for the keyboard to go to once its row is in the list. */
  let pendingFocus: string | null = null;

  /**
   * A reminder was clicked, and the widget is coming to the front: the task
   * opens, in a view that lists it. The view stays unless it does not list
   * the task; then Today, or failing that Upcoming, which list every task due
   * in the coming week.
   */
  function revealTask(id: string) {
    showDone = false;
    showPending = false;
    adding = false;
    open = null;
    const lists = (candidate: View) =>
      buildView(candidate, data, candidate.kind === "filter" ? (filterAnswer?.tasks ?? null) : null, collapsed, new Date(), options).groups.some(
        (group) => !group.collapsed && group.rows.some((row) => row.task.id === id),
      );
    if (!lists(view)) {
      const instead = ([{ kind: "today" }, { kind: "upcoming" }] as View[]).find(lists);
      if (instead) chooseView(instead);
    }
    detailsFor = id;
    keyboardTask = id;
    pendingFocus = id;
  }

  // Once the row of the task a reminder opened is in the list and the widget
  // has the keyboard, the keyboard goes to it.
  $effect(() => {
    void model;
    if (!peeking || pendingFocus === null) return;
    const id = pendingFocus;
    void tick().then(() => {
      const row = rows().find((each) => each.dataset.taskId === id);
      if (!row) return;
      pendingFocus = null;
      focusRow(row);
    });
  });

  // The backend hides the task at once and tells Todoist a few seconds later,
  // which is what makes Undo possible. `row` is the row the keyboard left it
  // from, which takes part in the list again if the task stays.
  function complete(task: Task, row?: HTMLElement) {
    if (open?.id === task.id) open = null;
    completeTask(task.id).catch((reason) => {
      if (row) delete row.dataset.leaving;
      say(messageOf(reason));
    });
  }

  function toggleDetails(task: Task) {
    detailsFor = detailsFor === task.id ? null : task.id;
  }

  function openInSource(task: Task) {
    openTask(task.id).catch((reason) => say(messageOf(reason)));
  }

  function openAddress(url: string) {
    openLink(url).catch((reason) => say(messageOf(reason)));
  }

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

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape") {
      escape(event);
      return;
    }
    if (body !== "list") return;
    const action = listKey(event, placeOf(event.target), peeking);
    if (action.kind === "none") return;
    if (action.kind === "undo") {
      if (!undoText) return;
      event.preventDefault();
      void undoComplete();
      return;
    }
    // Arrows and Space would otherwise scroll the list as well.
    event.preventDefault();
    const all = rows();
    const current = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-row]") : null;
    const at = current ? all.indexOf(current) : -1;
    if (action.kind === "move") {
      focusRow(all[nextRow(at, all.length, action.to)]);
    } else if (action.kind === "complete") {
      completeRow(all, at);
    } else {
      openOrClose(all[at], action.kind);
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

  /** The task the keyboard is on, so that the next peek comes back to it. */
  function rememberRow(event: FocusEvent) {
    const row = event.target instanceof Element ? event.target.closest<HTMLElement>("[data-row]") : null;
    if (row?.dataset.taskId) keyboardTask = row.dataset.taskId;
  }

  /**
   * Esc closes what is open first: the calendar here, the editor, the add
   * box, the view menu and the question before moving overdue tasks in their
   * own components, which say they have dealt with the key. Once they have
   * all had it, a peek ends with an Esc nothing else wanted.
   */
  function escape(event: KeyboardEvent) {
    if (open?.what === "schedule") {
      event.preventDefault();
      open = null;
      return;
    }
    if (showDone) {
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

  function reschedule(task: Task, day: Day | null) {
    open = null;
    const edit = rescheduleEdit(task, day);
    if (edit) updateTask(edit).catch((reason) => say(messageOf(reason)));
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

  async function add(text: string, due: DueInput | null, chosen: string | null, extra?: AddExtra): Promise<string> {
    // Todoist reads the text and ignores both; a source that does not read it takes the date, and the list chosen in the add box (Google Tasks) or else the project being viewed.
    const added = await addTask(text, due, chosen ?? addProjectId(view, caps), extra);
    // The service could not be reached: the add is kept and sent later.
    if (added && isPendingId(added.id)) return queuedAddMessage(sourceName);
    return addedSummary(added, data, new Date());
  }

  function fold() {
    adding = false;
    open = null;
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

<svelte:window oncontextmenu={(event) => event.preventDefault()} onkeydown={onKey} />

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
    <header class="bar" onmousedown={beginDrag} onclick={unfoldFromBar}>
      <h1>{connected ? title : "Tickpane"}</h1>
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
        <ViewSwitcher {view} {title} projects={data.projects} filters={data.filters} showProjects={caps.projects} showFilters={caps.filters} onselect={chooseView} />
      {:else}
        <h1>Tickpane</h1>
      {/if}
      <p class="subtitle">{subtitle}</p>
    </div>

    <div class="actions">
      {#if connected}
        <button class="icon-button" class:active={adding} type="button" title="Add a task" aria-label="Add a task" aria-expanded={adding} onclick={() => (adding = !adding)}>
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

  {#if connected && adding}
    <AddBox
      onadd={add}
      onclose={() => (adding = false)}
      plainDate={!caps.naturalLanguageAdd}
      timesOfDay={caps.timesOfDay}
      chooseProject={caps.chooseProjectOnAdd}
      projects={data.projects}
      viewedProject={viewedProjectId(view)}
      {today}
      weekStart={ui?.firstWeekday ?? 1}
      title={addTitle(caps, sourceName, parses)}
      placeholder={addPlaceholder(caps, parses)}
      reading={parses ? { caps, kind: ui?.source.kind ?? "todoist", name: sourceName } : null}
    />
  {/if}

  <section class="body" aria-live="polite" bind:this={list} onfocusin={rememberRow}>
    {#if showPending && connected}
      <PendingList rows={pendingListRows} {sourceName} ondiscard={discard} onclose={() => (showPending = false)} />
    {:else if showDone && connected && caps.completedToday}
      <DoneToday rows={doneToday} projects={data.projects} note={doneText} {sourceName} onrestore={restore} onclose={() => (showDone = false)} />
    {:else if body === "connect"}
      <ConnectPanel invalid={status?.auth === "invalid"} kind={ui?.source.kind ?? "todoist"} others={switchOptions(ui?.sources ?? [], ui?.source.kind ?? "todoist")} pending={status?.pending ?? 0} />
    {:else if body === "list"}
      {#each model.groups as group (group.id)}
        <section class="group" class:overdue={group.tone === "overdue"} class:muted={group.tone === "muted"}>
          {#if group.title !== null}
            {#if group.collapsible}
              <button
                class="group-head"
                type="button"
                aria-expanded={!group.collapsed}
                style:padding-left="{group.depth * 12}px"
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
              <h2 class="group-head" class:with-action={group.id === OVERDUE_GROUP}>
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
            <!-- Calendar events, above the tasks of the day: read-only, reached with Tab, never counted. -->
            <ul class="rows events">
              {#each group.events as event (event.key)}
                <EventRow
                  row={event}
                  {today}
                  open={eventOpen === event.key}
                  ontoggle={() => (eventOpen = eventOpen === event.key ? null : event.key)}
                  onopenlink={openAddress}
                />
              {/each}
            </ul>
          {/if}
          {#if !group.collapsed && group.rows.length > 0}
            <ul class="rows">
              {#each group.rows as row (row.task.id)}
                <TaskRow
                  {row}
                  {today}
                  weekStart={ui?.firstWeekday ?? 1}
                  projects={data.projects}
                  {caps}
                  {sourceName}
                  pending={markFor(data.pending, row.task.id)}
                  expanded={open?.id === row.task.id ? open.what : "none"}
                  details={detailsFor === row.task.id}
                  subtasks={detailsFor === row.task.id ? caps.subtasks ? subtaskRows(data, row.task.id, now, options) : [] : []}
                  oncomplete={() => complete(row.task)}
                  onexpand={(what) => expand(row.task, what)}
                  onreschedule={(day) => reschedule(row.task, day)}
                  onsave={updateTask}
                  ontoggledetails={() => toggleDetails(row.task)}
                  oncompletesubtask={(task) => complete(task)}
                  onopenlink={openAddress}
                  onopentask={() => openInSource(row.task)}
                />
              {/each}
            </ul>
          {/if}
        </section>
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
          <p class="notice-text">{filterAnswer?.error ?? `${sourceName} did not accept the query.`}</p>
        {:else if body === "filter-loading"}
          <p class="notice-title">Running filter…</p>
        {:else if body === "loading"}
          <p class="notice-title">Loading your tasks…</p>
        {/if}
      </div>
    {/if}
  </section>

  {#if undoText}
    <div class="toast" role="status">
      <span class="toast-text" title={undoText}>{undoText}</span>
      <button class="toast-button" type="button" onclick={() => void undoComplete()}>Undo</button>
      {#key undoKey}
        <span class="countdown"></span>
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
      <button class="pending-button" class:active={showPending} type="button" aria-expanded={showPending} title={showPending ? "Back to the tasks" : `Changes ${sourceName} has not been told about yet`} onclick={togglePending}>
        {pendingText}
      </button>
    {/if}
    {#if doneCount}
      <button class="done-button" class:active={showDone} type="button" aria-expanded={showDone} title={showDone ? "Back to the tasks" : "What was completed today"} onclick={toggleDone}>
        {doneLabel(doneCount)}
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

  /* Runs out as the time to undo does. Kept in step with UNDO_WINDOW in src-tauri/src/sync/actions.rs. */
  .countdown {
    position: absolute;
    bottom: 0;
    left: 0;
    width: 100%;
    height: 2px;
    background: var(--accent);
    opacity: 0.75;
    transform-origin: left;
    animation: countdown 5s linear forwards;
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
