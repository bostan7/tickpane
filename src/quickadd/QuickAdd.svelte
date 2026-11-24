<script lang="ts">
  // The page of the quick-add popup: one field, sent through the same add box
  // as in the widget, or, with the box's Task | Event switch, a Google
  // Calendar event. The window itself (where it appears, who has the
  // keyboard, when it hides) is run by src-tauri/src/quick_add.rs, which tells
  // this page what happened.
  import { onMount, untrack } from "svelte";
  import {
    addEvent,
    addTask,
    closeQuickAdd,
    getLanes,
    getEventCalendars,
    getProjects,
    getUiState,
    onQuickAddHidden,
    onQuickAddShown,
    onSyncStatus,
    onUiState,
    resizeQuickAdd,
    revealQuickAdd,
    type AddExtra,
    type CalendarInfo,
    type NewEvent,
    type SourceKind,
    type UiState,
  } from "../lib/backend";
  import { dayOf, type Day } from "../lib/dates";
  import { eventAddedSummary, type AddMode } from "../lib/event-edits";
  import { addTarget, addTargets, combinedStatus, foldLane, laneSet, leadSource, withBundles, type Lane } from "../lib/lanes";
  import { addTargetFor, defaultKind, isMulti, shownKinds, sourceNameFor, viewedProjectId } from "../lib/source";
  import { EMPTY_DATA, type DueInput, type Project } from "../lib/todoist";
  import { addedSummary } from "../lib/views";
  import { isPendingId, queuedAddMessage } from "../lib/pending";
  import AddBox from "../widget/AddBox.svelte";

  /** How long "Added to …" stays up before the popup closes by itself. */
  const CONFIRMATION_MS = 1600;

  /** Each shown source's own sync state and projects. Raw: lanes are tagged in place. */
  let lanes = $state.raw<readonly Lane[]>([]);
  /** The window state: the backdrop, the source of the tasks and what it can do. */
  let ui = $state<UiState | null>(null);
  /** Today, for the date buttons of a source that does not read dates from the text; read again whenever the popup opens. */
  let today = $state<Day>(dayOf(new Date()));
  const backdrop = $derived(ui?.backdrop ?? "acrylic");
  const shownSet = $derived(shownKinds(ui));
  const shownLanes = $derived(laneSet(lanes, shownSet));
  const fallback = $derived(defaultKind(ui));
  /** One status for the popup: with one source shown, that source's own, as before. */
  const status = $derived(combinedStatus(shownLanes, fallback));
  const multi = $derived(isMulti(ui));
  /** The sources a task can go to now, and the one the user picked among them (forgotten when the popup closes). */
  const targets = $derived(addTargets(ui, shownLanes));
  let picked = $state<SourceKind | null>(null);
  const targetKind = $derived(addTarget(ui, shownLanes, ui?.view ?? { kind: "today" }, picked) ?? fallback);
  /** The target decides what the box is and does: its text, its parser, its list chooser. */
  const target = $derived(addTargetFor(ui, targetKind, ui?.view ?? { kind: "today" }, []));
  const caps = $derived(target.caps);
  const sourceName = $derived(target.name);
  /** The page reads the typed text itself (the quick-add parser), for a source that does not. */
  const parses = $derived(target.parses);
  /** What the popup says when no source works: about the one the widget as a whole speaks for. */
  const leadKind = $derived(leadSource(shownLanes, fallback) ?? fallback);
  const leadName = $derived(sourceNameFor(ui, leadKind));
  /** Where a task goes is only said in the requests when several sources are shown, so that one source's are what they always were. */
  const via = $derived(multi ? target.kind : undefined);
  /** The projects (task lists) of a source that needs one chosen for each task, read again whenever the popup opens. */
  let projects = $state<Project[]>([]);
  /** The source the projects above are of. */
  let projectsOf: SourceKind | null = null;
  const viewed = $derived(ui?.view ? viewedProjectId(ui.view) : null);
  /** The project being viewed starts the list chooser; with several sources, only when it is the target's. */
  const viewedHere = $derived(!multi || projects.some((project) => project.id === viewed) ? viewed : null);
  /** The popup has the keyboard. */
  let focused = $state(true);
  /**
   * What is in the field. Kept here, not in the add box: the box goes away
   * when Todoist turns the token down, and the task being typed must not go with it.
   */
  let text = $state("");
  let card = $state<HTMLElement>();
  let box = $state<ReturnType<typeof AddBox>>();
  /** The calendars an event can be added to, read again whenever the popup opens; none without the permission. */
  let eventCalendars = $state<CalendarInfo[]>([]);
  /** Task or Event. Each opening starts with Task: the hotkey is for a task first. */
  let mode = $state<AddMode>("task");
  const writeAllowed = $derived(ui?.google.calendarWriteAllowed ?? false);

  /** The window is on screen. */
  let shown = false;
  /** A task is on its way to Todoist. */
  let sending = false;
  let closeTimer: ReturnType<typeof setTimeout> | undefined;
  /** The height the window was last asked to take. */
  let fitted = 0;

  const connected = $derived(status?.auth === "ok" && !status.setup);

  // Without a working connection a field could only disappoint: say where to make one.
  const message = $derived.by(() => {
    if (!status) return { title: "Tickpane is still starting", text: "Try again in a moment." };
    const where = "into the Tickpane widget on your desktop (Win+D shows it), then add the task again.";
    if (status.auth === "ok" && status.setup) {
      return { title: `${leadName} needs setting up first`, text: `${status.setup} Open Tickpane's settings (the cog in the widget), then add the task again.` };
    }
    if (leadName === "Todoist") {
      return status.auth === "invalid"
        ? { title: "Todoist no longer accepts the saved token", text: `Paste a new API token ${where}` }
        : { title: "Connect Tickpane to Todoist first", text: `Paste your API token ${where}` };
    }
    if (leadKind === "markdown") {
      return status.auth === "invalid"
        ? { title: "Tickpane cannot read the notes folder", text: `Choose it again ${where}` }
        : { title: "Choose your notes folder first", text: `Choose it ${where}` };
    }
    return status.auth === "invalid"
      ? { title: `${leadName} no longer accepts the saved token`, text: `Paste a new token ${where}` }
      : { title: `Connect Tickpane to ${leadName} first`, text: `Paste your token ${where}` };
  });

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then((stop) => (disposed ? stop() : stops.push(stop)));

    keep(onSyncStatus((payload) => (lanes = foldLane(lanes, { event: "sync-status", payload }, untrack(() => shownKinds(ui))))));
    keep(onQuickAddShown((event) => opened(event.focused)));
    keep(onQuickAddHidden(closed));

    readLanes();
    keep(onUiState((next) => (ui = next)));
    getUiState()
      // Unless an update has already come in, which is newer.
      .then((initial) => (ui ??= initial))
      .catch((error) => console.error("could not read the window state", error));

    // The window is as tall as what the page shows.
    const observer = new ResizeObserver(fit);
    if (card) observer.observe(card);
    fit();

    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      observer.disconnect();
      clearTimeout(closeTimer);
    };
  });

  /** Reads each shown source's state and projects; what an event has already brought is newer and stays. */
  function readLanes() {
    return getLanes().then(
      (bundles) => {
        lanes = withBundles(lanes, bundles, untrack(() => shownKinds(ui)));
        return bundles;
      },
      (error) => {
        console.error("could not read the sync status", error);
        return [];
      },
    );
  }

  // A source shown after the popup first opened has no lane yet.
  let readKey = "";
  $effect(() => {
    const key = shownSet.join(",");
    if (key === "" || key === readKey) return;
    const first = readKey === "";
    readKey = key;
    if (!first) void readLanes();
  });

  function fit() {
    const height = card ? Math.ceil(card.getBoundingClientRect().height) : 0;
    if (height > 0 && height !== fitted) {
      fitted = height;
      void resizeQuickAdd(height);
    }
  }

  /** The window came on screen, or got the keyboard while it was there. */
  function opened(hasKeyboard: boolean) {
    shown = true;
    today = dayOf(new Date());
    loadProjects();
    loadEventCalendars();
    box?.loadLabels();
    focused = hasKeyboard;
    if (!hasKeyboard) return;
    // Here to type: not to be closed under their hands, nor shown old news.
    clearTimeout(closeTimer);
    if (!sending) box?.clearConfirmation();
    box?.focus();
  }

  // The source may become known after the popup first opened, and the user may pick another to add to.
  $effect(() => {
    if ((caps.chooseProjectOnAdd || parses) && connected) loadProjects();
  });

  function loadProjects() {
    // Another source's projects are no use to this one.
    if (projectsOf !== target.kind) {
      projectsOf = target.kind;
      projects = [];
    }
    // The list chooser needs them, and so does the parser, for #project.
    if (!caps.chooseProjectOnAdd && !(parses && caps.projects)) return;
    const asked = target.kind;
    getProjects(via).then(
      (lists) => {
        if (asked === target.kind) projects = lists;
      },
      (error) => console.error("could not read the projects", error),
    );
  }

  // The permission may come or go while the popup is open (a sign-in in the settings).
  $effect(() => {
    if (writeAllowed) loadEventCalendars();
    else eventCalendars = [];
  });

  function loadEventCalendars() {
    // Read from memory by the backend, without a request: empty without the permission.
    getEventCalendars().then(
      (calendars) => (eventCalendars = calendars),
      (error) => console.error("could not read the calendars for events", error),
    );
  }

  /** The window left the screen. What was typed stays for the next time; "Added" does not, nor Event. */
  function closed() {
    shown = false;
    clearTimeout(closeTimer);
    if (!sending) {
      box?.clearConfirmation();
      mode = "task";
    }
  }

  function close() {
    closed();
    picked = null;
    void closeQuickAdd();
  }

  /** Esc: close and forget what was typed, unless it is on its way to Todoist. */
  function dismiss() {
    if (!sending) box?.clear();
    close();
  }

  async function add(typed: string, due: DueInput | null, projectId: string | null, extra?: AddExtra): Promise<string> {
    clearTimeout(closeTimer);
    sending = true;
    try {
      // Todoist reads the text and ignores `due`; a source that does not read it takes the chosen day.
      // `projectId` is only there for a source that asks for a list (Google Tasks), or when the parser read #project;
      // `extra` is what the parser read besides.
      const where = target.kind;
      const added = await addTask(typed, due, projectId, extra, via);
      const queued = added !== null && isPendingId(added.id);
      // Only for the project's name in "Added to …"; failing to get it is not a failure to add.
      const data = await getLanes().then(
        (bundles) => (bundles.find((bundle) => bundle.source === where) ?? bundles[0])?.data ?? EMPTY_DATA,
        () => EMPTY_DATA,
      );
      if (shown) closeTimer = setTimeout(close, CONFIRMATION_MS);
      // Closed meanwhile: nobody is there to read "Added", and it must not greet the next opening.
      else setTimeout(() => (shown ? undefined : box?.clearConfirmation()));
      // The service could not be reached: the add is kept and sent later.
      if (queued) return queuedAddMessage(sourceName);
      return addedSummary(added, data, new Date(), via);
    } catch (reason) {
      // Closed meanwhile: a task that was not added must not go unnoticed, so the popup comes back.
      if (!shown) {
        shown = true;
        void revealQuickAdd();
      }
      throw reason;
    } finally {
      sending = false;
    }
  }

  /** Adds a calendar event; on success the popup closes as after a task. Rejects with a message for the user. */
  async function addEventHere(event: NewEvent): Promise<string> {
    clearTimeout(closeTimer);
    sending = true;
    try {
      const added = await addEvent(event);
      if (shown) closeTimer = setTimeout(close, CONFIRMATION_MS);
      // Closed meanwhile: nobody is there to read "Added", and it must not greet the next opening.
      else
        setTimeout(() => {
          if (shown) return;
          box?.clearConfirmation();
          mode = "task";
        });
      return eventAddedSummary(added, dayOf(new Date()));
    } catch (reason) {
      // Closed meanwhile: an event that was not added must not go unnoticed, so the popup comes back.
      if (!shown) {
        shown = true;
        void revealQuickAdd();
      }
      throw reason;
    } finally {
      sending = false;
    }
  }

  /** Typing while "Added" shows means another task is coming: stay open. */
  function stayOpen() {
    clearTimeout(closeTimer);
  }

  function closeOnEscape(event: KeyboardEvent) {
    // The add box sees to Esc itself while the cursor is in it, and says so; so does the event form.
    const inBox = event.target instanceof Element && event.target.closest("form, .add") !== null;
    if (event.key === "Escape" && !inBox && !event.defaultPrevented) dismiss();
  }

  /** A click beside the field must not take the cursor out of it. A list must still open. */
  function keepCursor(event: MouseEvent) {
    if (event.target instanceof Element && !event.target.closest("input, button, select")) event.preventDefault();
  }
</script>

<svelte:window oncontextmenu={(event) => event.preventDefault()} onkeydown={closeOnEscape} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<main class="card" class:no-backdrop={backdrop === "none"} bind:this={card} onmousedown={keepCursor} oninput={stayOpen}>
  {#if connected}
    <!-- Only with several sources shown, and only for a task: an event goes to the calendar. -->
    {#if multi && targets.length > 1 && mode === "task"}
      <div class="targets" role="radiogroup" aria-label="Add the task to">
        {#each targets as each (each.kind)}
          <button type="button" role="radio" aria-checked={each.kind === target.kind} onclick={() => ((picked = each.kind), box?.focus())}>
            <span class="mark" style:background="var(--source-{each.kind})" aria-hidden="true"></span>{each.name}
          </button>
        {/each}
      </div>
    {/if}
    <AddBox bind:this={box} bind:text onadd={add} onclose={dismiss} hint={focused ? target.hint : "Click here to type."}
      plainDate={!caps.naturalLanguageAdd}
      timesOfDay={caps.timesOfDay}
      chooseProject={caps.chooseProjectOnAdd}
      {projects}
      viewedProject={viewedHere}
      listHeading={multi ? sourceName : null}
      {today}
      weekStart={ui?.firstWeekday ?? 1}
      title={target.title}
      placeholder={target.placeholder}
      reading={parses ? { caps, kind: target.kind, name: sourceName } : null}
      {eventCalendars}
      onaddevent={addEventHere}
      bind:mode
    />
  {:else}
    <div class="message" role="alert">
      <p class="message-title">{message.title}</p>
      <p class="message-text">{message.text} <span class="aside">Esc closes this.</span></p>
    </div>
  {/if}
</main>

<style>
  .card {
    padding: 12px 12px 10px;
    border-radius: var(--radius-window);
    /* The widget's sheen; the acrylic behind the window supplies the colour. The
       hairline is a little stronger than the widget's, to give the box an edge
       over a dark window. */
    background: linear-gradient(180deg, var(--sheen) 0, transparent 140px);
    box-shadow: inset 0 0 0 1px var(--hairline-strong);
    /* Larger type than the widget's: this is read at a glance, in the middle of something else. */
    font-size: var(--text-size-heading);
    --add-padding: 0;
    --add-note-size: var(--text-size-small);
    --add-button-width: 40px;
  }

  /* No blur available: carry the darkness ourselves so text stays readable. */
  .card.no-backdrop {
    background-color: rgba(var(--solid), 0.94);
  }

  .card :global(input) {
    padding: 8px 11px;
  }

  /* The choice of where the task goes: small chips over the field, each with its source's mark. */
  .targets {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-bottom: 7px;
  }

  .targets button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 9px;
    border: 1px solid var(--hairline);
    border-radius: 999px;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .targets button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .targets button[aria-checked="true"] {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    font-weight: 600;
    color: var(--accent);
  }

  .targets button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  .message {
    padding: 1px 4px 2px;
  }

  .message-title {
    margin: 0;
    font-weight: 600;
  }

  .message-text {
    margin: 4px 0 0;
    font-size: calc(var(--text-size-small) + 0.5px);
    color: var(--text-2);
  }

  .aside {
    color: var(--text-3);
  }
</style>
