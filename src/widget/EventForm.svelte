<script lang="ts">
  // The form for a calendar event: its name, its day, all day (with a last
  // day) or a start and an end time, where an end earlier than the start is on
  // the next day, and, for a new event, the calendar it goes to. The add box,
  // quick add and an opened event use it. Enter saves and Esc cancels; the
  // widget's own keys leave it alone. Nothing is sent from here: the draft goes
  // to `onsave`, and a rejection shows under the fields. What the fields mean
  // and the checks are in src/lib/event-edits.ts.
  import { onMount, untrack } from "svelte";
  import type { CalendarInfo } from "../lib/backend";
  import { checkDraft, isDay, typedClock, withDay, type EventDraft } from "../lib/event-edits";

  let {
    draft,
    calendars = [],
    calendarId = $bindable(null),
    saveLabel = "Save",
    onsave,
    oncancel,
    autofocus = true,
  }: {
    /** What the fields start with; later changes to it are not followed (key the form to start again). */
    draft: EventDraft;
    /** The calendars a new event can go to, in the order to offer them; without any, no choice shows. */
    calendars?: CalendarInfo[];
    /** The calendar chosen; the first of `calendars` while it is null or not one of them. */
    calendarId?: string | null;
    saveLabel?: string;
    /** Called with a draft that `checkDraft` accepts. Rejects with a sentence for the user, which shows here. */
    onsave: (draft: EventDraft, calendarId: string | null) => Promise<void>;
    /** Esc or Cancel. */
    oncancel: () => void;
    /** The name field takes the cursor when the form opens. */
    autofocus?: boolean;
  } = $props();

  let form = $state<EventDraft>(untrack(() => ({ ...draft })));
  // The time fields as typed: "9" or "2pm" is read when the field is left, or on save.
  let startText = $state(untrack(() => draft.start));
  let endText = $state(untrack(() => draft.end));
  /** The last real day typed, from which an all-day event's last day moves along. */
  let anchor = untrack(() => draft.day);
  let saving = $state(false);
  /** Save was pressed: from then on what is wrong shows as it is put right. */
  let tried = $state(false);
  let failure = $state<string | null>(null);
  let element = $state<HTMLFormElement>();
  let nameField = $state<HTMLInputElement>();

  const current = $derived<EventDraft>({ ...form, start: typedClock(startText), end: typedClock(endText) });
  const problem = $derived(checkDraft(current));
  const shown = $derived(failure ?? (tried ? problem : null));
  const CLOCK = /^\d\d:\d\d$/;
  /** The end is earlier on the clock than the start, so it is on the next day. */
  const nextDay = $derived(!current.allDay && CLOCK.test(current.start) && CLOCK.test(current.end) && current.end < current.start);
  const chosen = $derived(calendars.some((each) => each.id === calendarId) ? calendarId : (calendars[0]?.id ?? null));

  onMount(() => {
    if (!autofocus) return;
    nameField?.focus();
    const end = nameField?.value.length ?? 0;
    nameField?.setSelectionRange(end, end);
  });

  /** Puts the cursor in the name field. */
  export function focus() {
    nameField?.focus();
  }

  function setDay(value: string) {
    if (isDay(value)) {
      form = withDay({ ...form, day: anchor }, value);
      anchor = value;
    } else {
      // Half typed: nothing moves until it is a day.
      form.day = value;
    }
  }

  function setAllDay(on: boolean) {
    form.allDay = on;
    if (on && (!isDay(form.lastDay) || form.lastDay < form.day)) form.lastDay = form.day;
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (saving) return;
    tried = true;
    failure = null;
    // The fields show what was read from them.
    startText = typedClock(startText);
    endText = typedClock(endText);
    if (problem !== null) return;
    saving = true;
    try {
      await onsave({ ...current }, chosen);
    } catch (reason) {
      failure = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    } finally {
      saving = false;
    }
  }

  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape") {
      // Esc belongs to the form, even while it saves: it does not also end a peek or close what the form is in.
      event.preventDefault();
      if (!saving) oncancel();
      return;
    }
    // Enter on the tick box saves too, as it does in the text fields.
    if (event.key === "Enter" && event.target instanceof HTMLInputElement && event.target.type === "checkbox") {
      event.preventDefault();
      element?.requestSubmit();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form class="event-form" aria-label="Event" data-keys="own" bind:this={element} onsubmit={submit} onkeydown={onKey} oninput={() => (failure = null)}>
  <input class="name" bind:this={nameField} bind:value={form.title} type="text" aria-label="Event name" placeholder="Event name" autocomplete="off" spellcheck="false" readonly={saving} />

  <div class="field">
    <span class="label">Day</span>
    <span class="control">
      <input class="date" type="date" aria-label="Day" value={form.day} oninput={(event) => setDay(event.currentTarget.value)} readonly={saving} />
      <label class="tick">
        <input type="checkbox" checked={form.allDay} onchange={(event) => setAllDay(event.currentTarget.checked)} disabled={saving} />
        All day
      </label>
    </span>
  </div>

  {#if form.allDay}
    <div class="field">
      <span class="label">Last day</span>
      <span class="control">
        <input class="date" type="date" aria-label="Last day" value={form.lastDay} min={isDay(form.day) ? form.day : undefined} oninput={(event) => (form.lastDay = event.currentTarget.value)} readonly={saving} />
      </span>
    </div>
  {:else}
    <div class="field">
      <span class="label">Time</span>
      <span class="control">
        <input class="time" bind:value={startText} onblur={() => (startText = typedClock(startText))} type="text" aria-label="Start time" placeholder="09:00" title="For example 14:30 or 2pm." autocomplete="off" spellcheck="false" readonly={saving} />
        <span class="dash" aria-hidden="true">–</span>
        <input class="time" bind:value={endText} onblur={() => (endText = typedClock(endText))} type="text" aria-label="End time" placeholder="10:00" title="For example 15:00 or 3pm. A time before the start is on the next day." autocomplete="off" spellcheck="false" readonly={saving} />
        {#if nextDay}<span class="next-day">next day</span>{/if}
      </span>
    </div>
  {/if}

  {#if calendars.length > 0}
    <label class="field">
      <span class="label">Calendar</span>
      <span class="control">
        <select class="calendar" aria-label="Calendar" title="The calendar the event goes to" value={chosen} onchange={(event) => (calendarId = event.currentTarget.value)} disabled={saving}>
          {#each calendars as calendar (calendar.id)}
            <option value={calendar.id}>{calendar.name}</option>
          {/each}
        </select>
      </span>
    </label>
  {/if}

  {#if shown}
    <p class="error" role="alert">{shown}</p>
  {/if}

  <div class="buttons">
    <button class="plain" type="button" disabled={saving} onclick={oncancel}>Cancel</button>
    <button class="primary" type="submit" disabled={saving || form.title.trim() === ""}>{saving ? "Saving…" : saveLabel}</button>
  </div>
</form>

<style>
  .event-form {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .name {
    width: 100%;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .label {
    flex: none;
    width: var(--event-form-label-width);
    font-size: var(--text-size-smaller);
    color: var(--text-3);
  }

  .control {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
    min-width: 0;
  }

  /* Under the form's class, so that the quick-add popup's larger fields do not reach them; the name field takes those. */
  .event-form .date,
  .event-form .time,
  .event-form .calendar {
    padding: var(--event-field-padding);
    font-size: var(--text-size-small);
  }

  .date {
    width: var(--event-date-width);
    max-width: 100%;
  }

  .time {
    width: var(--event-time-width);
  }

  .dash {
    margin: 0 -4px;
    color: var(--text-3);
  }

  .next-day {
    font-size: var(--text-size-smaller);
    color: var(--text-3);
  }

  .tick {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .tick input {
    margin: 0;
    accent-color: var(--accent);
  }

  .tick input:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .calendar {
    max-width: 100%;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-sunken);
    font-family: inherit;
    color: inherit;
  }

  .calendar:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .error {
    margin: 0;
    font-size: var(--text-size-small);
    color: var(--overdue);
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
    margin-top: 1px;
  }

  .plain,
  .primary {
    padding: var(--event-button-padding);
    border-radius: var(--radius-control);
    font-size: var(--text-size-small);
    cursor: default;
  }

  .plain {
    border: 1px solid var(--hairline);
    background: transparent;
    color: var(--text-2);
  }

  .plain:hover:not(:disabled) {
    background: var(--fill-hover);
    color: var(--text);
  }

  .primary {
    border: 0;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
    transition: filter 120ms ease;
  }

  .primary:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .primary:disabled,
  .plain:disabled {
    opacity: 0.45;
  }

  .plain:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .primary:focus-visible {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }
</style>
