<script lang="ts">
  // One calendar event in a day's list: its time chip (or "All day"), a dot in
  // its calendar's colour and its title. It is never ticked, and it is not one
  // of the rows the arrow keys move between (it is reached with Tab). A click
  // opens its details under it, where an event Tickpane may change can be
  // edited or deleted. With `draggable`, a press on the line that moves drags
  // the event to another day (see drag.ts): the line carries
  // `data-drag-handle`, and the row `data-event-key`.
  import { slide } from "svelte/transition";
  import type { EventEdit } from "../lib/backend";
  import type { Day } from "../lib/dates";
  import type { EventRow } from "../lib/events";
  import EventDetails from "./EventDetails.svelte";

  let {
    row,
    today,
    open,
    ontoggle,
    onopenlink,
    readOnlyReason = null,
    onchange,
    ondelete,
    draggable = false,
    dragging = false,
  }: {
    row: EventRow;
    today: Day;
    /** Its details show under it. */
    open: boolean;
    ontoggle: () => void;
    onopenlink: (url: string) => void;
    /** Why the event cannot be changed here, for its details; null for an editable one. */
    readOnlyReason?: string | null;
    /** Sends a change made in its details. Rejects with a message for the user. */
    onchange?: (edit: EventEdit) => Promise<void>;
    /** Delete was pressed in its details. */
    ondelete?: () => void;
    /** The event may be dragged to another day: give it only for an editable event. */
    draggable?: boolean;
    /** The event is being dragged to another day. */
    dragging?: boolean;
  } = $props();

  const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const leave = calm ? 0 : 150;
</script>

<li class="event" class:open class:past={row.past} class:tentative={row.tentative} class:dragging data-event-key={row.key}>
  <button
    class="line"
    type="button"
    data-drag-handle={draggable && row.event.editable ? "" : undefined}
    aria-expanded={open}
    aria-controls={open ? `event-${row.key}` : undefined}
    title={open ? "Close" : `${row.title}${row.tentative ? " (tentative)" : ""}`}
    onclick={ontoggle}
  >
    <span class="dot" style:background={row.color}></span>
    <span class="chip">{row.chip}</span>
    <span class="title">{row.title}</span>
    {#if row.tentative}<span class="maybe">tentative</span>{/if}
  </button>

  {#if open}
    <div transition:slide={{ duration: leave }}>
      <EventDetails event={row.event} {today} onclose={ontoggle} {onopenlink} {readOnlyReason} {onchange} {ondelete} />
    </div>
  {/if}
</li>

<style>
  .event {
    margin: 0 -8px 2px;
    padding: 0 8px;
    border-radius: var(--radius-control);
    background: var(--event-surface);
    transition: background-color 120ms ease;
    list-style: none;
  }

  .event:hover,
  .event.open {
    background: var(--event-hover);
  }

  /* Left where it was while it is dragged to another day. */
  .event.dragging {
    opacity: var(--event-dragging-opacity);
  }

  /* While something is dragged, the events it passes over do not light up. */
  :global(html.dragging-task) .event:hover:not(.open) {
    background: var(--event-surface);
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: 8px;
    width: 100%;
    min-height: var(--row-min-height);
    padding: var(--row-padding-y) 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--event-text);
    text-align: left;
    cursor: default;
  }

  .line:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  /* The calendar's own colour is set inline once it is known to be #rrggbb; without one, the skin's accent. */
  .dot {
    flex: none;
    align-self: center;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--event-accent);
  }

  .chip {
    flex: none;
    min-width: 5.2em;
    font-size: var(--text-size-smaller);
    color: var(--event-time);
    white-space: nowrap;
  }

  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .open .title {
    overflow-wrap: anywhere;
    white-space: normal;
  }

  .maybe {
    flex: none;
    font-size: var(--text-size-caption);
    color: var(--event-time);
  }

  /* Not confirmed: the dot is faint and the title leans. */
  .tentative .title {
    font-style: italic;
  }

  .tentative .dot {
    opacity: 0.5;
  }

  /* Over: still there to read, but quieter. */
  .past .line {
    opacity: 0.55;
  }
</style>
