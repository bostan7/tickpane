<script lang="ts">
  // What an opened calendar event shows under its row: its title, when it is,
  // where, which calendar, its description, and a way to open it in Google
  // Calendar. Read-only. The description is Google's own text turned to plain
  // text: it is put in as text only, never as HTML, and its web addresses are
  // buttons that ask the backend to open them (http and https only), as in a
  // task's details.
  import { openEvent, type CalendarEvent } from "../lib/backend";
  import type { Day } from "../lib/dates";
  import { descriptionParts } from "../lib/description";
  import { safeColor, whenInWords } from "../lib/events";

  let {
    event,
    today,
    onclose,
    onopenlink,
  }: {
    event: CalendarEvent;
    today: Day;
    onclose: () => void;
    onopenlink: (url: string) => void;
  } = $props();

  const when = $derived(whenInWords(event, today));
  const parts = $derived(descriptionParts(event.description ?? ""));
  const color = $derived(safeColor(event.color));

  /** Why "Open in Google Calendar" did not work, until the next try. */
  let problem = $state<string | null>(null);
  let opening = $state(false);

  function openInCalendar() {
    if (opening) return;
    opening = true;
    problem = null;
    openEvent(event.key)
      .catch((reason) => (problem = typeof reason === "string" ? reason : "The event could not be opened."))
      .finally(() => (opening = false));
  }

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

<div class="details" id="event-{event.key}">
  <p class="name">{event.title}</p>
  {#if when}<p class="line when">{when}{#if event.recurring}<span class="faint"> · repeats</span>{/if}{#if event.tentative}<span class="faint"> · tentative</span>{/if}</p>{/if}
  {#if event.location}<p class="line">{event.location}</p>{/if}
  <p class="line calendar"><span class="dot" style:background={color}></span>{event.calendarName}</p>

  {#if parts.length > 0}
    <!-- On one line: the text keeps its own line breaks, and the template must add none. -->
    <p class="description" class:whole bind:this={text}>{#each parts as part, index (index)}{#if part.kind === "link"}<button class="link" type="button" role="link" title={part.url} onclick={() => onopenlink(part.url)}>{part.text}</button>{:else}{part.text}{/if}{/each}</p>
    {#if clipped || whole}
      <button class="quiet" type="button" onclick={() => (whole = !whole)}>{whole ? "Show less" : "Show all"}</button>
    {/if}
  {/if}

  {#if problem}<p class="problem" role="alert">{problem}</p>{/if}

  <div class="buttons">
    {#if event.hasLink}
      <button class="open" type="button" disabled={opening} onclick={openInCalendar}>
        {event.key.startsWith("outlook|") ? "Open in Outlook" : "Open in Google Calendar"}
        <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M9.5 2.5h4v4" />
          <path d="M13.5 2.5 7.5 8.5" />
          <path d="M12 9.5V12a1.5 1.5 0 0 1-1.5 1.5h-6A1.5 1.5 0 0 1 3 12V6a1.5 1.5 0 0 1 1.5-1.5H7" />
        </svg>
      </button>
    {/if}
    <button class="open" type="button" title="Close (Esc)" onclick={onclose}>Close</button>
  </div>
</div>

<style>
  .details {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 5px;
    margin: 0 0 6px var(--details-indent);
    padding: 8px 10px 9px;
    border-radius: var(--radius-control);
    background: var(--details-surface);
    box-shadow: inset 0 0 0 1px var(--details-edge);
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .name {
    margin: 0;
    overflow-wrap: anywhere;
    font-size: var(--text-size);
    font-weight: 600;
    color: var(--event-text);
    user-select: text;
    -webkit-user-select: text;
  }

  .line {
    margin: 0;
    overflow-wrap: anywhere;
    color: var(--event-time);
    user-select: text;
    -webkit-user-select: text;
  }

  .when {
    color: var(--text);
  }

  .faint {
    color: var(--event-time);
  }

  .calendar {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--event-accent);
  }

  .description {
    display: -webkit-box;
    max-width: 100%;
    margin: 2px 0 0;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    color: var(--text);
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 12;
    line-clamp: 12;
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

  .problem {
    margin: 0;
    color: var(--overdue);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 2px;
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

  .open:disabled {
    opacity: 0.55;
  }

  .quiet {
    margin-top: -2px;
    padding: 1px 6px;
    border-color: transparent;
    background: transparent;
    color: var(--text-2);
  }

  .open:hover:not(:disabled),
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
