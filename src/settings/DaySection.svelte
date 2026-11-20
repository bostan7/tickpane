<script lang="ts">
  // The "Day at a glance" block of the settings: the morning summary (a
  // quiet notification once a day with what today holds, shown by
  // src-tauri/src/summary.rs) and its time, and the done history that the
  // week over Done today is drawn from, which can be cleared here. Like
  // every setting, a change takes effect at once and what shows is what
  // comes back from the backend.
  import { onMount } from "svelte";
  import { clearDoneHistory, setMorningSummary, testMorningSummary, type UiState } from "../lib/backend";
  import { minutesToTime, timeToMinutes } from "../lib/summary";
  import Toggle from "./Toggle.svelte";

  let { ui }: { ui: UiState } = $props();

  const time = $derived(minutesToTime(ui.morningSummaryMinutes));

  /** Said for a moment after "Show it now". */
  let sent = $state(false);
  let sentTimer: ReturnType<typeof setTimeout> | undefined;
  /** "Clear history" was pressed once, and the question is up. */
  let asking = $state(false);
  let clearing = $state(false);
  let cleared = $state(false);
  let error = $state<string | null>(null);

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  onMount(() => () => clearTimeout(sentTimer));

  function switchSummary(enabled: boolean) {
    error = null;
    setMorningSummary(enabled, ui.morningSummaryMinutes).catch((reason) => (error = messageOf(reason)));
  }

  /** A time the field does not hold whole (cleared, say) is not sent: the field goes back to the time in force. */
  function changeTime(event: Event) {
    const field = event.currentTarget as HTMLInputElement;
    const minutes = timeToMinutes(field.value);
    if (minutes === null) {
      field.value = time;
      return;
    }
    if (minutes === ui.morningSummaryMinutes) return;
    error = null;
    setMorningSummary(ui.morningSummary, minutes).catch((reason) => (error = messageOf(reason)));
  }

  function showNow() {
    error = null;
    testMorningSummary().catch((reason) => (error = messageOf(reason)));
    sent = true;
    clearTimeout(sentTimer);
    sentTimer = setTimeout(() => (sent = false), 6000);
  }

  async function clear() {
    if (clearing) return;
    clearing = true;
    error = null;
    try {
      await clearDoneHistory();
      cleared = true;
    } catch (reason) {
      error = messageOf(reason);
    } finally {
      clearing = false;
      asking = false;
    }
  }

  function ask() {
    cleared = false;
    asking = true;
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key === "Escape" && asking && !clearing) {
      event.stopPropagation();
      asking = false;
    }
  }
</script>

<section aria-labelledby="day-heading">
  <h2 id="day-heading">Day at a glance</h2>
  <div class="row switch">
    <div>
      <p class="name">Morning summary</p>
      <p class="note">A quiet notification once a day with what today holds. If the PC is off at that time, it comes when it starts, up to four hours later.</p>
    </div>
    <Toggle checked={ui.morningSummary} label="Morning summary" onchange={switchSummary} />
  </div>
  <div class="row">
    <label class="name" for="summary-time">Time</label>
    <input id="summary-time" type="time" value={time} disabled={!ui.morningSummary} onchange={changeTime} />
    <button class="button" type="button" disabled={!ui.morningSummary} onclick={showNow}>{sent ? "Sent" : "Show it now"}</button>
  </div>

  <div class="row switch history">
    <div>
      <p class="name">Done history</p>
      <p class="note">Kept on this PC only, for the week over Done today and the streak. It is not in backups.</p>
    </div>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="clear" onkeydown={onKeydown}>
      {#if asking}
        <span class="ask" role="group" aria-label="Clear the done history">
          <span class="question">Clear the history?</span>
          <button class="button danger" type="button" disabled={clearing} onclick={() => void clear()}>{clearing ? "Clearing…" : "Yes"}</button>
          <button class="button" type="button" disabled={clearing} onclick={() => (asking = false)}>No</button>
        </span>
      {:else}
        <button class="button" type="button" onclick={ask}>{cleared ? "Cleared" : "Clear history"}</button>
      {/if}
    </div>
  </div>
  {#if error}<p class="note error" role="alert">{error}</p>{/if}
</section>

<style>
  /* The settings page's "section + section" gap and heading style do not reach
     this component's section; it sits between two of the page's own, so it
     keeps the same gap on both sides itself. */
  section {
    margin: 18px 0;
  }

  h2 {
    margin: 0 0 9px;
    padding-bottom: 5px;
    border-bottom: 1px solid var(--hairline);
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  p {
    margin: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 92px auto minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    min-height: 34px;
  }

  /* A label with its explanation on the left, a switch or a button on the right. */
  .row.switch {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    padding: 6px 0;
  }

  .row.switch > :last-child {
    margin-top: 1px;
  }

  .row.history {
    margin-top: 6px;
  }

  .note {
    margin-top: 2px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .note.error {
    color: var(--overdue);
  }

  input[type="time"] {
    width: 7.5em;
    padding: 4px 8px;
  }

  input[type="time"]:disabled,
  .button:disabled {
    opacity: 0.45;
  }

  .row > .button {
    justify-self: start;
  }

  .clear {
    display: flex;
    justify-content: flex-end;
  }

  .ask {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 6px;
  }

  .question {
    font-size: var(--text-size-small);
    color: var(--text);
  }

  .button {
    flex: none;
    padding: 5px 11px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .button:hover:not(:disabled) {
    background: var(--fill-active);
  }

  .button.danger {
    border-color: color-mix(in srgb, var(--overdue) 55%, transparent);
    color: var(--overdue);
  }

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
