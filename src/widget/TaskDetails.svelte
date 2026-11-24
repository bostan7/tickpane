<script lang="ts">
  // What an opened task shows under its row: its description, its subtasks,
  // which are ticked off the way any task is, and a way to open it in the task
  // source. The description is the user's own text: it is put in as text
  // only, never as HTML, and its web addresses are buttons that ask the
  // backend to open them, which opens nothing but http and https.
  import { slide } from "svelte/transition";
  import { onMount } from "svelte";
  import { taskDescription, type Capabilities } from "../lib/backend";
  import { descriptionParts } from "../lib/description";
  import { openTargetName, repeatRule, shownLevel } from "../lib/source";
  import { isCompletable, plainText, priorityLevel, type Task } from "../lib/todoist";
  import type { SubtaskRow } from "../lib/views";
  import Tick from "./Tick.svelte";

  let {
    task,
    subtasks,
    caps,
    sourceName,
    oncomplete,
    onopenlink,
    onopentask,
    onblocktime,
  }: {
    task: Task;
    subtasks: SubtaskRow[];
    /** What the task's own source can do: what is shown here follows from it. */
    caps: Capabilities;
    /** What the task's own source is called, for "Open in …". */
    sourceName: string;
    /** Completes a subtask, with the usual Undo. */
    oncomplete: (task: Task) => void;
    onopenlink: (url: string) => void;
    onopentask: () => void;
    /** Opens the add box on an event for the task ("Add to calendar"); without it, the button does not show. */
    onblocktime?: () => void;
  } = $props();

  // A source whose descriptions come on demand is asked once, when the task is opened: the task's own source.
  let fetched = $state<{ state: "loading" } | { state: "done"; text: string } | { state: "failed"; reason: string }>({ state: "loading" });
  const onDemand = $derived(caps.descriptions === "onDemand");

  onMount(() => {
    if (!onDemand) return;
    let disposed = false;
    taskDescription(task.id, task.source).then(
      (text) => {
        if (!disposed) fetched = { state: "done", text: text ?? "" };
      },
      (reason) => {
        if (!disposed) fetched = { state: "failed", reason: typeof reason === "string" ? reason : "The description could not be read." };
      },
    );
    return () => (disposed = true);
  });

  const written = $derived(caps.descriptions === "none" ? "" : onDemand ? (fetched.state === "done" ? fetched.text : "") : (task.description ?? ""));
  const parts = $derived(descriptionParts(written));
  /** The rule of a repeating task, such as "every weekday 9:30", which the row only marks with an icon. */
  const repeats = $derived(repeatRule(task, caps));

  const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const leave = calm ? 0 : 150;

  /** A long description shows its first lines until it is asked for in full. */
  let whole = $state(false);
  let text = $state<HTMLElement>();
  let clipped = $state(false);

  $effect(() => {
    // Measured again whenever the text or the choice changes.
    void parts;
    void whole;
    clipped = text !== undefined && !whole && text.scrollHeight > text.clientHeight + 1;
  });
</script>

<div class="details" id="details-{task.id}">
  {#if onDemand && fetched.state === "loading"}
    <p class="quiet-line" role="status">Loading…</p>
  {:else if onDemand && fetched.state === "failed"}
    <p class="quiet-line problem" role="alert">{fetched.reason}</p>
  {/if}
  {#if parts.length > 0}
    <!-- On one line: the text keeps its own line breaks, and the template must add none. -->
    <p class="description" class:whole bind:this={text}>{#each parts as part, index (index)}{#if part.kind === "link"}<button class="link" type="button" role="link" title={part.url} onclick={() => onopenlink(part.url)}>{part.text}</button>{:else}{part.text}{/if}{/each}</p>
    {#if clipped || whole}
      <button class="quiet" type="button" onclick={() => (whole = !whole)}>{whole ? "Show less" : "Show all"}</button>
    {/if}
  {/if}

  {#if repeats}
    <p class="repeats">
      <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M2.5 8a5.5 5.5 0 0 1 9.6-3.6L13.5 6" />
        <path d="M13.5 2.5V6H10" />
        <path d="M13.5 8a5.5 5.5 0 0 1-9.6 3.6L2.5 10" />
        <path d="M2.5 13.5V10H6" />
      </svg>
      Repeats {repeats}
    </p>
  {/if}

  {#if subtasks.length > 0}
    <p class="heading">Subtasks <span class="count">{subtasks.length}</span></p>
    <ul class="subtasks">
      {#each subtasks as subtask (subtask.task.id)}
        <!-- A row the arrow keys reach like any other: Space or Enter completes it. -->
        <li
          class="subtask"
          data-row
          data-depth={1 + subtask.depth}
          data-task-id={subtask.task.id}
          tabindex="-1"
          style:--depth={subtask.depth}
          out:slide={{ duration: leave }}
        >
          <Tick level={shownLevel(priorityLevel(subtask.task), caps)} label={plainText(subtask.task.content)} completable={isCompletable(subtask.task)} oncomplete={() => oncomplete(subtask.task)} />
          <span class="name" title={plainText(subtask.task.content)}>{plainText(subtask.task.content)}</span>
          {#if subtask.due}
            <span class="due" class:overdue={subtask.due.overdue}>{subtask.due.text}</span>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  <div class="buttons">
    <button class="open" type="button" onclick={onopentask}>
      Open in {openTargetName(sourceName)}
      <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M9.5 2.5h4v4" />
        <path d="M13.5 2.5 7.5 8.5" />
        <path d="M12 9.5V12a1.5 1.5 0 0 1-1.5 1.5h-6A1.5 1.5 0 0 1 3 12V6a1.5 1.5 0 0 1 1.5-1.5H7" />
      </svg>
    </button>
    {#if onblocktime}
      <button class="open quiet-button" type="button" title="Block time for this task in Google Calendar" onclick={onblocktime}>
        <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <rect x="2.5" y="3.5" width="11" height="10" rx="2" />
          <path d="M2.5 6.5h11M5.5 2v3M10.5 2v3M8 8.5v3M6.5 10h3" />
        </svg>
        Add to calendar
      </button>
    {/if}
  </div>
</div>

<style>
  .details {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    margin: 7px 0 2px var(--details-indent);
    padding: 8px 10px 9px;
    border-radius: var(--radius-control);
    background: var(--details-surface);
    box-shadow: inset 0 0 0 1px var(--details-edge);
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .description {
    display: -webkit-box;
    max-width: 100%;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    color: var(--text);
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 12;
    line-clamp: 12;
    /* The user's own words, worth copying. */
    user-select: text;
    -webkit-user-select: text;
  }

  .description.whole {
    display: block;
  }

  .link {
    display: inline;
    padding: 0;
    border: 0;
    background: transparent;
    font: inherit;
    color: var(--link);
    text-align: left;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--link) 45%, transparent);
    text-underline-offset: 2px;
    overflow-wrap: anywhere;
    cursor: pointer;
  }

  .link:hover {
    color: var(--link-hover);
    text-decoration-color: currentColor;
  }

  .quiet-line {
    margin: 0;
    color: var(--text-3);
  }

  .quiet-line.problem {
    color: var(--overdue);
  }

  .repeats {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    margin: 0;
  }

  .heading {
    margin: 2px 0 0;
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  .count {
    font-weight: 400;
  }

  .subtasks {
    align-self: stretch;
    margin: -2px -6px 0;
    padding: 0;
    list-style: none;
  }

  .subtask {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 4px 6px 4px calc(6px + var(--depth, 0) * var(--subtask-step));
    border-radius: var(--radius-control);
    font-size: var(--text-size);
    color: var(--text);
  }

  .subtask:hover {
    background: var(--fill-hover);
  }

  .subtask:focus {
    outline: none;
    background: var(--fill-hover);
    box-shadow: inset 0 0 0 1.5px var(--row-focus);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .due {
    flex: none;
    font-size: var(--text-size-smaller);
    color: var(--text-2);
  }

  .due.overdue {
    color: var(--overdue);
  }

  .open,
  .quiet {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    font-size: var(--text-size-small);
    color: var(--text);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
  }

  /* Beside the main button, without its fill. */
  .open.quiet-button {
    border-color: transparent;
    background: transparent;
    color: var(--text-2);
  }

  .open.quiet-button:hover {
    color: var(--text);
  }

  .quiet {
    margin-top: -2px;
    padding: 1px 6px;
    border-color: transparent;
    background: transparent;
    color: var(--text-2);
  }

  .open:hover,
  .quiet:hover {
    background: var(--fill-active);
  }

  .link:focus-visible,
  .open:focus-visible,
  .quiet:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
