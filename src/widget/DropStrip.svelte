<script lang="ts">
  // While a task is dragged: Today and Tomorrow at the top of the list, in
  // every view, to drop it on. The drag itself is followed in drag.ts; the
  // widget says which target is under the pointer.
  import { isDropHover, type DropTarget, type StripDay } from "../lib/moves";

  let {
    days,
    hover,
    name,
  }: {
    days: StripDay[];
    /** The drop target under the pointer, if any: one here, or one in the list. */
    hover: DropTarget | null;
    /** The name of the task being dragged, for screen readers. */
    name: string;
  } = $props();

  const dateFormat = new Intl.DateTimeFormat(undefined, { weekday: "short", day: "numeric", month: "short" });
  const dateOf = (day: string) => new Date(Number(day.slice(0, 4)), Number(day.slice(5, 7)) - 1, Number(day.slice(8, 10)));
</script>

<div class="strip" data-drop-strip>
  <p class="spoken" aria-live="assertive">Drop on a day to move “{name}”</p>
  {#each days as each (each.day)}
    <div class="target" class:hover={isDropHover(hover, each.day, true)} data-drop-day={each.day}>
      <span class="label">{each.label}</span>
      <span class="date">{dateFormat.format(dateOf(each.day))}</span>
    </div>
  {/each}
</div>

<style>
  /* Lies over the top of the list rather than pushing it down, so the rows do not jump when a drag begins. */
  .strip {
    position: sticky;
    z-index: 2;
    top: 0;
    display: flex;
    gap: 6px;
    height: var(--drop-strip-height);
    margin: 0 -6px calc(-1 * var(--drop-strip-height));
    padding: 4px 6px;
    border-radius: var(--radius-control);
    /* The skin's panel over its solid tint, so that the rows it lies over do not show through it. */
    background: linear-gradient(var(--surface-raised), var(--surface-raised)), rgb(var(--solid));
    box-shadow: 0 2px 8px var(--shadow);
  }

  .target {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    min-width: 0;
    border: 1px dashed var(--drop-edge);
    border-radius: var(--radius-control);
    background: var(--drop-surface);
    line-height: 1.2;
    transition: background-color 100ms ease;
  }

  .target.hover {
    background: var(--drop-hover);
  }

  .label {
    font-size: var(--text-size-small);
    font-weight: 600;
  }

  .date {
    font-size: var(--text-size-caption);
    color: var(--text-2);
  }

  .label,
  .date {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Heard, not seen. */
  .spoken {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  @media (prefers-reduced-motion: reduce) {
    .target {
      transition: none;
    }
  }
</style>
