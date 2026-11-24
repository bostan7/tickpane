<script lang="ts">
  // The add box under the widget's header, and the field of the quick-add
  // popup: a task, typed into one field; or, when the box is given calendars
  // to add to, a calendar event in the event form, chosen with the Task |
  // Event switch at its top.
  import { onMount, tick, untrack } from "svelte";
  import { addExtra, idleLines, planAdd } from "../lib/add-preview";
  import { getLabels, type AddExtra, type CalendarInfo, type Capabilities, type NewEvent, type SourceInfo, type SourceKind } from "../lib/backend";
  import { dayOf, type Day } from "../lib/dates";
  import { blankDraft, checkDraft, localZone, newEventOf, type AddMode, type EventDraft } from "../lib/event-edits";
  import { colorOf, type DueInput, type Project } from "../lib/todoist";
  import { addBoxDue, chosenAddProject } from "../lib/source";
  import DuePicker from "./DuePicker.svelte";
  import EventForm from "./EventForm.svelte";

  let {
    onadd,
    onclose,
    hint = "",
    text = $bindable(""),
    plainDate = false,
    timesOfDay = false,
    today = "",
    weekStart = 1,
    chooseProject = false,
    projects = [],
    viewedProject = null,
    title = "Todoist reads dates, #project, @label and p1 to p4 from the text.",
    placeholder = "Add a task, e.g. Dentist tomorrow 9am p1",
    reading = null,
    listHeading = null,
    targets = [],
    target = null,
    ontarget,
    eventCalendars = [],
    onaddevent,
    eventDraft = null,
    mode = $bindable("task"),
  }: {
    /**
     * Resolves to a line saying what was added; rejects with a message for the
     * user. `due` is only given with `plainDate`, `projectId` only with `chooseProject`
     * or when `reading`; `extra` only when `reading` found a priority or labels.
     */
    onadd: (text: string, due: DueInput | null, projectId: string | null, extra?: AddExtra) => Promise<string>;
    onclose: () => void;
    /** Shown under the field while there is nothing else to say. */
    hint?: string;
    /** What the field holds. Bound by a parent that must not lose it when the box goes away. */
    text?: string;
    /** The source does not read the text for a date: a day, and a time, are chosen under the field instead. */
    plainDate?: boolean;
    /** With `plainDate`: the source takes a time of day. */
    timesOfDay?: boolean;
    /** With `plainDate`: today, and the day weeks start on, for the date buttons. */
    today?: Day;
    weekStart?: number;
    /** The source needs a list chosen for each new task (Google Tasks): a select of `projects` shows next to the date. Needs `plainDate`. */
    chooseProject?: boolean;
    projects?: Project[];
    /** The project being viewed, where the choice starts. */
    viewedProject?: string | null;
    /** The tooltip on the field, and what the field says while it is empty. */
    title?: string;
    placeholder?: string;
    /**
     * The page reads the typed text (the quick-add parser) for a source that does
     * not: a live preview shows under the field, and Enter adds what was read.
     * Null leaves the text as it is typed. Needs `plainDate`.
     */
    reading?: { caps: Capabilities; kind: SourceKind; name: string } | null;
    /** Several sources shown: the source the lists of the list chooser are of, as a heading over them; null for none. */
    listHeading?: string | null;
    /**
     * Several sources shown: the sources a task can go to (`addTargets`). With
     * two or more, a small choice of them shows over the field, `target` picked,
     * and `ontarget` is told of another pick. Everything else the box is given
     * (its text, its parser, its lists) is for `target`; the box does not change
     * it itself.
     */
    targets?: Pick<SourceInfo, "kind" | "name">[];
    target?: SourceKind | null;
    ontarget?: (kind: SourceKind) => void;
    /**
     * The calendars an event can be added to, primary first (`getEventCalendars`).
     * With some, and `onaddevent`, a Task | Event switch shows; without, the box adds tasks only.
     */
    eventCalendars?: CalendarInfo[];
    /** Adds the event. Resolves to a line saying what was added; rejects with a message for the user, which shows in the form. */
    onaddevent?: (event: NewEvent) => Promise<string>;
    /** When set (or set again), the box shows Event with this filled in: "Add to calendar" for a task. */
    eventDraft?: EventDraft | null;
    /** What the box adds now. Event only counts while there are `eventCalendars`. */
    mode?: AddMode;
  } = $props();

  // Adding an event.
  const eventMode = $derived(mode === "event" && eventCalendars.length > 0 && onaddevent !== undefined);

  /** The choice of where a task goes shows: two or more sources can take it, and the box adds a task. */
  const choosingTarget = $derived(targets.length > 1 && !eventMode);

  /** Another source picked for the task: the box follows it, and the cursor goes back to the field. */
  function pickTarget(kind: SourceKind) {
    if (kind !== target) {
      dropNote();
      ontarget?.(kind);
    }
    field?.focus();
  }
  /** The calendar chosen in the event form, kept for the next event. */
  let calendarId = $state<string | null>(null);
  /** What the event form starts with; a new one, with `formSerial` moved on, starts the form again. */
  let startDraft = $state.raw<EventDraft>(untrack(() => eventDraft ?? blankDraft(today || dayOf(new Date()), new Date())));
  let formSerial = $state(0);
  let eventForm = $state<ReturnType<typeof EventForm>>();

  // "Add to calendar": the task's event, in Event mode, in place of whatever the form held.
  $effect(() => {
    const next = eventDraft;
    if (!next) return;
    untrack(() => {
      mode = "event";
      // The draft the form opened with needs no new start.
      if (next === startDraft) return;
      startDraft = next;
      formSerial++;
      dropNote();
    });
  });

  /** Starts the event form again, empty, at the next half hour. */
  function freshEventForm() {
    startDraft = blankDraft(today || dayOf(new Date()), new Date());
    formSerial++;
  }

  function setMode(next: AddMode) {
    if (mode === next) return;
    mode = next;
    dropNote();
    // An empty form starts at the next half hour from now, not from when the box opened.
    if (next === "event" && startDraft.title === "") freshEventForm();
    // The task field comes back; the event form takes the cursor itself.
    if (next === "task") void tick().then(() => field?.focus());
  }

  async function addEvent(draft: EventDraft, chosen: string | null) {
    if (!onaddevent) return;
    const made = chosen ? newEventOf(draft, chosen, localZone()) : null;
    if (!made) throw checkDraft(draft) ?? "Choose a calendar for the event.";
    dropNote();
    const added = await onaddevent(made);
    note = { tone: "ok", text: added };
    noteTimer = setTimeout(() => (note = null), CONFIRMATION_MS);
    // Ready for the next one; the form keeps what was typed if adding failed.
    freshEventForm();
  }

  /** The day and the time chosen under the field, with `plainDate`. */
  let day = $state<Day | null>(null);
  let time = $state("");
  /** The list chosen by hand; null until then, when the box starts where the view is. */
  let picked = $state<string | null>(null);
  const listId = $derived(chosenAddProject({ chooseProjectOnAdd: chooseProject }, projects, picked, viewedProject));

  /** The label names the source knows, for the parser; Notion takes only these. */
  let labels = $state<string[]>([]);
  /** The source `labels` are of: another source's are never offered. */
  let labelsFor = $state<SourceKind | null>(null);
  const wantsLabels = $derived(reading !== null && reading.caps.labels);
  /** The source whose label names the parser needs; null when it needs none. A change of source reads them anew. */
  const labelsOf = $derived(wantsLabels && reading ? reading.kind : null);
  let labelsRequest = 0;
  const plan = $derived(
    reading
      ? planAdd({
          text,
          now: new Date(),
          today: today || dayOf(new Date()),
          weekStart,
          caps: reading.caps,
          sourceKind: reading.kind,
          sourceName: reading.name,
          projects: reading.caps.projects ? projects : [],
          labels: labelsFor === reading.kind ? labels : [],
          pickedDay: day,
          pickedTime: timesOfDay ? time : "",
          listId,
        })
      : null,
  );

  $effect(() => {
    if (labelsOf !== null) untrack(loadLabels);
  });

  /** Reads the label names again, for the popup that opens many times in one run: the names of the source the text is read for. */
  export function loadLabels() {
    const kind = labelsOf;
    if (kind === null) return;
    // The answer for a source the box has since left behind is not taken.
    const request = ++labelsRequest;
    getLabels(kind).then(
      (names) => {
        if (request !== labelsRequest) return;
        labels = names;
        labelsFor = kind;
      },
      (reason) => console.error("could not read the labels", reason),
    );
  }

  /** How long "Added to …" stays up. */
  const CONFIRMATION_MS = 8000;

  let busy = $state(false);
  /** `typed`: for a failure, the text it was about. */
  let note = $state<{ tone: "ok" | "error"; text: string; typed?: string } | null>(null);
  let field = $state<HTMLInputElement>();
  let noteTimer: ReturnType<typeof setTimeout> | undefined;
  /**
   * The note ("Added to …" or a failure) shows in place of the preview. "Added"
   * gives way to the next task being typed; a failure, to any change to the text it was about.
   */
  const showNote = $derived(note !== null && (note.tone === "error" ? text === note.typed : plan === null || text.trim() === ""));

  onMount(() => {
    field?.focus();
    return () => clearTimeout(noteTimer);
  });

  /** Puts the cursor in the field, or in the event form's name field. */
  export function focus() {
    if (eventMode) eventForm?.focus();
    else field?.focus();
  }

  /** Forgets what was typed and what was said about it, in the event form too. */
  export function clear() {
    text = "";
    day = null;
    time = "";
    picked = null;
    dropNote();
    freshEventForm();
  }

  /** Takes "Added to …" away. A failure stays, with the text it is about. */
  export function clearConfirmation() {
    if (note?.tone === "ok") dropNote();
  }

  function dropNote() {
    clearTimeout(noteTimer);
    note = null;
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const typed = text.trim();
    if (busy || typed === "") return;
    note = null;
    clearTimeout(noteTimer);
    let due: DueInput | null = null;
    if (plan) {
      if (plan.problem) {
        note = { tone: "error", text: plan.problem, typed: text };
        return;
      }
    } else if (plainDate) {
      const chosen = addBoxDue(day, time, today, timesOfDay);
      if (chosen.problem) {
        note = { tone: "error", text: chosen.problem, typed: text };
        return;
      }
      due = chosen.due;
    }
    busy = true;
    try {
      const added = plan ? await onadd(plan.title, plan.due, plan.projectId, addExtra(plan)) : await onadd(typed, due, listId);
      // Ready for the next one; the text stays if adding failed.
      text = "";
      day = null;
      time = "";
      note = { tone: "ok", text: added };
      noteTimer = setTimeout(() => (note = null), CONFIRMATION_MS);
    } catch (reason) {
      note = { tone: "error", text: typeof reason === "string" ? reason : "Something went wrong. Try again.", typed: text };
    } finally {
      busy = false;
      // Back to the field, wherever the press came from, ready for the next task or another try.
      field?.focus();
    }
  }

  function closeOnEscape(event: KeyboardEvent) {
    // The event form sees to its own Esc (it closes the box through `oncancel`).
    if (event.key !== "Escape" || event.defaultPrevented) return;
    // Said to be dealt with, so that the same Esc does not also end a peek.
    event.preventDefault();
    onclose();
  }
</script>

<!-- Several sources shown, adding a task: where it goes, one chip per source with its mark. -->
{#snippet targetChoice()}
  <div class="targets" role="radiogroup" aria-label="Add the task to" data-keys="own">
    {#each targets as each (each.kind)}
      <button class="mode target" type="button" role="radio" aria-checked={each.kind === target} title="Add the task to {each.name}" onclick={() => pickTarget(each.kind)}>
        <span class="source-mark" style:background="var(--source-{each.kind})" aria-hidden="true"></span>{each.name}
      </button>
    {/each}
  </div>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="add" onkeydown={closeOnEscape}>
  {#if eventCalendars.length > 0 && onaddevent}
    <div class="modes" role="group" aria-label="What to add" data-keys="own">
      <button class="mode" type="button" aria-pressed={!eventMode} onclick={() => setMode("task")}>Task</button>
      <button class="mode" type="button" aria-pressed={eventMode} title="An event in Google Calendar" onclick={() => setMode("event")}>Event</button>
      {#if choosingTarget}{@render targetChoice()}{/if}
    </div>
  {:else if choosingTarget}
    <div class="modes">{@render targetChoice()}</div>
  {/if}
  {#if eventMode}
    {#key formSerial}
      <EventForm bind:this={eventForm} draft={startDraft} calendars={eventCalendars} bind:calendarId saveLabel="Add" onsave={addEvent} oncancel={onclose} />
    {/key}
    {#if note?.tone === "ok"}
      <p class="note ok" role="status" title={note.text}>{note.text}</p>
    {/if}
  {:else}
    <form onsubmit={submit}>
      <div class="row">
        <input
          bind:this={field}
          bind:value={text}
          type="text"
          aria-label="New task"
          {placeholder}
          {title}
          autocomplete="off"
          spellcheck="false"
          readonly={busy}
          aria-describedby={plan && !showNote ? "add-preview" : undefined}
        />
        <button class="go" type="submit" aria-label="Add" title="Add task (Enter)" aria-busy={busy} disabled={text.trim() === ""}>
          <svg class:busy width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M13 3.5v4a2 2 0 0 1-2 2H3.5" />
            <path d="M6.5 6.5l-3 3 3 3" />
          </svg>
        </button>
      </div>
      {#if plainDate}
        <div class="when">
          <DuePicker {day} {today} {weekStart} onpick={(next) => (day = next)} />
          {#if chooseProject && projects.length > 0}
            <select class="list" aria-label="List" title="The list the task goes to" value={listId} onchange={(event) => (picked = event.currentTarget.value)} disabled={busy}>
              {#if listHeading}
                <!-- Several sources shown: the lists are the chosen source's, under its name. -->
                <optgroup label={listHeading}>
                  {#each projects as project (project.id)}
                    <option value={project.id}>{project.name}</option>
                  {/each}
                </optgroup>
              {:else}
                {#each projects as project (project.id)}
                  <option value={project.id}>{project.name}</option>
                {/each}
              {/if}
            </select>
          {/if}
          {#if timesOfDay}
            <input class="time" bind:value={time} type="text" aria-label="Due time" placeholder="time" title="For example 14:30 or 2pm. Leave empty for no time." autocomplete="off" spellcheck="false" readonly={busy} />
          {/if}
        </div>
      {/if}
      {#if note && showNote}
        <p class="note {note.tone}" role={note.tone === "error" ? "alert" : "status"}>{note.text}</p>
      {:else if plan}
        <div class="preview" id="add-preview">
          {#if plan.idle}
            {#each idleLines(hint) as line (line)}
              <p class="note hint">{line}</p>
            {/each}
          {:else}
            {#if plan.chips.length > 0}
              <ul class="chips" aria-label="Read from the text">
                {#each plan.chips as chip, index (index)}
                  <li class="chip {chip.kind}" class:p1={chip.level === 1} class:p2={chip.level === 2} class:p3={chip.level === 3} class:p4={chip.level === 4} title={chip.title}>
                    {#if chip.project}<span class="dot" style:background={colorOf(chip.project.color)}></span>{/if}{chip.text}
                  </li>
                {/each}
              </ul>
            {/if}
            {#if plan.summary}<p class="note summary">{plan.summary}</p>{/if}
            {#if plan.hints.length > 0}<p class="note hint wrap" title={plan.hints.join(" ")}>{plan.hints.join(" ")}</p>{/if}
          {/if}
        </div>
      {:else if hint}
        <p class="note hint">{hint}</p>
      {/if}
    </form>
  {/if}
</div>

<style>
  /* The variables let the quick-add popup, which shows this box larger, set its own measures. */
  .add {
    padding: var(--add-padding, 0 var(--window-padding) 8px);
  }

  .row {
    display: flex;
    gap: 5px;
  }

  /* Task | Event, over the field, when events can be added. */
  .modes {
    display: flex;
    gap: var(--add-mode-gap);
    margin-bottom: var(--add-mode-margin);
  }

  .mode {
    padding: var(--add-mode-padding);
    border: 1px solid transparent;
    border-radius: var(--add-mode-radius);
    background: transparent;
    font-size: var(--text-size-smaller);
    line-height: 1.4;
    color: var(--text-3);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .mode:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .mode[aria-pressed="true"] {
    border-color: var(--add-mode-selected-edge);
    background: var(--add-mode-selected);
    color: var(--accent);
  }

  .mode:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  /* Several sources shown: where the task goes, after Task | Event when that shows. */
  .targets {
    display: flex;
    flex-wrap: wrap;
    gap: var(--add-mode-gap);
    min-width: 0;
  }

  .mode + .targets {
    margin-left: auto;
  }

  .target {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .mode[aria-checked="true"] {
    border-color: var(--add-mode-selected-edge);
    background: var(--add-mode-selected);
    color: var(--accent);
  }

  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  input {
    flex: 1;
    min-width: 0;
  }

  .when {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin-top: 6px;
  }

  .when :global(.picker) {
    flex: 1;
    min-width: 0;
  }

  .list {
    flex: none;
    max-width: var(--list-select-max-width);
    padding: var(--list-select-padding);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-sunken);
    font: inherit;
    font-size: var(--text-size-small);
    color: inherit;
  }

  .list:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .time {
    flex: none;
    width: 74px;
    padding: 3px 8px;
    font-size: var(--text-size-small);
  }

  .go {
    display: grid;
    flex: none;
    place-items: center;
    width: var(--add-button-width, 32px);
    padding: 0;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .go:hover:not(:disabled) {
    background: var(--fill-hover);
    color: var(--text);
  }

  .go:disabled {
    opacity: 0.4;
  }

  .go:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .busy {
    animation: pulse 900ms ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  .note {
    margin: 5px 1px 0;
    overflow: hidden;
    font-size: var(--add-note-size, var(--text-size-smaller));
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .note.hint {
    color: var(--text-3);
  }

  /* What the parser read, under the field: chips, what the name will be, then what was left alone. */
  .preview {
    display: flex;
    flex-direction: column;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--preview-chip-gap);
    margin: 5px 0 0;
    padding: 0;
    list-style: none;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    max-width: 100%;
    overflow: hidden;
    padding: 0 7px;
    border-radius: 999px;
    background: var(--preview-chip-bg);
    font-size: var(--add-note-size, var(--text-size-smaller));
    color: var(--preview-chip-text);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chip.priority {
    --priority: var(--text-3);
    background: color-mix(in srgb, var(--priority) 18%, transparent);
    color: var(--priority);
    font-weight: 600;
  }

  .chip.p1 {
    --priority: var(--p1);
  }

  .chip.p2 {
    --priority: var(--p2);
  }

  .chip.p3 {
    --priority: var(--p3);
  }

  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  .note.wrap {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    white-space: normal;
  }

  .note.ok {
    color: var(--ok);
  }

  .note.error {
    color: var(--overdue);
    white-space: normal;
  }

  @media (prefers-reduced-motion: reduce) {
    .busy {
      animation: none;
    }
  }
</style>
