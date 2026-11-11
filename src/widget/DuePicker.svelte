<script lang="ts">
  import { untrack } from "svelte";
  import { formatDay, type Day } from "../lib/dates";
  import { addMonths, monthOf, monthWeeks, quickDay, type Month } from "../lib/edits";

  let {
    day,
    today,
    weekStart,
    onpick,
  }: {
    /** The day that is chosen now, or null for no date. */
    day: Day | null;
    today: Day;
    /** The day the calendar's weeks start on, 0 (Sunday) to 6. */
    weekStart: number;
    /** Called with the day the user picks, or null for "No date". */
    onpick: (day: Day | null) => void;
  } = $props();

  const tomorrow = $derived(quickDay("tomorrow", today));
  const nextWeek = $derived(quickDay("nextWeek", today));
  /** A chosen day that none of the quick buttons stands for. */
  const otherDay = $derived(day !== null && day !== today && day !== tomorrow && day !== nextWeek ? day : null);

  let calendarOpen = $state(false);
  let shown = $state<Month>(untrack(() => monthOf(day ?? today)));

  const weeks = $derived(monthWeeks(shown, weekStart));

  const monthFormat = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" });
  const longFormat = new Intl.DateTimeFormat(undefined, { weekday: "long", day: "numeric", month: "long", year: "numeric" });
  const narrowFormat = new Intl.DateTimeFormat(undefined, { weekday: "narrow" });
  // 4 January 1970 was a Sunday.
  const weekdayNames = $derived(Array.from({ length: 7 }, (_, index) => narrowFormat.format(new Date(1970, 0, 4 + ((weekStart + index) % 7)))));

  const dateOf = (value: Day) => new Date(Number(value.slice(0, 4)), Number(value.slice(5, 7)) - 1, Number(value.slice(8, 10)));

  let calendar = $state<HTMLDivElement>();

  function toggleCalendar() {
    calendarOpen = !calendarOpen;
    if (calendarOpen) shown = monthOf(day ?? today);
  }

  // The calendar opens downwards, which near the bottom of the list is out of sight.
  $effect(() => {
    const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (calendarOpen) calendar?.scrollIntoView({ block: "nearest", behavior: calm ? "auto" : "smooth" });
  });

  function pick(next: Day | null) {
    calendarOpen = false;
    onpick(next);
  }
</script>

<div class="picker">
  <div class="chips" role="group" aria-label="Due date">
    <button class="chip" type="button" aria-label="Due today" aria-pressed={day === today} onclick={() => pick(today)}>Today</button>
    <button class="chip" type="button" aria-label="Due tomorrow" aria-pressed={day === tomorrow} onclick={() => pick(tomorrow)}>Tomorrow</button>
    <button class="chip" type="button" aria-label="Due next week" aria-pressed={day === nextWeek} title={longFormat.format(dateOf(nextWeek))} onclick={() => pick(nextWeek)}>
      Next week
    </button>
    <button class="chip" class:chosen={otherDay !== null} type="button" aria-label="Pick a date" aria-expanded={calendarOpen} onclick={toggleCalendar}>
      {otherDay ? formatDay(otherDay, today) : "Pick date"}
      <svg class="chevron" class:open={calendarOpen} width="9" height="9" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M2.5 4.5 6 8l3.5-3.5" />
      </svg>
    </button>
    {#if day !== null}
      <button class="chip quiet" type="button" aria-label="No date" onclick={() => pick(null)}>No date</button>
    {/if}
  </div>

  {#if calendarOpen}
    <div class="calendar" bind:this={calendar}>
      <div class="month">
        <button class="step" type="button" aria-label="Previous month" onclick={() => (shown = addMonths(shown, -1))}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M7.5 2.5 4 6l3.5 3.5" />
          </svg>
        </button>
        <span class="month-name" aria-live="polite">{monthFormat.format(new Date(shown.year, shown.month - 1, 1))}</span>
        <button class="step" type="button" aria-label="Next month" onclick={() => (shown = addMonths(shown, 1))}>
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4.5 2.5 8 6 4.5 9.5" />
          </svg>
        </button>
      </div>
      <div class="grid">
        {#each weekdayNames as name, index (index)}
          <span class="weekday" aria-hidden="true">{name}</span>
        {/each}
        {#each weeks as week, row (row)}
          {#each week as slot, column (column)}
            {#if slot}
              <button
                class="day"
                class:today={slot === today}
                class:past={slot < today}
                type="button"
                data-day={slot}
                aria-label={longFormat.format(dateOf(slot))}
                aria-pressed={slot === day}
                onclick={() => pick(slot)}
              >
                {Number(slot.slice(8, 10))}
              </button>
            {:else}
              <span></span>
            {/if}
          {/each}
        {/each}
      </div>
    </div>
  {/if}
</div>

<style>
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 9px;
    border: 1px solid var(--hairline);
    border-radius: 999px;
    background: transparent;
    font-size: var(--text-size-small);
    line-height: 1.4;
    color: var(--text-2);
    white-space: nowrap;
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .chip:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .chip[aria-pressed="true"],
  .chip.chosen {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
    color: var(--accent);
  }

  .chip.quiet {
    border-color: transparent;
    color: var(--text-3);
  }

  .chip.quiet:hover {
    color: var(--text);
  }

  .chevron {
    transition: transform 140ms ease;
  }

  .chevron.open {
    transform: rotate(180deg);
  }

  .calendar {
    width: min(100%, 224px);
    margin-top: 8px;
    padding: 6px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-window);
    background: var(--surface-sunken);
  }

  .month {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-bottom: 4px;
  }

  .month-name {
    flex: 1;
    font-size: var(--text-size-small);
    font-weight: 600;
    text-align: center;
  }

  .step {
    display: grid;
    place-items: center;
    width: 24px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .step:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(7, 1fr);
    gap: 1px;
  }

  .weekday {
    padding: 2px 0;
    font-size: calc(var(--text-size-caption) - 0.5px);
    color: var(--text-3);
    text-align: center;
  }

  .day {
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-size: var(--text-size-small);
    font-variant-numeric: tabular-nums;
    cursor: default;
  }

  .day:hover {
    background: var(--fill-active);
  }

  .day.past {
    color: var(--text-3);
  }

  .day.today {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 70%, transparent);
    color: var(--accent);
  }

  .day[aria-pressed="true"] {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .chip:focus-visible,
  .step:focus-visible,
  .day:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
