<script lang="ts">
  // The small menu under the focus card's "Start timer": the lengths last
  // started with and the usual ones, and lengths of one's own. It is a menu,
  // so the list's keys leave it alone; Up and Down move between its items and
  // Esc closes it.
  import { onMount, tick, untrack } from "svelte";
  import { lengthProblem, parseMinutes, type FocusLength } from "../lib/focus";

  let {
    presets,
    custom,
    onstart,
    onclose,
  }: {
    /** The lengths offered, the ones last started with first. */
    presets: FocusLength[];
    /** What the fields of one's own lengths start with. */
    custom: FocusLength;
    onstart: (length: FocusLength) => void;
    /** `back` is true when the keyboard should go back to the button that opened the menu (Esc). */
    onclose: (back: boolean) => void;
  } = $props();

  let menu = $state<HTMLDivElement>();
  let choosing = $state(false);
  // The fields start with the lengths they are given; what is typed then is the user's.
  let workText = $state(untrack(() => String(custom.work)));
  let breakText = $state(untrack(() => String(custom.break)));
  let problem = $state<string | null>(null);
  let workField = $state<HTMLInputElement>();

  // Opened from the keyboard or the mouse, the keyboard goes to the first length.
  onMount(() => items()[0]?.focus());

  const items = () => [...(menu?.querySelectorAll<HTMLElement>("[role='menuitem']") ?? [])];

  function start(length: FocusLength) {
    onstart(length);
    onclose(false);
  }

  async function chooseOwn() {
    choosing = true;
    problem = null;
    await tick();
    workField?.focus();
    workField?.select();
  }

  function startOwn(event: SubmitEvent) {
    event.preventDefault();
    const work = parseMinutes(workText);
    // An empty break is no break.
    const rest = parseMinutes(breakText) ?? 0;
    problem = work == null || rest === undefined ? lengthProblem(Number.NaN, 0) : lengthProblem(work, rest);
    if (problem === null && work != null && rest !== undefined) start({ work, break: rest });
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      // Said to be dealt with, so that the same Esc does not also close the search or end a peek.
      event.preventDefault();
      onclose(true);
      return;
    }
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    if (event.target instanceof HTMLInputElement) return;
    const all = items();
    const at = all.indexOf(event.target as HTMLElement);
    event.preventDefault();
    const next = event.key === "ArrowDown" ? (at + 1) % all.length : (at - 1 + all.length) % all.length;
    all[next]?.focus();
  }

  function closeOnOutsidePress(event: PointerEvent) {
    const opener = (event.target as Element | null)?.closest("[data-timer-opener]");
    if (menu && !menu.contains(event.target as Node) && !opener) onclose(false);
  }

  const label = (length: FocusLength) => (length.break > 0 ? `${length.work} / ${length.break} min` : `${length.work} min, no break`);
</script>

<svelte:window onpointerdown={closeOnOutsidePress} />

<div class="menu" role="menu" aria-label="Start a timer" tabindex="-1" bind:this={menu} {onkeydown}>
  {#each presets as length (`${length.work}/${length.break}`)}
    <button class="item" type="button" role="menuitem" title="{length.work} minutes of focus{length.break > 0 ? `, then a ${length.break}-minute break` : ''}" onclick={() => start(length)}>
      {label(length)}
    </button>
  {/each}
  {#if choosing}
    <form class="own" onsubmit={startOwn} aria-label="Lengths of your own">
      <label class="length">
        <span>Focus</span>
        <input bind:this={workField} bind:value={workText} type="text" inputmode="numeric" aria-label="Focus minutes" autocomplete="off" spellcheck="false" />
        <span>min</span>
      </label>
      <label class="length">
        <span>Break</span>
        <input bind:value={breakText} type="text" inputmode="numeric" aria-label="Break minutes" autocomplete="off" spellcheck="false" />
        <span>min</span>
      </label>
      {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
      <button class="start" type="submit">Start</button>
    </form>
  {:else}
    <button class="item" type="button" role="menuitem" onclick={chooseOwn}>Custom…</button>
  {/if}
</div>

<style>
  .menu {
    position: absolute;
    z-index: 5;
    top: calc(100% + 4px);
    right: 0;
    display: flex;
    flex-direction: column;
    min-width: 150px;
    padding: 4px;
    border-radius: var(--radius-window);
    background: var(--surface-menu);
    box-shadow:
      0 0 0 1px var(--hairline-strong),
      0 6px 18px var(--shadow-strong);
  }

  .menu:focus {
    outline: none;
  }

  .item {
    padding: 5px 9px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-size: var(--text-size-small);
    text-align: left;
    white-space: nowrap;
    cursor: default;
  }

  .item:hover,
  .item:focus-visible {
    background: var(--fill-hover);
    outline: none;
  }

  .own {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 4px 5px 3px;
  }

  .length {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .length span:first-child {
    width: 38px;
  }

  .length input {
    width: 52px;
    padding: 3px 7px;
    font-size: var(--text-size-small);
    text-align: right;
  }

  .problem {
    max-width: 180px;
    margin: 0;
    font-size: var(--text-size-smaller);
    color: var(--overdue);
  }

  .start {
    align-self: flex-end;
    padding: 3px 12px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    font-size: var(--text-size-small);
    cursor: default;
  }

  .start:hover {
    background: var(--fill-active);
  }

  .start:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
