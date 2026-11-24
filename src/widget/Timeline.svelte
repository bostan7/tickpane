<script lang="ts">
  // The Timeline view: today laid out by time, inside the widget's list. The
  // Overdue list as Today shows it, an "All day" part, then the axis: each
  // event and task with a time at its start, a dot on a thin line, the free
  // time between them and a line where now is. Tasks are drawn by the
  // widget's own task row (passed in as a snippet), so ticking, editing, the
  // details, D, F, dragging and the keys all work as in every other view;
  // events by the same row as in Today, with the same ways of changing,
  // deleting and dragging them. The layout is src/lib/timeline.ts.
  import type { Snippet } from "svelte";
  import type { CalendarEvent, EventEdit } from "../lib/backend";
  import type { Day } from "../lib/dates";
  import { safeColor, type EventRow as EventRowModel } from "../lib/events";
  import { buildTimeline, freeLabel, gapParts, hasDayPeriod } from "../lib/timeline";
  import type { Task } from "../lib/todoist";
  import type { Row, SearchRow, ViewModel } from "../lib/views";
  import EventRow from "./EventRow.svelte";
  import MoveOverdue from "./MoveOverdue.svelte";

  let {
    model,
    events,
    today,
    now,
    timesOfDay,
    taskRow,
    eventOpen,
    ontoggleevent,
    onopenlink,
    onmoveoverdue,
    readOnlyReasonOf = () => null,
    onchangeevent,
    ondeleteevent,
    draggingEvent = null,
  }: {
    /** What `buildView` gives for the Timeline, which is Today's model. */
    model: ViewModel;
    /** The calendar's events; those of today are shown. */
    events: readonly CalendarEvent[];
    today: Day;
    now: Date;
    /** The source has times of day; without, every task is in the all-day part. */
    timesOfDay: boolean;
    /** The widget's task row. */
    taskRow: Snippet<[Row, SearchRow | null]>;
    /** The event whose details are open, by key. */
    eventOpen: string | null;
    ontoggleevent: (key: string) => void;
    onopenlink: (url: string) => void;
    /** Moves every overdue task to today, once asked (MoveOverdue asks). */
    onmoveoverdue: (tasks: Task[]) => Promise<void>;
    /** Why an event cannot be changed here, for its details; null for one that can. */
    readOnlyReasonOf?: (event: CalendarEvent) => string | null;
    /** Sends a change made in an event's details. Rejects with a message for the user. */
    onchangeevent?: (event: CalendarEvent, edit: EventEdit) => Promise<void>;
    /** Delete was pressed in an event's details. */
    ondeleteevent?: (event: CalendarEvent) => void;
    /** The key of the event being dragged to another day, while one is. */
    draggingEvent?: string | null;
  } = $props();

  const line = $derived(buildTimeline(model, events, today, now, { timesOfDay }));
  const hasAllDay = $derived(line.allDayEvents.length > 0 || line.allDayTasks.length > 0);
  /** Times written "10:00 AM" (a 12-hour clock) need a wider column than "10:00", or they break onto two lines. */
  const wideTimes = $derived(line.timed.some((item) => hasDayPeriod(item.start)));
</script>

<!-- An event, as the widget's other lists show it: opened, changed, deleted and dragged the same way. -->
{#snippet eventRow(row: EventRowModel)}
  <EventRow
    {row}
    {today}
    open={eventOpen === row.key}
    ontoggle={() => ontoggleevent(row.key)}
    {onopenlink}
    readOnlyReason={readOnlyReasonOf(row.event)}
    onchange={onchangeevent ? (edit) => onchangeevent(row.event, edit) : undefined}
    ondelete={ondeleteevent ? () => ondeleteevent(row.event) : undefined}
    draggable={row.event.editable}
    dragging={draggingEvent === row.key}
  />
{/snippet}

<!-- The line that says where now is; its time is in its text, so screen readers are spared a second clock. -->
{#snippet nowLine()}
  <div class="now" aria-hidden="true">
    <span class="now-dot"></span>
    <span class="now-mark"><span class="now-label">{line.nowLabel}</span><span class="now-rule"></span></span>
  </div>
{/snippet}

{#if line.overdue.length > 0}
  <section class="group overdue">
    <h2 class="group-head with-action">
      <span class="group-title">Overdue</span>
      <span class="count">{line.overdue.length}</span>
      <MoveOverdue count={line.overdue.length} onmove={() => onmoveoverdue(line.overdue.map((each) => each.task))} />
    </h2>
    <ul class="rows">
      {#each line.overdue as row (`${row.task.source ?? ""}|${row.task.id}`)}
        {@render taskRow(row, null)}
      {/each}
    </ul>
  </section>
{/if}

{#if hasAllDay}
  <section class="group">
    <h2 class="group-head"><span class="group-title">All day</span></h2>
    {#if line.allDayEvents.length > 0}
      <!-- Calendar events: reached with Tab, never counted. -->
      <ul class="rows events">
        {#each line.allDayEvents as event (event.key)}
          {@render eventRow(event)}
        {/each}
      </ul>
    {/if}
    {#if line.allDayTasks.length > 0}
      <ul class="rows">
        {#each line.allDayTasks as row (`${row.task.source ?? ""}|${row.task.id}`)}
          {@render taskRow(row, null)}
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<section class="group">
  {#if line.timed.length === 0}
    <p class="quiet">No times today</p>
  {:else}
    <div class="axis" class:ends-now={line.nowIndex === line.timed.length} class:wide-times={wideTimes}>
      <ol class="slots" aria-label="Today by time">
        {#each line.timed as item, index (item.key)}
          {@const nowHere = index === line.nowIndex}
          {@const parts = gapParts(item, nowHere, line.now)}
          {@const free = freeLabel(item)}
          <li class="slot" class:past={item.past}>
            {#if parts.top > 0}
              <div class="free" style:height="{parts.top}px">{#if parts.label === "top"}<span class="free-label">{free}</span>{/if}</div>
            {/if}
            {#if nowHere}{@render nowLine()}{/if}
            {#if parts.bottom > 0}
              <div class="free" style:height="{parts.bottom}px">{#if parts.label === "bottom"}<span class="free-label">{free}</span>{/if}</div>
            {/if}
            <div class="item">
              <span class="time">
                <span>{item.start}</span>
                <!-- An event that runs into tomorrow says so in its own chip. -->
                {#if item.end && !item.continues}<span class="end">{item.end}</span>{/if}
              </span>
              <!-- The event's calendar colour once it is known to be #rrggbb; otherwise the skin's accents. -->
              <span class="dot" class:event={item.kind === "event"} style:background={item.kind === "event" ? safeColor(item.event.event.color) : null}></span>
              <ul class="rows" class:events={item.kind === "event"}>
                {#if item.kind === "task"}
                  {@render taskRow(item.row, null)}
                {:else}
                  {@render eventRow(item.event)}
                {/if}
              </ul>
            </div>
          </li>
        {/each}
      </ol>
      {#if line.nowIndex === line.timed.length}{@render nowLine()}{/if}
    </div>
  {/if}
</section>

{#if model.total === 0}
  <!-- Events stand in for an empty list of tasks: said small, as Today says it. -->
  <p class="quiet">{model.emptyMessage}</p>
{/if}

<style>
  .group + .group {
    margin-top: 10px;
  }

  .group-head {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    margin: 0 0 2px;
    padding: 4px 0;
    border-bottom: 1px solid var(--hairline);
    font-size: var(--text-size-small);
    font-weight: 600;
    color: var(--text-2);
  }

  .overdue > .group-head {
    color: var(--overdue);
  }

  /* A heading with a control at its end: on a narrow widget the control goes to a line of its own. */
  .group-head.with-action {
    flex-wrap: wrap;
    row-gap: 2px;
  }

  .group-title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .with-action .group-title {
    flex: none;
  }

  .count {
    flex: none;
    font-weight: 400;
    color: var(--text-3);
  }

  .with-action .count {
    flex: 1;
  }

  .rows {
    display: flex;
    flex-direction: column;
    gap: var(--row-gap);
    min-width: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /* Calendar events sit above the tasks of the all-day part, a little apart from them. */
  .group > .rows.events {
    margin-bottom: 4px;
  }

  .quiet {
    margin: 6px 0 0;
    font-size: var(--text-size-small);
    color: var(--text-3);
  }

  /* The axis: a thin line through the dots, from the first item to the last
     (or to the now line after them). */
  .axis {
    --dot-column: 16px;
    position: relative;
    padding-top: 2px;
  }

  .axis::before {
    position: absolute;
    top: calc(var(--row-padding-y) + 8px);
    bottom: calc(var(--row-padding-y) + 8px);
    left: calc(var(--timeline-gutter) + var(--dot-column) / 2);
    width: 1px;
    background: var(--timeline-line);
    content: "";
  }

  /* "10:00 AM" is about 46px at the caption size, against 31px for "10:00". */
  .axis.wide-times {
    --timeline-gutter: var(--timeline-gutter-wide);
  }

  /* Ending with the now line, the line runs down to its dot. */
  .axis.ends-now::before {
    bottom: 8px;
  }

  .slots {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .item,
  .now {
    display: grid;
    grid-template-columns: var(--timeline-gutter) var(--dot-column) minmax(0, 1fr);
    align-items: start;
  }

  /* Lined up with the first line of the row beside it. */
  .time {
    display: flex;
    flex-direction: column;
    padding: var(--row-padding-y) 2px 0 0;
    font-size: var(--text-size-caption);
    font-variant-numeric: tabular-nums;
    line-height: calc(var(--text-size) * 1.4);
    color: var(--timeline-time);
    text-align: right;
    white-space: nowrap;
  }

  .end {
    line-height: 1.2;
    opacity: 0.75;
  }

  .dot {
    position: relative;
    justify-self: center;
    width: var(--timeline-dot-size);
    height: var(--timeline-dot-size);
    margin-top: calc(var(--row-padding-y) + var(--text-size) * 0.7 - var(--timeline-dot-size) / 2);
    border-radius: 50%;
    background: var(--timeline-task-dot);
  }

  .dot.event {
    background: var(--event-accent);
  }

  /* The rows' hover surface reaches 8px to the left; this keeps it clear of the dot. */
  .item > .rows {
    padding-left: 6px;
  }

  .past .time,
  .past .dot {
    opacity: 0.5;
  }

  .free {
    display: flex;
    align-items: center;
    min-width: 0;
    padding-left: calc(var(--timeline-gutter) + var(--dot-column) + 6px);
  }

  .free-label {
    overflow: hidden;
    font-size: var(--text-size-caption);
    color: var(--timeline-free);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .now {
    align-items: center;
    margin: 1px 0;
  }

  .now-dot {
    position: relative;
    grid-column: 2;
    justify-self: center;
    width: var(--timeline-dot-size);
    height: var(--timeline-dot-size);
    border-radius: 50%;
    background: var(--timeline-now);
  }

  /* The label, then the rule to the edge. */
  .now-mark {
    display: flex;
    grid-column: 3;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding-left: 6px;
  }

  .now-label {
    flex: none;
    font-size: var(--text-size-caption);
    font-weight: 600;
    line-height: 1.3;
    color: var(--timeline-now);
    white-space: nowrap;
  }

  .now-rule {
    flex: 1;
    height: 1px;
    background: var(--timeline-now);
  }
</style>
