<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    addTask,
    completeTask,
    dismissSettingsProblem,
    getData,
    getUiState,
    onFilterResult,
    onNotice,
    onSyncStatus,
    onTaskData,
    onUiState,
    openSettings,
    refresh,
    setCompact,
    setDueCounts,
    setGroupCollapsed,
    setLocked,
    setView,
    undoComplete,
    updateTask,
    updateTasks,
    widgetReady,
    type FilterResult,
    type SyncStatus,
    type UiState,
  } from "../lib/backend";
  import { dayOf, type Day } from "../lib/dates";
  import { moveAllTo, rescheduleEdit } from "../lib/edits";
  import { EMPTY_DATA, type Task, type TaskData } from "../lib/todoist";
  import {
    addedSummary,
    buildView,
    closeFailure,
    countLabel,
    dueCounts,
    moveFailure,
    OVERDUE_GROUP,
    overdueCount,
    undoSummary,
    viewTitle,
    type View,
  } from "../lib/views";
  import AddBox from "./AddBox.svelte";
  import ConnectPanel from "./ConnectPanel.svelte";
  import MoveOverdue from "./MoveOverdue.svelte";
  import TaskRow from "./TaskRow.svelte";
  import ViewSwitcher from "./ViewSwitcher.svelte";

  let ui = $state<UiState | null>(null);
  let status = $state<SyncStatus | null>(null);
  // Replaced wholesale on every update, so there is no need to track them deeply.
  let data = $state.raw<TaskData>(EMPTY_DATA);
  let filter = $state.raw<FilterResult | null>(null);
  let now = $state(new Date());

  /** The add-task box is showing. */
  let adding = $state(false);
  /** The one row that has something open under it: the reschedule buttons or the editor. */
  let open = $state<{ id: string; what: "schedule" | "edit" } | null>(null);
  /** Something that went wrong with a change, said once and then cleared. */
  let notice = $state<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const NOTICE_MS = 10_000;

  const clockFormat = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" });

  // Until the backend answers, behave as locked so nothing can be dragged by accident.
  const locked = $derived(ui?.locked ?? true);
  /** Folded down to the title and a task count. The backend sizes the window to match. */
  const compact = $derived(ui?.compact ?? false);
  const view = $derived<View>(ui?.view ?? { kind: "today" });
  const connected = $derived(status?.auth === "ok");
  const collapsed = $derived(new Set(ui?.collapsedGroups ?? []));
  const title = $derived(viewTitle(view, data));
  const today = $derived(dayOf(now));
  /** Set while a ticked task can still be brought back. */
  const undoText = $derived(undoSummary(data));
  /** Changes with each newly ticked task, which restarts the countdown line. */
  const undoKey = $derived(data.closing.filter((each) => each.undoable).at(-1)?.id ?? "");

  /** The filter answer on hand belongs to the filter being shown. */
  const filterAnswer = $derived(view.kind === "filter" && filter !== null && filter.query === view.query ? filter : null);
  const model = $derived(buildView(view, data, filterAnswer?.tasks ?? null, collapsed, now));

  type Body = "starting" | "connect" | "loading" | "unreachable" | "filter-loading" | "filter-error" | "empty" | "list";

  // Decides what the body shows. An empty list is only ever shown when Todoist
  // has actually told us there is nothing: never while loading or after a failure.
  const body = $derived.by<Body>(() => {
    if (!status) return "starting";
    if (status.auth !== "ok") return "connect";
    if (!status.hasSnapshot) return status.phase === "offline" || status.phase === "error" ? "unreachable" : "loading";
    if (view.kind === "filter") {
      if (!filterAnswer) return "filter-loading";
      if (filterAnswer.tasks === null) return "filter-error";
    }
    return model.total === 0 ? "empty" : "list";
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
    if (!locked) return { tone: "ok", text: "Drag the header to move, an edge to resize" };
    if (!status) return { tone: "idle", text: "Starting…" };
    if (status.auth !== "ok") return { tone: "idle", text: "Not connected" };
    const time = status.syncedAt === null ? null : clockFormat.format(status.syncedAt);
    if (status.phase === "offline") return { tone: "warn", text: time ? `offline · last updated ${time}` : "offline" };
    if (status.phase === "error") return { tone: "warn", text: time ? `sync problem · last updated ${time}` : "sync problem" };
    return time ? { tone: "ok", text: `Synced ${time}` } : { tone: "idle", text: "Syncing…" };
  });

  /** Set while the hotkey that opens quick add does not work, so that it never fails unnoticed. */
  const hotkeyProblem = $derived.by(() => {
    const hotkey = ui?.hotkey;
    if (!hotkey?.problem) return null;
    const label = hotkey.state === "invalid" ? "Hotkey not understood" : `${hotkey.combination} unavailable`;
    return { label, detail: `${hotkey.problem} You can still add a task from the tray menu.` };
  });

  /** What the folded widget says next to its title: how many tasks the view holds, or why it holds none. */
  const summary = $derived.by((): { text: string; overdue: number; warn: boolean } => {
    const instead = (text: string, warn = false) => ({ text, overdue: 0, warn });
    switch (body) {
      case "starting":
        return instead("Starting…");
      case "connect":
        return instead(status?.auth === "invalid" ? "Reconnect needed" : "Not connected", true);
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
  const foldedAlert = $derived(notice ?? ui?.settingsProblem ?? (statusLine.tone === "warn" ? statusLine.text : null) ?? hotkeyProblem?.detail ?? null);

  /**
   * What the tray icon's tooltip is told: how many tasks are due today and how
   * many are overdue, whichever view is showing. Nothing while there are no
   * tasks to count.
   */
  const counts = $derived(connected && status?.hasSnapshot ? dueCounts(data, now) : null);
  let reported: string | undefined;
  $effect(() => {
    const key = counts ? `${counts.today}/${counts.overdue}` : "none";
    if (key === reported) return;
    reported = key;
    void setDueCounts(counts);
  });

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then((stop) => (disposed ? stop() : stops.push(stop)));

    keep(onUiState((next) => (ui = next)));
    keep(onSyncStatus((next) => (status = next)));
    keep(onTaskData((next) => (data = next)));
    keep(onFilterResult((next) => (filter = next)));
    // A ticked task that could not be completed is back in the list; say why.
    keep(onNotice((next) => say(closeFailure(next.tasks, next.reason))));

    Promise.all([getUiState(), getData()])
      .then(([initialUi, bundle]) => {
        ui = initialUi;
        status = bundle.status;
        data = bundle.data;
        filter = bundle.filter;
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
    void setView(next);
  }

  // The backend hides the task at once and tells Todoist a few seconds later,
  // which is what makes Undo possible.
  function complete(task: Task) {
    if (open?.id === task.id) open = null;
    completeTask(task.id).catch((reason) => say(messageOf(reason)));
  }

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

  async function add(text: string): Promise<string> {
    const added = await addTask(text);
    return addedSummary(added, data, new Date());
  }

  function fold() {
    adding = false;
    open = null;
    void setCompact(true);
  }

  /** A click anywhere on the folded widget opens it. While it is unlocked the bar is for dragging, and the button does it. */
  function unfoldFromBar(event: MouseEvent) {
    if (!locked || (event.target as HTMLElement).closest("button")) return;
    void setCompact(false);
  }

  function expand(task: Task, what: "none" | "schedule" | "edit") {
    open = what === "none" ? null : { id: task.id, what };
  }

  // The editor handles Esc itself, since it may be in the middle of saving.
  function closeOnEscape(event: KeyboardEvent) {
    if (event.key === "Escape" && open?.what === "schedule") open = null;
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

<svelte:window oncontextmenu={(event) => event.preventDefault()} onkeydown={closeOnEscape} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<main
  class="card"
  class:compact
  class:unlocked={!locked}
  class:no-backdrop={ui?.backdrop === "none"}
  style:--glass-opacity={ui ? ui.opacity / 100 : null}
  style:--text-scale={ui ? ui.textSize / 100 : null}
  onpointerdown={refreshOnPress}
>
  {#if compact}
    <!-- The button opens the widget from the keyboard; the click on the bar is the same thing for the mouse. -->
    <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
    <header class="bar" onmousedown={beginDrag} onclick={unfoldFromBar}>
      <h1>{connected ? title : "Tickpane"}</h1>
      <p class="bar-count" class:warn={summary.warn} aria-live="polite">
        {summary.text}{#if summary.overdue > 0}<span class="bar-overdue">&nbsp;· {summary.overdue} overdue</span>{/if}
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
        <ViewSwitcher {view} {title} projects={data.projects} filters={data.filters} onselect={chooseView} />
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
    <AddBox onadd={add} onclose={() => (adding = false)} />
  {/if}

  <section class="body" aria-live="polite">
    {#if body === "connect"}
      <ConnectPanel invalid={status?.auth === "invalid"} />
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
                <span class="count">{group.count}</span>
                {#if group.id === OVERDUE_GROUP}
                  <MoveOverdue count={group.count} onmove={() => moveOverdue(group.rows.map((each) => each.task))} />
                {/if}
              </h2>
            {/if}
          {/if}
          {#if !group.collapsed}
            <ul class="rows">
              {#each group.rows as row (row.task.id)}
                <TaskRow
                  {row}
                  {today}
                  weekStart={ui?.firstWeekday ?? 1}
                  projects={data.projects}
                  expanded={open?.id === row.task.id ? open.what : "none"}
                  oncomplete={() => complete(row.task)}
                  onexpand={(what) => expand(row.task, what)}
                  onreschedule={(day) => reschedule(row.task, day)}
                  onsave={updateTask}
                />
              {/each}
            </ul>
          {/if}
        </section>
      {/each}
    {:else}
      <div class="notice" class:pulse={body === "loading" || body === "filter-loading" || body === "starting"}>
        {#if body === "empty"}
          <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="12" cy="12" r="8.5" />
            <path d="M8.4 12.3l2.4 2.4 4.8-5.2" />
          </svg>
          <p class="notice-title">{model.emptyMessage}</p>
        {:else if body === "unreachable"}
          <p class="notice-title">Can't load your tasks yet</p>
          <p class="notice-text">{status?.error ?? "Todoist could not be reached."}</p>
          <button class="text-button" type="button" onclick={refreshNow}>Try again</button>
        {:else if body === "filter-error"}
          <p class="notice-title">This filter could not be run</p>
          <p class="notice-text">{filterAnswer?.error ?? "Todoist did not accept the query."}</p>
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

  <footer class="footer">
    <span class="status-dot {statusLine.tone}"></span>
    <span class="status" title={status?.error ?? undefined}>{statusLine.text}</span>
    {#if hotkeyProblem}<span class="hotkey-problem" title={hotkeyProblem.detail}>{hotkeyProblem.label}</span>{/if}
    {#if ui}<span class="version">v{ui.version}</span>{/if}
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
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.05) 0, rgba(255, 255, 255, 0) 140px);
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
    padding: 0 9px 0 18px;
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
    padding: 16px 12px 10px 18px;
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
    font-size: 17px;
    font-weight: 600;
    line-height: 1.25;
  }

  .subtitle {
    max-width: 100%;
    margin: 2px 0 0;
    overflow: hidden;
    font-size: 12px;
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
    padding: 2px 18px 8px;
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
    font-size: 12px;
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
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .muted .rows {
    color: var(--text-2);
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
    font-size: 14px;
    font-weight: 600;
    color: var(--text);
  }

  .notice-text {
    margin: 0;
    font-size: 12px;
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
    background: rgba(40, 40, 46, 0.9);
    box-shadow: inset 0 0 0 1px var(--hairline);
    font-size: 12px;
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
    padding: 9px 18px 12px;
    font-size: 11.5px;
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
