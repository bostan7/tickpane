<script lang="ts">
  // The list of what was completed today, shown in place of the tasks. Each
  // completion has its time and, when it can be taken back from here, a
  // Restore button; the backend shows the task again at once and tells
  // Todoist. Esc closes the list (handled by the widget, which layers Esc).
  // Over it, a strip of the last seven days from the done history kept on
  // this PC (src/lib/history.ts): a day's button shows that day's list,
  // which for an earlier day is only to read.
  import { onMount } from "svelte";
  import type { DoneHistory, SourceKind } from "../lib/backend";
  import type { Day } from "../lib/dates";
  import type { DoneRow } from "../lib/done";
  import { barShare, doneHeading, historyRows, nothingDone, streakLabel, weekDayTitle, weekTop, type WeekDay } from "../lib/history";
  import { colorOf, type Project } from "../lib/todoist";
  import { projectOfTask, whereLabel, type ViewOptions } from "../lib/views";

  interface Props {
    rows: DoneRow[];
    projects: Project[];
    /** Where the list comes from, when it is not simply the service's own. */
    note: string | null;
    /** What a source is called; without a kind, the default source. Each row names its own. */
    nameOf: (kind: SourceKind | null) => string;
    /** What the views know of the shown sources: in multi mode each row shows its source's mark and "Todoist · Work". */
    options?: ViewOptions;
    /** The seven days ending today, oldest first; empty shows no strip. */
    week?: WeekDay[];
    /** Days in a row with a completion. */
    streak?: number;
    /** The done history, for an earlier day's list. */
    history?: DoneHistory | null;
    today: Day;
    /** The shown sources: an earlier completion names its project only when it was made in one of them. */
    shown?: readonly SourceKind[];
    onrestore: (row: DoneRow) => void;
    onclose: () => void;
  }

  let { rows, projects, note, nameOf, options = {}, week = [], streak = 0, history = null, today, shown: sources = [], onrestore, onclose }: Props = $props();

  /** The day whose list shows; null is today, which is where it opens. */
  let selected = $state<Day | null>(null);
  /** Today, or the chosen day while it is still in the week. */
  const shown = $derived(selected !== null && selected !== today && week.some((each) => each.day === selected) ? selected : today);
  const showingToday = $derived(shown === today);
  const earlier = $derived(showingToday ? [] : historyRows(history, shown, sources));
  /** Several sources are shown: each row says which one it was done in. */
  const multi = $derived(options.multi ?? false);
  const top = $derived(weekTop(week));
  const streakText = $derived(streakLabel(streak));

  /** Restores asked for, so that a second click does not ask again while the first is on its way. */
  let asked = $state<string[]>([]);
  let closeButton = $state<HTMLButtonElement>();

  /** The project a completion was in, among its own source's projects. */
  const projectOf = (id: string | null, source: SourceKind | null) => projectOfTask(projects, { project_id: id, source: source ?? undefined });

  function restore(row: DoneRow) {
    if (asked.includes(row.key)) return;
    asked = [...asked, row.key];
    onrestore(row);
  }

  // A row that comes back after a failed restore can be tried again.
  $effect(() => {
    const keys = new Set(rows.map((row) => row.key));
    if (asked.some((key) => !keys.has(key))) asked = asked.filter((key) => keys.has(key));
  });

  // Opened from the keyboard (during a peek, say), the keyboard comes along.
  onMount(() => {
    if (document.activeElement?.closest("footer")) closeButton?.focus();
  });
</script>

<!-- Multi mode: where a completion was made, its source's mark and "Todoist · Work" (or the source's name alone), with the project's own dot. A source not shown now (an earlier day's) is named all the same. -->
{#snippet place(project: Project | null, source: SourceKind | null)}
  {#if source}
    {@const name = nameOf(source)}
    {@const label = whereLabel(project, source, options) ?? name}
    <span class="source-mark" style:background="var(--source-{source})" role="img" aria-label={name} title={name}></span>
    {#if project}
      <span class="source-name">{name}</span><span class="place-separator" aria-hidden="true">·</span>
      <span class="dot" style:background={colorOf(project.color)}></span><span class="project" title={label}>{project.name}</span>
    {:else}
      <span class="project" title={label}>{label}</span>
    {/if}
  {:else if project}
    <span class="dot" style:background={colorOf(project.color)}></span><span class="project">{project.name}</span>
  {/if}
{/snippet}

<section class="done" aria-labelledby="done-title">
  <header class="done-head">
    <h2 id="done-title">{doneHeading(shown, today)}</h2>
    <span class="count">{showingToday ? rows.length : earlier.length}</span>
    <button class="close" type="button" aria-label="Back to the tasks" title="Back to the tasks (Esc)" bind:this={closeButton} onclick={onclose}>
      <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
        <path d="M3 3l6 6M9 3l-6 6" />
      </svg>
    </button>
  </header>

  {#if week.length > 0}
    <div class="week" role="group" aria-label="The last seven days">
      {#each week as each (each.day)}
        {@const share = barShare(each.count, top)}
        <button
          class="day"
          class:today={each.isToday}
          type="button"
          aria-pressed={each.day === shown}
          aria-label={weekDayTitle(each)}
          title={weekDayTitle(each)}
          onclick={() => (selected = each.day)}
        >
          <span class="bar" aria-hidden="true"><span class="fill" style:height={each.count > 0 ? `max(2px, ${share * 100}%)` : "0"}></span></span>
          <span class="day-count" class:none={each.count === 0} aria-hidden="true">{each.count}</span>
          <span class="letter" aria-hidden="true">{each.letter}</span>
        </button>
      {/each}
    </div>
    {#if streakText}<p class="streak">{streakText}</p>{/if}
  {/if}

  {#if !showingToday}
    <!-- An earlier day, from the history on this PC: to read, not to restore. -->
    {#if earlier.length === 0}
      <p class="empty">{nothingDone(shown, today)}</p>
    {:else}
      <ul class="done-rows">
        {#each earlier as row (row.key)}
          {@const project = projectOf(row.projectId, row.source)}
          <li class="done-row">
            <svg class="mark" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <circle cx="8" cy="8" r="6.2" />
              <path d="M5.3 8.2l1.8 1.8 3.6-3.9" />
            </svg>
            <span class="text">
              <span class="name" title={row.name}>{row.name}</span>
              <span class="meta">
                <span class="time">{row.time}</span>
                {#if multi}{@render place(project, row.source)}{:else if project}<span class="dot" style:background={colorOf(project.color)}></span><span class="project">{project.name}</span>{/if}
              </span>
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  {:else if rows.length === 0}
    <p class="empty">{nothingDone(today, today)}</p>
  {:else}
    <ul class="done-rows">
      {#each rows as row (row.key)}
        {@const project = projectOf(row.projectId, row.source)}
        {@const sourceName = nameOf(row.source)}
        <li class="done-row">
          <svg class="mark" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="8" cy="8" r="6.2" />
            <path d="M5.3 8.2l1.8 1.8 3.6-3.9" />
          </svg>
          <span class="text">
            <span class="name" title={row.name}>{row.name}</span>
            <span class="meta">
              <span class="time">{row.time}</span>
              {#if multi}{@render place(project, row.source)}{:else if project}<span class="dot" style:background={colorOf(project.color)}></span><span class="project">{project.name}</span>{/if}
              {#if row.repeats}<span class="repeats">repeats</span>{/if}
            </span>
          </span>
          {#if row.noRestore}
            <span class="elsewhere" title={row.noRestore}>In {sourceName}</span>
          {:else}
            <button class="restore" type="button" disabled={asked.includes(row.key)} title="Bring it back as not done, in {sourceName} too" onclick={() => restore(row)}>Restore</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if note && showingToday}<p class="note">{note}</p>{/if}
</section>

<style>
  .done {
    padding-bottom: 4px;
  }

  .done-head {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0 0 4px;
    padding: 4px 0;
    border-bottom: 1px solid var(--hairline);
  }

  h2 {
    margin: 0;
    font-size: var(--text-size-small);
    font-weight: 600;
    color: var(--text-2);
  }

  .count {
    flex: 1;
    font-size: var(--text-size-small);
    color: var(--text-3);
  }

  .close {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .close:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .empty {
    margin: 0;
    padding: 18px 0 8px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    text-align: center;
  }

  .done-rows {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .done-row {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 5px 0;
  }

  .done-row + .done-row {
    border-top: 1px solid var(--done-edge);
  }

  .mark {
    flex: none;
    color: var(--done-mark);
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .name {
    overflow: hidden;
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-size: var(--text-size-caption);
    color: var(--text-3);
    white-space: nowrap;
  }

  /* The project's name gives way first; the time never wraps. */
  .time {
    flex: none;
  }

  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
  }

  .project {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Several sources shown: the dot that marks a completion's source, its name, and the dot before the project's. */
  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  .source-name,
  .place-separator {
    flex: none;
  }

  .repeats {
    flex: none;
  }

  .restore {
    flex: none;
    padding: 2px 9px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--done-surface);
    font-size: var(--text-size-small);
    color: var(--accent);
    cursor: default;
  }

  .restore:hover:not(:disabled) {
    background: var(--fill-hover);
  }

  .restore:disabled {
    opacity: 0.45;
  }

  .elsewhere {
    flex: none;
    font-size: var(--text-size-caption);
    color: var(--text-3);
  }

  .note {
    margin: 8px 0 0;
    font-size: var(--text-size-caption);
    color: var(--warn);
  }

  /* The last seven days: a bar each, scaled to the week's highest count. */
  .week {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 4px;
    margin: 2px 0 4px;
  }

  .day {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    min-width: 0;
    padding: 4px 0 3px;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    font-size: var(--text-size-caption);
    line-height: 1.15;
    color: var(--text-3);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .day:hover {
    background: var(--fill-hover);
    color: var(--text-2);
  }

  .day[aria-pressed="true"] {
    background: var(--fill-active);
    color: var(--text);
  }

  .bar {
    display: flex;
    align-items: flex-end;
    width: 8px;
    height: var(--week-bar-height);
    overflow: hidden;
    border-radius: 3px;
    background: var(--week-bar-track);
  }

  .fill {
    width: 100%;
    border-radius: 3px;
    background: var(--week-bar);
  }

  .day-count {
    font-variant-numeric: tabular-nums;
  }

  .day-count.none {
    opacity: 0.6;
  }

  .today .letter {
    font-weight: 600;
  }

  .streak {
    margin: 0 0 4px;
    font-size: var(--text-size-caption);
    color: var(--text-2);
    text-align: center;
  }

  .close:focus-visible,
  .day:focus-visible,
  .restore:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
