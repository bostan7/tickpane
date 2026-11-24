<script lang="ts">
  // The focus task, between the header and the list: its tick, its name (a
  // click shows it in the list), its project, and the timer. It is not one of
  // the rows the arrow keys move between; Tab reaches its buttons. Without a
  // task it shows only a running or paused timer, as "Focus time".
  import type { Capabilities, FocusTimer, SourceKind, TimerAction } from "../lib/backend";
  import { progress, timerLabel, type FocusLength } from "../lib/focus";
  import { shownLevel } from "../lib/source";
  import { colorOf, isCompletable, plainText, priorityLevel, type Project, type Task } from "../lib/todoist";
  import FocusTimerMenu from "./FocusTimerMenu.svelte";
  import Tick from "./Tick.svelte";

  let {
    task,
    project,
    caps,
    source,
    sourceName = "",
    where = null,
    timer,
    now,
    presets,
    custom,
    oncomplete,
    onopen,
    onstop,
    ontimer,
  }: {
    /** Null while only a timer is left. */
    task: Task | null;
    /** The task's project, where its source has projects. */
    project: Project | null;
    /** What the task's own source can do. */
    caps: Capabilities;
    /** Multi mode only: the task's source, whose mark shows before `where`. */
    source?: SourceKind;
    /** What the task's source is called, for its mark. */
    sourceName?: string;
    /** Multi mode only: where the task is, "Todoist · Work" or the source's name alone, in place of the project's name. */
    where?: string | null;
    timer: FocusTimer | null;
    /** The time the clock is read at, in Unix milliseconds; the widget moves it on once a second while the timer runs. */
    now: number;
    /** The lengths the timer menu offers. */
    presets: FocusLength[];
    /** What the timer menu's own lengths start with. */
    custom: FocusLength;
    oncomplete: () => void;
    /** Shows the task in the list, opened, with the keyboard on it. */
    onopen: () => void;
    /** Stops focusing: no focus task, and no timer. */
    onstop: () => void;
    ontimer: (action: TimerAction) => void;
  } = $props();

  const name = $derived(task ? plainText(task.content) : "Focus time");
  const level = $derived(task ? shownLevel(priorityLevel(task), caps) : 4);
  const running = $derived(timer !== null && timer.endsAt !== null);
  const label = $derived(timer ? timerLabel(timer, now) : "");
  /** How much of the phase is left, from 1 down to 0, for the line along the bottom. */
  const left = $derived(timer ? 1 - progress(timer, now) : 0);

  let menuOpen = $state(false);
  let opener = $state<HTMLButtonElement>();

  function closeMenu(back: boolean) {
    menuOpen = false;
    if (back) opener?.focus();
  }

  // A timer that has started needs no menu to start one.
  $effect(() => {
    if (timer !== null) menuOpen = false;
  });
</script>

<section class="focus-card" aria-label="Focus">
  <div class="line">
    {#if task}
      <Tick {level} label={name} completable={isCompletable(task)} {oncomplete} />
      <button class="name" type="button" title="Show “{name}” in the list" onclick={onopen}>{name}</button>
    {:else}
      <span class="name plain">{name}</span>
    {/if}
    <button class="small-button" type="button" aria-label="Stop focusing" title="Stop focusing" onclick={onstop}>
      <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
        <path d="M3 3l6 6M9 3l-6 6" />
      </svg>
    </button>
  </div>

  <div class="meta">
    {#if source && where !== null}
      <!-- Multi mode: the source's mark and name, then the project with its own dot. -->
      <span class="project" title={where}
        ><span class="source-mark" style:background="var(--source-{source})" role="img" aria-label={sourceName} title={sourceName}></span>{#if project}{sourceName}<span class="place-separator" aria-hidden="true">·</span><span class="dot" style:background={colorOf(project.color)}></span>{project.name}{:else}{where}{/if}</span
      >
    {:else if project}
      <span class="project" title={project.name}><span class="dot" style:background={colorOf(project.color)}></span>{project.name}</span>
    {/if}

    <div class="timer">
      {#if timer}
        <span class="clock" class:paused={!running} role="timer">{label}</span>
        {#if running}
          <button class="small-button" type="button" aria-label="Pause the timer" title="Pause" onclick={() => ontimer({ kind: "pause" })}>
            <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true">
              <path d="M4.2 2.8v6.4M7.8 2.8v6.4" />
            </svg>
          </button>
        {:else}
          <button class="small-button" type="button" aria-label="Resume the timer" title="Resume" onclick={() => ontimer({ kind: "resume" })}>
            <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" aria-hidden="true">
              <path d="M4 2.6 9.4 6 4 9.4Z" />
            </svg>
          </button>
        {/if}
        {#if running && timer.phase === "break"}
          <button class="small-button" type="button" aria-label="Skip the break" title="Skip the break" onclick={() => ontimer({ kind: "skipBreak" })}>
            <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M3 2.8 7 6 3 9.2Z" />
              <path d="M9.2 2.8v6.4" />
            </svg>
          </button>
        {/if}
        <button class="small-button" type="button" aria-label="Stop the timer" title="Stop the timer" onclick={() => ontimer({ kind: "stop" })}>
          <svg width="11" height="11" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" aria-hidden="true">
            <rect x="3.2" y="3.2" width="5.6" height="5.6" rx="1" />
          </svg>
        </button>
      {:else}
        <button
          class="start"
          type="button"
          aria-haspopup="menu"
          aria-expanded={menuOpen}
          title="Time a stretch of focus, with a break after it"
          data-timer-opener
          bind:this={opener}
          onclick={() => (menuOpen = !menuOpen)}
        >
          <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="8" cy="9" r="5" />
            <path d="M8 6.5V9l1.6 1.2M6.5 2h3" />
          </svg>
          Start timer
        </button>
        {#if menuOpen}
          <FocusTimerMenu {presets} {custom} onstart={(length) => ontimer({ kind: "start", workMinutes: length.work, breakMinutes: length.break })} onclose={closeMenu} />
        {/if}
      {/if}
    </div>
  </div>

  {#if timer}
    <div class="run-down" aria-hidden="true"><span class="left" class:break={timer.phase === "break"} style:--left={left}></span></div>
  {/if}
</section>

<style>
  .focus-card {
    position: relative;
    flex: none;
    margin: 0 12px 8px;
    padding: var(--focus-card-padding);
    border-radius: var(--radius-control);
    background: var(--focus-task-surface);
    box-shadow: inset 2px 0 0 var(--focus-task-accent);
  }

  .line {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }

  .name {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: transparent;
    font-weight: 600;
    line-height: 1.35;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: default;
  }

  button.name:hover {
    color: var(--focus-task-accent);
  }

  .name.plain {
    font-weight: 600;
    color: var(--text-2);
  }

  .meta {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 22px;
    margin-top: 2px;
    font-size: var(--text-size-smaller);
    color: var(--text-2);
  }

  .project {
    display: inline-flex;
    flex: 1;
    align-items: center;
    gap: 4px;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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

  .timer {
    position: relative;
    display: flex;
    flex: none;
    align-items: center;
    gap: 2px;
    margin-left: auto;
  }

  .clock {
    margin-right: 4px;
    font-variant-numeric: tabular-nums;
    color: var(--text);
  }

  .clock.paused {
    color: var(--text-2);
  }

  .small-button {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .line .small-button {
    margin: -1px -4px 0 0;
  }

  .small-button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .start {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border: 1px solid var(--hairline);
    border-radius: 999px;
    background: transparent;
    font-size: var(--text-size-smaller);
    color: var(--text-2);
    cursor: default;
  }

  .start:hover,
  .start[aria-expanded="true"] {
    background: var(--fill-hover);
    color: var(--text);
  }

  .name:focus-visible,
  .small-button:focus-visible,
  .start:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  /* Runs down as the phase does. */
  .run-down {
    position: absolute;
    right: 8px;
    bottom: 3px;
    left: 8px;
    height: var(--timer-line-height);
    overflow: hidden;
    border-radius: 999px;
    background: var(--timer-track);
  }

  .left {
    display: block;
    height: 100%;
    background: var(--timer-progress);
    transform: scaleX(var(--left));
    transform-origin: left;
    transition: transform 1s linear;
  }

  .left.break {
    opacity: 0.6;
  }

  @media (prefers-reduced-motion: reduce) {
    .left {
      transition: none;
    }
  }
</style>
