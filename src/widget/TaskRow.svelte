<script lang="ts">
  import { slide } from "svelte/transition";
  import type { TaskEdit } from "../lib/backend";
  import { parseDue, type Day } from "../lib/dates";
  import { colorOf, isCompletable, plainText, priorityLevel, type Project } from "../lib/todoist";
  import type { Row } from "../lib/views";
  import DuePicker from "./DuePicker.svelte";
  import TaskEditor from "./TaskEditor.svelte";

  let {
    row,
    today,
    weekStart,
    projects,
    expanded,
    oncomplete,
    onexpand,
    onreschedule,
    onsave,
  }: {
    row: Row;
    today: Day;
    /** The day the calendar's weeks start on, 0 (Sunday) to 6. */
    weekStart: number;
    projects: Project[];
    /** What the row has opened under it, if anything. */
    expanded: "none" | "schedule" | "edit";
    oncomplete: () => void;
    onexpand: (what: "none" | "schedule" | "edit") => void;
    /** Called with the day picked from the quick buttons, or null for no date. */
    onreschedule: (day: Day | null) => void;
    onsave: (edit: TaskEdit) => Promise<void>;
  } = $props();

  const level = $derived(priorityLevel(row.task));
  const text = $derived(plainText(row.task.content));
  const completable = $derived(isCompletable(row.task));
  const hasMeta = $derived(
    row.due !== null || row.project !== null || row.task.labels.length > 0 || row.subtasks > 0,
  );

  const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  // A ticked task folds away rather than blinking out.
  const leave = calm ? 0 : 150;

  let element = $state<HTMLLIElement>();

  // What opens under a row near the bottom of the list would open out of sight.
  $effect(() => {
    if (expanded !== "none") element?.scrollIntoView({ block: "nearest", behavior: calm ? "auto" : "smooth" });
  });
</script>

<li class="task" class:editing={expanded === "edit"} bind:this={element} out:slide={{ duration: leave }}>
  {#if expanded === "edit"}
    <TaskEditor task={row.task} {today} {weekStart} {projects} {onsave} onclose={() => onexpand("none")} />
  {:else}
    <div class="line">
      {#if completable}
        <button class="tick p{level}" type="button" aria-label="Complete {text}" title="Complete · priority {level}" onclick={oncomplete}>
          <span class="ring">
            <svg class="check" width="9" height="9" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M2.6 6.4 5 8.7l4.4-5" />
            </svg>
          </span>
        </button>
      {:else}
        <!-- Todoist does not let this one be completed; it serves as a heading. -->
        <span class="tick" aria-hidden="true"><span class="bullet"></span></span>
      {/if}

      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="text" ondblclick={() => onexpand("edit")}>
        <p class="content" title={text}>{text}</p>
        {#if hasMeta}
          <p class="meta">
            {#if row.due}
              <span class="due" class:overdue={row.due.overdue}>
                {#if row.due.recurring}
                  <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label="Repeats">
                    <path d="M2.5 8a5.5 5.5 0 0 1 9.6-3.6L13.5 6" />
                    <path d="M13.5 2.5V6H10" />
                    <path d="M13.5 8a5.5 5.5 0 0 1-9.6 3.6L2.5 10" />
                    <path d="M2.5 13.5V10H6" />
                  </svg>
                {/if}
                {row.due.text}
              </span>
            {/if}
            {#if row.project}
              <span class="project">
                <span class="dot" style:background={colorOf(row.project.color)}></span>{row.project.name}
              </span>
            {/if}
            {#each row.task.labels as label (label)}
              <span class="label">{label}</span>
            {/each}
            {#if row.subtasks > 0}
              <span class="subtasks" title="{row.subtasks} open {row.subtasks === 1 ? 'subtask' : 'subtasks'}">
                <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                  <path d="M4 2.5v7a2 2 0 0 0 2 2h6.5" />
                  <path d="M4 5.5h8.5" />
                </svg>
                {row.subtasks}
              </span>
            {/if}
          </p>
        {/if}
      </div>

      <div class="actions" class:pinned={expanded === "schedule"}>
        <button class="action" type="button" aria-label="Reschedule {text}" title="Reschedule" aria-expanded={expanded === "schedule"} onclick={() => onexpand(expanded === "schedule" ? "none" : "schedule")}>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <rect x="2.5" y="3.5" width="11" height="10" rx="2" />
            <path d="M2.5 6.5h11M5.5 2v3M10.5 2v3" />
          </svg>
        </button>
        <button class="action" type="button" aria-label="Edit {text}" title="Edit" onclick={() => onexpand("edit")}>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M10.6 2.9 13.1 5.4 5.6 12.9 2.6 13.4 3.1 10.4Z" />
            <path d="M9.2 4.3 11.7 6.8" />
          </svg>
        </button>
      </div>
    </div>

    {#if expanded === "schedule"}
      <div class="schedule">
        <DuePicker day={parseDue(row.task.due)?.day ?? null} {today} {weekStart} onpick={onreschedule} />
      </div>
    {/if}
  {/if}
</li>

<style>
  .task {
    margin: 0 -8px;
    padding: 6px 8px;
    border-radius: var(--radius-control);
    transition: background-color 120ms ease;
  }

  .task:hover {
    background: var(--fill-hover);
  }

  .task.editing,
  .task.editing:hover {
    margin-top: 3px;
    margin-bottom: 3px;
    padding: 9px 9px 9px;
    background: rgba(0, 0, 0, 0.2);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .line {
    position: relative;
    display: flex;
    gap: 10px;
  }

  /* The ring is 15px; the button around it is larger so it is easy to hit. */
  .tick {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    height: 22px;
    margin: -2px -3.5px 0;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--priority);
    cursor: default;
  }

  .tick.p1 {
    --priority: var(--p1);
  }

  .tick.p2 {
    --priority: var(--p2);
  }

  .tick.p3 {
    --priority: var(--p3);
  }

  .tick.p4 {
    --priority: var(--text-3);
  }

  .ring {
    display: grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border: 1.5px solid var(--priority);
    border-radius: 50%;
    background: color-mix(in srgb, var(--priority) 14%, transparent);
    transition: background-color 120ms ease;
  }

  .p4 .ring {
    background: transparent;
  }

  .check {
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .tick:hover .ring,
  .tick:focus-visible .ring {
    background: color-mix(in srgb, var(--priority) 30%, transparent);
  }

  .tick:hover .check,
  .tick:focus-visible .check {
    opacity: 1;
  }

  .tick:active .ring {
    background: var(--priority);
  }

  .tick:active .check {
    color: #101014;
  }

  .bullet {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--text-3);
  }

  .text {
    flex: 1;
    min-width: 0;
  }

  .content {
    display: -webkit-box;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 9px;
    margin: 2px 0 0;
    font-size: 11.5px;
    color: var(--text-2);
  }

  .meta > span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    white-space: nowrap;
  }

  .due.overdue {
    color: var(--overdue);
  }

  .project {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  .label {
    padding: 0 6px;
    border-radius: 999px;
    background: var(--fill-hover);
  }

  /* Shown over the end of the row on hover or keyboard focus, so the text keeps its full width. */
  .actions {
    position: absolute;
    top: -3px;
    right: -4px;
    display: flex;
    gap: 1px;
    padding: 2px;
    border-radius: 7px;
    background: rgba(46, 46, 52, 0.97);
    box-shadow:
      0 0 0 1px var(--hairline),
      0 2px 8px rgba(0, 0, 0, 0.3);
    opacity: 0;
    pointer-events: none;
    transition: opacity 100ms ease;
  }

  .task:hover .actions,
  .actions:focus-within,
  .actions.pinned {
    opacity: 1;
    pointer-events: auto;
  }

  .action {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .action:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .action[aria-expanded="true"] {
    color: var(--accent);
  }

  .schedule {
    margin: 7px 0 2px 25px;
  }

  .tick:focus-visible,
  .action:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
