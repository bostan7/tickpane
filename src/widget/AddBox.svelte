<script lang="ts">
  import { onMount } from "svelte";
  import type { Day } from "../lib/dates";
  import type { DueInput, Project } from "../lib/todoist";
  import { addBoxDue, chosenAddProject } from "../lib/source";
  import DuePicker from "./DuePicker.svelte";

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
  }: {
    /**
     * Resolves to a line saying what was added; rejects with a message for the
     * user. `due` is only given with `plainDate`, `projectId` only with `chooseProject`.
     */
    onadd: (text: string, due: DueInput | null, projectId: string | null) => Promise<string>;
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
  } = $props();

  /** The day and the time chosen under the field, with `plainDate`. */
  let day = $state<Day | null>(null);
  let time = $state("");
  /** The list chosen by hand; null until then, when the box starts where the view is. */
  let picked = $state<string | null>(null);
  const listId = $derived(chosenAddProject({ chooseProjectOnAdd: chooseProject }, projects, picked, viewedProject));

  /** How long "Added to …" stays up. */
  const CONFIRMATION_MS = 8000;

  let busy = $state(false);
  let note = $state<{ tone: "ok" | "error"; text: string } | null>(null);
  let field = $state<HTMLInputElement>();
  let noteTimer: ReturnType<typeof setTimeout> | undefined;

  onMount(() => {
    field?.focus();
    return () => clearTimeout(noteTimer);
  });

  /** Puts the cursor in the field. */
  export function focus() {
    field?.focus();
  }

  /** Forgets what was typed and what was said about it. */
  export function clear() {
    text = "";
    day = null;
    time = "";
    picked = null;
    dropNote();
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
    if (plainDate) {
      const chosen = addBoxDue(day, time, today, timesOfDay);
      if (chosen.problem) {
        note = { tone: "error", text: chosen.problem };
        return;
      }
      due = chosen.due;
    }
    busy = true;
    try {
      const added = await onadd(typed, due, listId);
      // Ready for the next one; the text stays if adding failed.
      text = "";
      day = null;
      time = "";
      note = { tone: "ok", text: added };
      noteTimer = setTimeout(() => (note = null), CONFIRMATION_MS);
    } catch (reason) {
      note = { tone: "error", text: typeof reason === "string" ? reason : "Something went wrong. Try again." };
    } finally {
      busy = false;
      // Back to the field, wherever the press came from, ready for the next task or another try.
      field?.focus();
    }
  }

  function closeOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    // Said to be dealt with, so that the same Esc does not also end a peek.
    event.preventDefault();
    onclose();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form class="add" onsubmit={submit} onkeydown={closeOnEscape}>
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
          {#each projects as project (project.id)}
            <option value={project.id}>{project.name}</option>
          {/each}
        </select>
      {/if}
      {#if timesOfDay}
        <input class="time" bind:value={time} type="text" aria-label="Due time" placeholder="time" title="For example 14:30 or 2pm. Leave empty for no time." autocomplete="off" spellcheck="false" readonly={busy} />
      {/if}
    </div>
  {/if}
  {#if note}
    <p class="note {note.tone}" role={note.tone === "error" ? "alert" : "status"}>{note.text}</p>
  {:else if hint}
    <p class="note hint">{hint}</p>
  {/if}
</form>

<style>
  /* The variables let the quick-add popup, which shows this box larger, set its own measures. */
  .add {
    padding: var(--add-padding, 0 var(--window-padding) 8px);
  }

  .row {
    display: flex;
    gap: 5px;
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
