<script lang="ts">
  // The "Google" section of the settings: the OAuth client, the sign-in that
  // Google Tasks and Google Calendar share, and which calendars the widget
  // shows. Every action goes through the backend and what this shows is the
  // state that comes back. What each stage says and allows is in
  // src/lib/google.ts.
  import { onMount, untrack } from "svelte";
  import {
    googleCalendars,
    googleCancelSignIn,
    googleForgetClient,
    googleSaveClient,
    googleSignIn,
    googleSignOut,
    onGoogleSignIn,
    openLink,
    setGoogleCalendars,
    type CalendarInfo,
    type UiState,
  } from "../lib/backend";
  import {
    addLaterHint,
    allowedLine,
    CALENDAR_WRITE_NOTE,
    calendarEventsLine,
    calendarsNote,
    calendarWriteHint,
    canSaveClient,
    canSignIn,
    googleStage,
    readOnlyCalendar,
    SIGN_OUT_QUESTION,
    SIGN_OUT_TEXT,
    signInOutcome,
    sortedCalendars,
    startingCalendarTicks,
    toggledCalendars,
  } from "../lib/google";

  let { ui }: { ui: UiState } = $props();

  const google = $derived(ui.google);
  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  // The client form.
  let clientId = $state("");
  let clientSecret = $state("");
  let saving = $state(false);
  let clientError = $state<string | null>(null);
  let forgetting = $state(false);

  // Signing in.
  let wantTasks = $state(true);
  let wantCalendar = $state(true);
  /**
   * Adding and changing events: asked for only with Calendar. Left to the user
   * to tick, unless the saved sign-in had it (Google has signed Tickpane out):
   * then it starts ticked, so that signing in again keeps it.
   */
  let wantWrite = $state(false);
  /** A sign-in was started here and its end has not come yet. */
  let waiting = $state(false);
  /** The sign-in page's address, to open again. */
  let signInUrl = $state<string | null>(null);
  let outcome = $state<{ tone: "error" | "note" | "ok"; text: string } | null>(null);

  // Signing out.
  let confirming = $state(false);
  let signingOut = $state(false);
  let signOutNote = $state<{ tone: "error" | "note"; text: string } | null>(null);

  // Calendars.
  let calendars = $state<CalendarInfo[] | null>(null);
  let chosen = $state<string[]>([]);
  let loading = $state(false);
  let calendarError = $state<string | null>(null);
  let calendarSaveError = $state<string | null>(null);
  let savingCalendars = $state(false);

  const stage = $derived(googleStage(google, waiting));
  const hint = $derived(addLaterHint(google));
  const eventsLine = $derived(calendarEventsLine(google));
  const writeHint = $derived(calendarWriteHint(google));
  const showCalendars = $derived(google.signedIn && google.calendarAllowed);
  // A derived value, so that only a change of it (not every new UI state) reads the calendars again.
  const writeAllowed = $derived(google.calendarWriteAllowed);
  // Likewise, so that only a change of the saved permission (not every new UI state) sets the ticks again.
  const writeGranted = $derived(google.calendarWriteGranted);

  // The Calendar ticks start from the saved sign-in's permission to change events;
  // the user's own ticks stay until that permission changes.
  $effect(() => {
    const next = startingCalendarTicks({ calendarWriteGranted: writeGranted }, untrack(() => ({ calendar: wantCalendar, write: wantWrite })));
    wantCalendar = next.calendar;
    wantWrite = next.write;
  });

  // Without Calendar there are no events to change: the second tick goes off with the first.
  $effect(() => {
    if (!wantCalendar) wantWrite = false;
  });

  onMount(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    onGoogleSignIn((result) => {
      waiting = false;
      signInUrl = null;
      const next = signInOutcome(result);
      // A plain success needs no line of its own: the signed-in screen says what is allowed.
      outcome = next && next.tone !== "ok" ? next : null;
    }).then((unlisten) => (disposed ? unlisten() : (stop = unlisten)));
    return () => {
      disposed = true;
      stop?.();
    };
  });

  // The calendars are read from Google when the list is needed, and again on
  // Reload. A sign-in again that adds or drops the write permission changes
  // which of them Tickpane may write to, so the list is read again then too.
  $effect(() => {
    void writeAllowed;
    if (showCalendars) void loadCalendars();
    else {
      calendars = null;
      calendarError = null;
    }
  });

  async function loadCalendars() {
    loading = true;
    calendarError = null;
    try {
      const list = await googleCalendars();
      calendars = sortedCalendars(list);
      chosen = list.filter((each) => each.chosen).map((each) => each.id);
    } catch (reason) {
      calendarError = messageOf(reason);
    } finally {
      loading = false;
    }
  }

  async function pick(id: string, on: boolean) {
    // One save at a time (the boxes are disabled meanwhile), so that putting
    // back a failed one cannot undo a tick made after it.
    if (savingCalendars) return;
    savingCalendars = true;
    const before = chosen;
    chosen = toggledCalendars(chosen, id, on);
    calendarSaveError = null;
    try {
      await setGoogleCalendars(chosen);
    } catch (reason) {
      chosen = before;
      calendarSaveError = messageOf(reason);
    } finally {
      savingCalendars = false;
    }
  }

  async function saveClient(event: SubmitEvent) {
    event.preventDefault();
    if (saving) return;
    saving = true;
    clientError = null;
    try {
      await googleSaveClient(clientId.trim(), clientSecret.trim());
      clientId = "";
      clientSecret = "";
    } catch (reason) {
      clientError = messageOf(reason);
    } finally {
      saving = false;
    }
  }

  async function forgetClient() {
    if (forgetting) return;
    forgetting = true;
    clientError = null;
    try {
      await googleForgetClient();
    } catch (reason) {
      clientError = messageOf(reason);
    } finally {
      forgetting = false;
    }
  }

  async function signIn(tasks = wantTasks, calendar = wantCalendar, write = wantWrite) {
    if (waiting || !canSignIn(tasks, calendar)) return;
    waiting = true;
    signInUrl = null;
    outcome = null;
    signOutNote = null;
    try {
      const url = await googleSignIn(tasks, calendar, calendar && write);
      // The end may have come already: then there is nothing to open again.
      if (waiting) signInUrl = url;
    } catch (reason) {
      waiting = false;
      outcome = { tone: "error", text: messageOf(reason) };
    }
  }

  async function reopen() {
    if (!signInUrl) return;
    try {
      await openLink(signInUrl);
    } catch (reason) {
      outcome = { tone: "error", text: messageOf(reason) };
    }
  }

  async function cancel() {
    try {
      await googleCancelSignIn();
    } catch (reason) {
      outcome = { tone: "error", text: messageOf(reason) };
    }
    waiting = false;
    signInUrl = null;
  }

  async function signOut() {
    if (signingOut) return;
    signingOut = true;
    signOutNote = null;
    // An old sign-in failure no longer applies once the account is signed out.
    outcome = null;
    try {
      const note = await googleSignOut();
      signOutNote = note ? { tone: "note", text: note } : null;
      confirming = false;
    } catch (reason) {
      signOutNote = { tone: "error", text: messageOf(reason) };
    } finally {
      signingOut = false;
    }
  }

  /** What opens at the bottom of the screen, such as the question before signing out, must not open out of sight. */
  function reveal(node: HTMLElement) {
    node.scrollIntoView({ block: "nearest" });
  }
</script>

<section aria-labelledby="google-heading">
  <h2 id="google-heading">Google</h2>

  <div class="card" class:active={google.signedIn}>
    <div class="head">
      <p class="name">Google Tasks and Google Calendar</p>
      {#if ui.mockApi}<span class="tag" title="A test run against a stand-in for Google">mock API</span>{/if}
    </div>

    {#if stage === "noClient"}
      <p class="note">
        Tickpane signs in to Google with an OAuth client you create once in Google Cloud. The Google setup guide, docs/sources.md on Tickpane’s GitHub page, walks you through it.
      </p>
      <form class="client" onsubmit={(event) => void saveClient(event)}>
        <input type="text" bind:value={clientId} placeholder="OAuth client ID" aria-label="OAuth client ID" autocomplete="off" spellcheck="false" disabled={saving} />
        <input type="password" bind:value={clientSecret} placeholder="OAuth client secret" aria-label="OAuth client secret" autocomplete="off" spellcheck="false" disabled={saving} />
        <button class="button" type="submit" disabled={saving || !canSaveClient(clientId, clientSecret)}>{saving ? "Saving…" : "Save client"}</button>
      </form>
      {#if clientError}<p class="note error" role="alert">{clientError}</p>{/if}
      {#if ui.mockApi}<p class="note quiet">The client is kept in Windows Credential Manager as “{google.clientEntry}”.</p>{/if}
    {:else if stage === "signedOut"}
      <p class="note">
        {#if google.problem}<span class="warn">{google.problem}</span>{:else}Not signed in.{/if}
      </p>
      <p class="note">
        OAuth client {google.clientIdHint ?? "saved"}.
        <button class="link" type="button" disabled={forgetting} onclick={() => void forgetClient()}>Forget client</button>
      </p>
      <p class="note quiet">The client is kept in Windows Credential Manager as “{google.clientEntry}”.</p>

      <fieldset class="ticks">
        <legend class="note">Sign in for</legend>
        <label class="tick"><input type="checkbox" bind:checked={wantTasks} /> Google Tasks</label>
        <label class="tick"><input type="checkbox" bind:checked={wantCalendar} /> Google Calendar</label>
        <label class="tick sub" class:off={!wantCalendar}>
          <input type="checkbox" bind:checked={wantWrite} disabled={!wantCalendar} aria-describedby="google-write-note" /> Add and change events on my own calendars
        </label>
        <p class="note quiet sub" id="google-write-note">{CALENDAR_WRITE_NOTE}</p>
      </fieldset>
      <button class="button" type="button" disabled={!canSignIn(wantTasks, wantCalendar)} onclick={() => void signIn(wantTasks, wantCalendar, wantWrite)}>Sign in with Google</button>
      {#if !canSignIn(wantTasks, wantCalendar)}<p class="note quiet">Tick Google Tasks, Google Calendar or both.</p>{/if}
      {#if clientError}<p class="note error" role="alert">{clientError}</p>{/if}
    {:else if stage === "waiting"}
      <p class="note" role="status">Finish signing in in your browser.</p>
      <div class="choices">
        {#if signInUrl}<button class="button quiet" type="button" onclick={() => void reopen()}>Open the sign-in page again</button>{/if}
        <button class="button" type="button" onclick={() => void cancel()}>Cancel</button>
      </div>
    {:else if confirming}
      <div class="confirm" role="alertdialog" aria-labelledby="google-confirm-title" aria-describedby="google-confirm-text" use:reveal>
        <p class="name" id="google-confirm-title">{SIGN_OUT_QUESTION}</p>
        <p class="note" id="google-confirm-text">{SIGN_OUT_TEXT}</p>
        <div class="choices">
          <button class="button danger" type="button" disabled={signingOut} onclick={() => void signOut()}>{signingOut ? "Signing out…" : "Sign out of Google"}</button>
          <button class="button" type="button" disabled={signingOut} onclick={() => (confirming = false)}>Cancel</button>
        </div>
      </div>
    {:else}
      <p class="note">Signed in to Google.</p>
      <p class="note">{allowedLine(google)}</p>
      {#if eventsLine}<p class="note">{eventsLine}</p>{/if}
      {#if hint}<p class="note quiet">{hint}</p>{/if}
      {#if writeHint}
        <p class="note quiet">{writeHint}</p>
        {#if !google.problem}
          <button class="button quiet" type="button" onclick={() => void signIn(google.tasksAllowed, true, true)}>Sign in again to add and change events</button>
        {/if}
      {/if}
      {#if google.problem}
        <p class="note warn" role="alert">{google.problem}</p>
        <!-- What the saved sign-in had, changing events included: Google may have refused the sign-in, which makes calendarWriteAllowed false. -->
        <button class="button" type="button" onclick={() => void signIn(google.tasksAllowed || !google.calendarAllowed, google.calendarAllowed || !google.tasksAllowed, google.calendarWriteGranted)}>Sign in with Google again</button>
      {/if}
      <p class="note quiet">
        The sign-in is kept in Windows Credential Manager as “{google.tokenEntry}”, the client as “{google.clientEntry}”.
      </p>
      <button class="button" type="button" onclick={() => ((confirming = true), (signOutNote = null))}>Sign out of Google</button>
    {/if}

    {#if outcome}
      <p class="note {outcome.tone === 'error' ? 'error' : outcome.tone === 'note' ? 'warn' : ''}" role="alert">{outcome.text}</p>
    {/if}
    {#if signOutNote}
      <p class="note {signOutNote.tone === 'error' ? 'error' : 'warn'}" role="alert">{signOutNote.text}</p>
    {/if}
  </div>

  {#if showCalendars}
    <div class="card calendars">
      <div class="head">
        <h3 class="name">Calendars in the widget</h3>
        <button class="link spaced" type="button" disabled={loading} onclick={() => void loadCalendars()}>{loading ? "Loading…" : "Reload"}</button>
      </div>
      <p class="note">{calendarsNote(google)}</p>

      {#if loading && calendars === null}
        <p class="note quiet" role="status">Loading your calendars…</p>
      {:else if calendarError}
        <p class="note error" role="alert">{calendarError}</p>
      {:else if calendars !== null && calendars.length === 0}
        <p class="note quiet">Google lists no calendars for this account.</p>
      {:else if calendars}
        <ul class="list" aria-label="Calendars in the widget">
          {#each calendars as calendar (calendar.id)}
            <li>
              <label class="cal">
                <input type="checkbox" checked={chosen.includes(calendar.id)} disabled={savingCalendars} onchange={(event) => void pick(calendar.id, event.currentTarget.checked)} />
                <span class="dot" style:background={calendar.color ?? "var(--text-3)"} aria-hidden="true"></span>
                <span class="cal-name">{calendar.name}</span>
                {#if calendar.primary}<span class="primary">primary</span>{/if}
                {#if readOnlyCalendar(calendar, chosen, google)}<span class="read-only" title="Tickpane can add and change events only on calendars you own">read only</span>{/if}
              </label>
            </li>
          {/each}
        </ul>
      {/if}
      {#if calendarSaveError}<p class="note error" role="alert">{calendarSaveError}</p>{/if}
    </div>
  {/if}
</section>

<style>
  /* The settings page's "section + section" gap and heading style do not reach
     this component's section, so it carries them itself. */
  section {
    margin-top: 18px;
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

  .card {
    margin-top: 10px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .card.active {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .name {
    margin: 0;
    font-size: var(--text-size);
    font-weight: 600;
  }

  .tag {
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--warn) 20%, transparent);
    font-size: var(--text-size-caption);
    color: var(--warn);
  }

  .note {
    margin-top: 3px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.quiet {
    color: var(--text-3);
  }

  .note.warn,
  .warn {
    color: var(--warn);
  }

  .note.error {
    color: var(--overdue);
  }

  .client {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-top: 8px;
  }

  .client .button {
    align-self: flex-start;
  }

  .client input {
    min-width: 0;
  }

  .ticks {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 8px 0 0;
    padding: 0;
    border: 0;
  }

  .tick,
  .cal {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: var(--text-size-small);
  }

  input[type="checkbox"] {
    flex: none;
    margin: 0;
    accent-color: var(--accent);
  }

  /* The tick for changing events belongs to Calendar's, set in under it. */
  .sub {
    margin-left: 20px;
  }

  .tick.off {
    color: var(--text-3);
  }

  .note.sub {
    margin-top: 0;
  }

  input[type="checkbox"]:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  .button {
    flex: none;
    margin-top: 8px;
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

  .button:disabled {
    opacity: 0.45;
  }

  .button.danger {
    border-color: color-mix(in srgb, var(--overdue) 55%, transparent);
    font-weight: 600;
    color: var(--overdue);
  }

  .button.quiet {
    border-color: transparent;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .link {
    padding: 0;
    border: 0;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--accent);
    cursor: default;
  }

  .link:hover:not(:disabled) {
    text-decoration: underline;
  }

  .link:disabled {
    opacity: 0.45;
  }

  .link.spaced {
    margin-left: auto;
  }

  .button:focus-visible,
  .link:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .confirm {
    scroll-margin: 14px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--overdue) 35%, transparent);
  }

  .choices {
    display: flex;
    gap: 8px;
  }

  .choices .button {
    margin-top: 10px;
  }

  .calendars h3 {
    margin: 0;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
  }

  .dot {
    flex: none;
    width: 9px;
    height: 9px;
    border-radius: 50%;
  }

  .cal-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .primary {
    flex: none;
    padding: 0 6px;
    border-radius: 999px;
    background: var(--fill-hover);
    font-size: var(--text-size-caption);
    color: var(--text-3);
  }

  .read-only {
    flex: none;
    font-size: var(--text-size-caption);
    color: var(--text-3);
  }
</style>
