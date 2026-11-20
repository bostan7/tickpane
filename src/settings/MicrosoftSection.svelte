<script lang="ts">
  // The "Microsoft" section of the settings: the user's own app registration,
  // the sign-in that Microsoft To Do and Outlook Calendar share, and which
  // Outlook calendars the widget shows. Every action goes through the backend
  // and what this shows is the state that comes back. What each stage says and
  // allows is in src/lib/microsoft.ts.
  import { onMount } from "svelte";
  import {
    microsoftCalendars,
    microsoftCancelSignIn,
    microsoftForgetClient,
    microsoftSaveClient,
    microsoftSignIn,
    microsoftSignOut,
    onMicrosoftSignIn,
    openLink,
    setMicrosoftCalendars,
    type CalendarInfo,
    type UiState,
  } from "../lib/backend";
  import { sortedCalendars, toggledCalendars } from "../lib/google";
  import {
    canSaveMicrosoftClient,
    canSignInMicrosoft,
    MICROSOFT_SETUP_STEPS,
    MICROSOFT_SIGN_OUT_QUESTION,
    MICROSOFT_SIGN_OUT_TEXT,
    microsoftAddLaterHint,
    microsoftAllowedLine,
    microsoftSignInOutcome,
    microsoftStage,
    outcomeRepeatsProblem,
    signedInLine,
  } from "../lib/microsoft";

  let { ui }: { ui: UiState } = $props();

  const microsoft = $derived(ui.microsoft);
  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  // The app registration form.
  let clientId = $state("");
  let tenant = $state("");
  let saving = $state(false);
  let clientError = $state<string | null>(null);
  let forgetting = $state(false);

  // Signing in.
  let wantTasks = $state(true);
  let wantCalendar = $state(true);
  let waiting = $state(false);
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

  const stage = $derived(microsoftStage(microsoft, waiting));
  const hint = $derived(microsoftAddLaterHint(microsoft));
  const showCalendars = $derived(microsoft.signedIn && microsoft.calendarAllowed);
  /** The stage on show has a line for the problem (signed out, or signed in and not asking about signing out). */
  const problemShown = $derived(stage === "signedOut" || (stage === "signedIn" && !confirming));
  /** A sign-in's outcome that says the same as that line is not said twice. */
  const shownOutcome = $derived(outcomeRepeatsProblem(outcome, microsoft.problem, problemShown) ? null : outcome);

  onMount(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    onMicrosoftSignIn((result) => {
      waiting = false;
      signInUrl = null;
      const next = microsoftSignInOutcome(result);
      outcome = next && next.tone !== "ok" ? next : null;
    }).then((unlisten) => (disposed ? unlisten() : (stop = unlisten)));
    return () => {
      disposed = true;
      stop?.();
    };
  });

  $effect(() => {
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
      const list = await microsoftCalendars();
      calendars = sortedCalendars(list);
      chosen = list.filter((each) => each.chosen).map((each) => each.id);
    } catch (reason) {
      calendarError = messageOf(reason);
    } finally {
      loading = false;
    }
  }

  async function pick(id: string, on: boolean) {
    // One save at a time (the boxes are disabled meanwhile).
    if (savingCalendars) return;
    savingCalendars = true;
    const before = chosen;
    chosen = toggledCalendars(chosen, id, on);
    calendarSaveError = null;
    try {
      await setMicrosoftCalendars(chosen);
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
      await microsoftSaveClient(clientId.trim(), tenant.trim());
      clientId = "";
      tenant = "";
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
      await microsoftForgetClient();
    } catch (reason) {
      clientError = messageOf(reason);
    } finally {
      forgetting = false;
    }
  }

  async function signIn(tasks = wantTasks, calendar = wantCalendar) {
    if (waiting || !canSignInMicrosoft(tasks, calendar)) return;
    waiting = true;
    signInUrl = null;
    outcome = null;
    signOutNote = null;
    try {
      const url = await microsoftSignIn(tasks, calendar);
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
      await microsoftCancelSignIn();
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
    outcome = null;
    try {
      const note = await microsoftSignOut();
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

<section aria-labelledby="microsoft-heading">
  <h2 id="microsoft-heading">Microsoft</h2>

  <div class="card" class:active={microsoft.signedIn}>
    <div class="head">
      <p class="name">Microsoft To Do and Outlook Calendar</p>
      {#if ui.mockApi}<span class="tag" title="A test run against a stand-in for Microsoft">mock API</span>{/if}
    </div>

    {#if stage === "noClient"}
      <p class="note">Tickpane signs in to Microsoft with an app registration you create once for yourself. No secret is needed.</p>
      <ol class="setup">
        {#each MICROSOFT_SETUP_STEPS as step (step)}<li>{step}</li>{/each}
      </ol>
      <p class="note quiet">The full guide is docs/sources.md on Tickpane’s GitHub page.</p>
      <form class="client" onsubmit={(event) => void saveClient(event)}>
        <input type="text" bind:value={clientId} placeholder="Application (client) ID" aria-label="Application (client) ID" autocomplete="off" spellcheck="false" disabled={saving} />
        <input type="text" bind:value={tenant} placeholder="common" aria-label="Directory (tenant)" autocomplete="off" spellcheck="false" disabled={saving} />
        <button class="button" type="submit" disabled={saving || !canSaveMicrosoftClient(clientId)}>{saving ? "Saving…" : "Save app registration"}</button>
      </form>
      <p class="note quiet">Leave Directory (tenant) empty for common: personal, work and school accounts.</p>
      {#if clientError}<p class="note error" role="alert">{clientError}</p>{/if}
      {#if ui.mockApi}<p class="note quiet">The app registration is kept in Windows Credential Manager as “{microsoft.clientEntry}”.</p>{/if}
    {:else if stage === "signedOut"}
      <p class="note">
        {#if microsoft.problem}<span class="warn">{microsoft.problem}</span>{:else}Not signed in.{/if}
      </p>
      <p class="note">
        App registration {microsoft.clientIdHint ?? "saved"} (directory: {microsoft.tenant}).
        <button class="link" type="button" disabled={forgetting} onclick={() => void forgetClient()}>Forget app registration</button>
      </p>
      <p class="note quiet">The app registration is kept in Windows Credential Manager as “{microsoft.clientEntry}”.</p>

      <fieldset class="ticks">
        <legend class="note">Sign in for</legend>
        <label class="tick"><input type="checkbox" bind:checked={wantTasks} /> Microsoft To Do</label>
        <label class="tick"><input type="checkbox" bind:checked={wantCalendar} /> Outlook Calendar (read only)</label>
      </fieldset>
      <button class="button" type="button" disabled={!canSignInMicrosoft(wantTasks, wantCalendar)} onclick={() => void signIn(wantTasks, wantCalendar)}>Sign in with Microsoft</button>
      {#if !canSignInMicrosoft(wantTasks, wantCalendar)}<p class="note quiet">Tick Microsoft To Do, Outlook Calendar or both.</p>{/if}
      {#if clientError}<p class="note error" role="alert">{clientError}</p>{/if}
    {:else if stage === "waiting"}
      <p class="note" role="status">Finish signing in in your browser.</p>
      <div class="choices">
        {#if signInUrl}<button class="button quiet" type="button" onclick={() => void reopen()}>Open the sign-in page again</button>{/if}
        <button class="button" type="button" onclick={() => void cancel()}>Cancel</button>
      </div>
    {:else if confirming}
      <div class="confirm" role="alertdialog" aria-labelledby="microsoft-confirm-title" aria-describedby="microsoft-confirm-text" use:reveal>
        <p class="name" id="microsoft-confirm-title">{MICROSOFT_SIGN_OUT_QUESTION}</p>
        <p class="note" id="microsoft-confirm-text">{MICROSOFT_SIGN_OUT_TEXT}</p>
        <div class="choices">
          <button class="button danger" type="button" disabled={signingOut} onclick={() => void signOut()}>{signingOut ? "Signing out…" : "Sign out of Microsoft"}</button>
          <button class="button" type="button" disabled={signingOut} onclick={() => (confirming = false)}>Cancel</button>
        </div>
      </div>
    {:else}
      <p class="note">{signedInLine(microsoft.account)}</p>
      <p class="note">{microsoftAllowedLine(microsoft)}</p>
      {#if hint}<p class="note quiet">{hint}</p>{/if}
      {#if microsoft.problem}
        <p class="note warn" role="alert">{microsoft.problem}</p>
        <button class="button" type="button" onclick={() => void signIn(microsoft.tasksAllowed || !microsoft.calendarAllowed, microsoft.calendarAllowed || !microsoft.tasksAllowed)}>Sign in with Microsoft again</button>
      {/if}
      <p class="note quiet">
        The sign-in is kept in Windows Credential Manager as “{microsoft.tokenEntry}”, the app registration as “{microsoft.clientEntry}”.
      </p>
      <button class="button" type="button" onclick={() => ((confirming = true), (signOutNote = null))}>Sign out of Microsoft</button>
    {/if}

    {#if shownOutcome}
      <p class="note {shownOutcome.tone === 'error' ? 'error' : shownOutcome.tone === 'note' ? 'warn' : ''}" role="alert">{shownOutcome.text}</p>
    {/if}
    {#if signOutNote}
      <p class="note {signOutNote.tone === 'error' ? 'error' : 'warn'}" role="alert">{signOutNote.text}</p>
    {/if}
  </div>

  {#if showCalendars}
    <div class="card calendars">
      <div class="head">
        <h3 class="name">Outlook calendars in the widget</h3>
        <button class="link spaced" type="button" disabled={loading} onclick={() => void loadCalendars()}>{loading ? "Loading…" : "Reload"}</button>
      </div>
      <p class="note">Tickpane only reads them. Their events show in Today, the Timeline and Upcoming.</p>

      {#if loading && calendars === null}
        <p class="note quiet" role="status">Loading your calendars…</p>
      {:else if calendarError}
        <p class="note error" role="alert">{calendarError}</p>
      {:else if calendars !== null && calendars.length === 0}
        <p class="note quiet">Outlook lists no calendars for this account.</p>
      {:else if calendars}
        <ul class="list" aria-label="Outlook calendars in the widget">
          {#each calendars as calendar (calendar.id)}
            <li>
              <label class="cal">
                <input type="checkbox" checked={chosen.includes(calendar.id)} disabled={savingCalendars} onchange={(event) => void pick(calendar.id, event.currentTarget.checked)} />
                <span class="dot" style:background={calendar.color ?? "var(--text-3)"} aria-hidden="true"></span>
                <span class="cal-name">{calendar.name}</span>
                {#if calendar.primary}<span class="primary">primary</span>{/if}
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

  .setup {
    margin: 4px 0 0;
    padding-left: 18px;
    font-size: var(--text-size-small);
    color: var(--text-2);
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
</style>
