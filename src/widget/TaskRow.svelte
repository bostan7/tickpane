<script lang="ts">
  import { slide } from "svelte/transition";
  import type { Capabilities, PendingMark, TaskEdit } from "../lib/backend";
  import { parseDue, type Day } from "../lib/dates";
  import { pendingMarkTitle, rowActions } from "../lib/pending";
  import { shownLevel, showsDescription } from "../lib/source";
  import { colorOf, isCompletable, plainText, priorityLevel, type Project, type Task } from "../lib/todoist";
  import type { Row, SearchRow, SubtaskRow } from "../lib/views";
  import DuePicker from "./DuePicker.svelte";
  import Highlight from "./Highlight.svelte";
  import TaskDetails from "./TaskDetails.svelte";
  import TaskEditor from "./TaskEditor.svelte";
  import Tick from "./Tick.svelte";

  let {
    row,
    today,
    weekStart,
    projects,
    caps,
    sourceName,
    expanded,
    details,
    subtasks,
    oncomplete,
    onexpand,
    onreschedule,
    onsave,
    ontoggledetails,
    oncompletesubtask,
    onopenlink,
    onopentask,
    pending = null,
    found = null,
    dragging = false,
    focused = false,
    ontogglefocus,
    onblocktime,
  }: {
    /** A change to this task is waiting to be sent: a small mark shows. */
    pending?: PendingMark | null;
    row: Row;
    today: Day;
    /** The day the calendar's weeks start on, 0 (Sunday) to 6. */
    weekStart: number;
    projects: Project[];
    /** What the task's own source can do: what the row shows follows from it. */
    caps: Capabilities;
    /** What the task's own source is called, for "Open in …" and, in multi mode, where the row says it is. */
    sourceName: string;
    /** What the row has opened under it, if anything. */
    expanded: "none" | "schedule" | "edit";
    /** The task is open: its description, subtasks and link show under the row. */
    details: boolean;
    /** Its open subtasks, while it is open. */
    subtasks: SubtaskRow[];
    oncomplete: () => void;
    onexpand: (what: "none" | "schedule" | "edit") => void;
    /** Called with the day picked from the quick buttons, or null for no date. */
    onreschedule: (day: Day | null) => void;
    onsave: (edit: TaskEdit) => Promise<void>;
    ontoggledetails: () => void;
    oncompletesubtask: (task: Task) => void;
    onopenlink: (url: string) => void;
    onopentask: () => void;
    /** What a search found in the task, as a search result; without it the row shows as in any list. */
    found?: Pick<SearchRow, "match" | "snippet" | "parent"> | null;
    /** The task is being dragged to another day. */
    dragging?: boolean;
    /** The task is the focus task. */
    focused?: boolean;
    /** Makes the task the focus task, or stops focusing on it. */
    ontogglefocus: () => void;
    /** "Add to calendar" in the opened task: opens the add box on an event for it. Without it, the button does not show. */
    onblocktime?: () => void;
  } = $props();

  const level = $derived(shownLevel(priorityLevel(row.task), caps));
  const text = $derived(plainText(row.task.content));
  /** A task still waiting to be added has no tick, no editor and no schedule buttons until it is sent. */
  const allowed = $derived(rowActions(row.task.id));
  const completable = $derived(isCompletable(row.task) && allowed.tick);
  const described = $derived(showsDescription(row.task, caps));
  const labels = $derived(caps.labels ? row.task.labels : []);
  const subtaskCount = $derived(caps.subtasks ? row.subtasks : 0);
  const repeats = $derived(caps.repeating && (row.due?.recurring ?? false));
  const parent = $derived(found?.parent ?? null);
  /** Multi mode only: the row says which source, and which of its projects, the task is in ("Todoist · Work"). */
  const where = $derived(row.label != null ? (row.source ?? row.task.source ?? null) : null);
  const hasMeta = $derived(pending !== null || row.due !== null || row.project !== null || where !== null || labels.length > 0 || subtaskCount > 0 || described || parent !== null);

  const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  // A ticked task folds away rather than blinking out. A search result does not: typing changes the results at once.
  const leave = calm ? 0 : 150;

  let element = $state<HTMLLIElement>();

  // What opens under a row near the bottom of the list would open out of sight.
  $effect(() => {
    if (expanded !== "none" || details) element?.scrollIntoView({ block: "nearest", behavior: calm ? "auto" : "smooth" });
  });
</script>

<!-- The row itself takes the keyboard from the arrow keys (see Widget.svelte); Tab goes to its buttons. -->
<li
  class="task"
  class:editing={expanded === "edit"}
  class:open={details}
  class:dragging
  class:focus-task={focused}
  data-row
  data-depth="0"
  data-task-id={row.task.id}
  tabindex="-1"
  bind:this={element}
  out:slide={{ duration: found ? 0 : leave }}
>
  {#if expanded === "edit" && allowed.edit}
    <TaskEditor task={row.task} {today} {weekStart} {projects} {caps} {onsave} onclose={() => onexpand("none")} />
  {:else}
    <div class="line">
      <Tick {level} label={text} {completable} {oncomplete} />

      <!-- A press here that moves becomes a drag to another day (see drag.ts); a double-click edits. -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <!-- A task still waiting to be added cannot be dragged to another day, as it cannot be rescheduled. -->
      <div class="text" data-drag-handle={allowed.edit ? "" : undefined} ondblclick={() => allowed.edit && onexpand("edit")}>
        <p class="content" title={details ? undefined : text}>{#if found}<Highlight {text} marks={found.match.name} />{:else}{text}{/if}</p>
        {#if hasMeta}
          <p class="meta">
            {#if pending}
              <span class="pending" title={pendingMarkTitle(sourceName)}>
                <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label={pendingMarkTitle(sourceName)}>
                  <circle cx="8" cy="8" r="6.2" />
                  <path d="M8 4.6V8l2.2 1.4" />
                </svg>
              </span>
            {/if}
            {#if row.due}
              <span class="due" class:overdue={row.due.overdue}>
                {#if repeats}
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
            {#if where !== null}
              <!-- Multi mode: the source's mark and name, then the project with its own dot, as "Todoist · Work". -->
              <span class="project" title={row.label}>
                <span class="source-mark" style:background="var(--source-{where})" role="img" aria-label={sourceName} title={sourceName}></span>{sourceName}{#if row.project}<span class="place-separator" aria-hidden="true">·</span><span class="dot" style:background={colorOf(row.project.color)}></span>{#if found}<span class="found"><Highlight text={row.project.name} marks={found.match.project} /></span>{:else}{row.project.name}{/if}{/if}
              </span>
            {:else if row.project}
              <span class="project">
                <!-- A found name is pieces of text and marks: one span keeps them one flex item, without the gap between items. -->
                <span class="dot" style:background={colorOf(row.project.color)}></span>{#if found}<span class="found"><Highlight text={row.project.name} marks={found.match.project} /></span>{:else}{row.project.name}{/if}
              </span>
            {/if}
            {#if parent !== null}
              <span class="parent" title="A subtask of “{parent}”">↳ {parent}</span>
            {/if}
            {#each labels as label, index (label)}
              <span class="label">{#if found}<span class="found"><Highlight text={label} marks={found.match.labels[index] ?? []} /></span>{:else}{label}{/if}</span>
            {/each}
            {#if described || subtaskCount > 0}
              <!-- What there is to see when the task is opened. A click opens it, as the Open button and the right arrow do. -->
              <!-- svelte-ignore a11y_click_events_have_key_events -->
              <span
                class="more"
                class:open={details}
                role="presentation"
                title={[described ? "Has a description" : "", subtaskCount > 0 ? `${subtaskCount} open ${subtaskCount === 1 ? "subtask" : "subtasks"}` : ""].filter(Boolean).join(" · ")}
                onclick={ontoggledetails}
                ondblclick={(event) => event.stopPropagation()}
              >
                {#if described}
                  <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" role="img" aria-label="Description">
                    <path d="M3 4.5h10M3 8h10M3 11.5h6" />
                  </svg>
                {/if}
                {#if subtaskCount > 0}
                  <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    <path d="M4 2.5v7a2 2 0 0 0 2 2h6.5" />
                    <path d="M4 5.5h8.5" />
                  </svg>
                  {subtaskCount}
                {/if}
              </span>
            {/if}
          </p>
        {/if}
        {#if found?.snippet}
          <!-- Where the description matched. -->
          <p class="snippet"><Highlight text={found.snippet.text} marks={found.snippet.marks} /></p>
        {/if}
      </div>

      {#if allowed.edit}
      <div class="actions" class:pinned={expanded === "schedule"}>
        <button
          class="action"
          type="button"
          aria-label="Focus on {text}"
          aria-pressed={focused}
          title={focused ? "Stop focusing on this" : "Focus on this"}
          onclick={ontogglefocus}
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true">
            <circle cx="8" cy="8" r="5.3" />
            <circle cx="8" cy="8" r="2.2" />
            {#if focused}<circle cx="8" cy="8" r="0.6" fill="currentColor" />{/if}
          </svg>
        </button>
        <button
          class="action"
          type="button"
          aria-label="{details ? 'Close' : 'Open'} {text}"
          title={details ? "Close" : "Open: details and a link"}
          aria-expanded={details}
          aria-controls={details ? `details-${row.task.id}` : undefined}
          onclick={ontoggledetails}
        >
          <svg class="chevron" class:flipped={details} width="14" height="14" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M2.5 4.5 6 8l3.5-3.5" />
          </svg>
        </button>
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
      {/if}
    </div>

    {#if expanded === "schedule" && allowed.edit}
      <!-- The calendar has its own use for the arrow keys. -->
      <div class="schedule" data-keys="own">
        <DuePicker day={parseDue(row.task.due)?.day ?? null} {today} {weekStart} onpick={onreschedule} />
      </div>
    {/if}

    {#if details}
      <div transition:slide={{ duration: leave }}>
        <TaskDetails task={row.task} {subtasks} {caps} {sourceName} oncomplete={oncompletesubtask} {onopenlink} {onopentask} {onblocktime} />
      </div>
    {/if}
  {/if}
</li>

<style>
  .task {
    position: relative;
    margin: 0 -8px;
    padding: var(--row-padding-y) 8px;
    min-height: var(--row-min-height);
    border-radius: var(--radius-control);
    transition: background-color 120ms ease;
  }

  .task:hover {
    background: var(--fill-hover);
  }

  /* Where the keyboard is: the arrow keys move this, and Space or Enter completes the task. */
  .task:focus {
    outline: none;
    background: var(--fill-hover);
    box-shadow: inset 0 0 0 1.5px var(--row-focus);
  }

  /* Left where it was while it is dragged to another day. */
  .task.dragging {
    opacity: 0.45;
  }

  /* The focus task: a short mark at its left edge. */
  .task.focus-task::before {
    position: absolute;
    top: 9px;
    bottom: 9px;
    left: 1px;
    width: 2px;
    border-radius: 1px;
    background: var(--focus-task-accent);
    content: "";
  }

  .task.editing,
  .task.editing:hover {
    margin-top: 3px;
    margin-bottom: 3px;
    padding: 9px 9px 9px;
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .line {
    position: relative;
    display: flex;
    gap: 10px;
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

  /* Opened, the whole name shows. */
  .open .content {
    display: block;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 9px;
    margin: 2px 0 0;
    font-size: var(--text-size-smaller);
    color: var(--text-2);
  }

  .meta > span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    white-space: nowrap;
  }

  .pending {
    color: var(--pending-mark);
  }

  .due.overdue {
    color: var(--overdue);
  }

  .project {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .found {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  /* Several sources shown: the dot that marks the task's source, and the dot between its name and the project's. */
  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  .place-separator {
    color: var(--text-3);
  }

  .label {
    padding: 0 6px;
    border-radius: 999px;
    background: var(--fill-hover);
  }

  .parent {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* A piece of the description, where a search found something in it. */
  .snippet {
    margin: 2px 0 0;
    overflow: hidden;
    font-size: var(--text-size-smaller);
    color: var(--text-3);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .more {
    margin: 0 -4px;
    padding: 0 4px;
    border-radius: 999px;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .more:hover,
  .more.open {
    background: var(--fill-hover);
    color: var(--text);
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
    background: var(--surface-popover);
    box-shadow:
      0 0 0 1px var(--hairline),
      0 2px 8px var(--shadow);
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

  /* While a task is dragged, the rows it passes over show no buttons. */
  :global(html.dragging-task) .task:hover .actions:not(.pinned) {
    opacity: 0;
    pointer-events: none;
  }

  :global(html.dragging-task) .task:hover {
    background: transparent;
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

  .action[aria-pressed="true"] {
    color: var(--focus-task-accent);
  }

  .chevron {
    transition: transform 140ms ease;
  }

  .chevron.flipped {
    transform: rotate(180deg);
  }

  .schedule {
    margin: 7px 0 2px var(--details-indent);
  }

  .action:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  @media (prefers-reduced-motion: reduce) {
    .chevron {
      transition: none;
    }
  }
</style>
