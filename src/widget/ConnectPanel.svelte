<script lang="ts">
  import { onMount } from "svelte";
  import {
    connectSource,
    getUiState,
    googleCancelSignIn,
    googleSignIn,
    onGoogleSignIn,
    onUiState,
    openLink,
    openSettings,
    setSource,
    type GoogleStatus,
    type SourceInfo,
    type SourceKind,
    type UiState,
  } from "../lib/backend";
  import { signInOutcome } from "../lib/google";
  import { waitingForAccount } from "../lib/pending";
  import LocalStart from "./LocalStart.svelte";

  let {
    invalid,
    kind = "todoist",
    others = [],
    pending = 0,
    onback,
  }: {
    /** The service rejected a token that used to work, as opposed to none being saved yet. */
    invalid: boolean;
    /** The source being connected. */
    kind?: SourceKind;
    /** The other sources that can be switched to, for a quiet "Use … instead" each; empty where there is nothing to switch to. */
    others?: SourceInfo[];
    /** Changes made earlier that wait to be sent: they go to the account connected here. */
    pending?: number;
    /** Back to the first-start chooser; given only while the chooser is pending. */
    onback?: () => void;
  } = $props();

  const notion = $derived(kind === "notion");
  const google = $derived(kind === "googletasks");
  const microsoft = $derived(kind === "microsofttodo");
  const markdown = $derived(kind === "markdown");
  /** The window state, for the place "On this PC" uses and the test run's folder. */
  let ui = $state<UiState | null>(null);

  /** The Google sign-in as the backend last said, read here so that the widget needs no prop for it. */
  let googleStatus = $state<GoogleStatus | null>(null);
  /** A sign-in was started here and its end has not come yet. */
  let waiting = $state(false);
  let signInUrl = $state<string | null>(null);
  const signingIn = $derived(waiting || (googleStatus?.signingIn ?? false));

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) => subscription.then((stop) => (disposed ? stop() : stops.push(stop)));
    keep(
      onUiState((next) => {
        googleStatus = next.google;
        ui = next;
      }),
    );
    getUiState().then(
      // Unless an update has already come in, which is newer.
      (initial) => {
        googleStatus ??= initial.google;
        ui ??= initial;
      },
      (reason) => console.error("could not read the window state", reason),
    );
    keep(
      onGoogleSignIn((result) => {
        waiting = false;
        signInUrl = null;
        const outcome = signInOutcome(result);
        // On success the backend switches the widget to the task list; a cancel returns to the button.
        error = outcome && outcome.tone !== "ok" ? outcome.text : null;
      }),
    );
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  });

  let token = $state("");
  let busy = $state(false);
  let error = $state<string | null>(null);
  /** Notion is connected; the database is chosen in Settings next. */
  let connectedNow = $state(false);
  let switching = $state(false);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = null;
    try {
      // On success the backend switches the widget to the task list.
      await connectSource(kind, token);
      token = "";
      connectedNow = true;
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    } finally {
      busy = false;
    }
  }

  async function signIn() {
    if (signingIn) return;
    waiting = true;
    error = null;
    try {
      // Tasks is what is wanted here; Calendar stays as it was allowed before, else it is asked for too.
      // Changing events is asked for again only when the saved sign-in had it: signing in again keeps it.
      // calendarWriteGranted, since calendarWriteAllowed is false once Google has refused the sign-in.
      const url = await googleSignIn(true, googleStatus?.signedIn ? googleStatus.calendarAllowed : true, googleStatus?.calendarWriteGranted ?? false);
      // The end may have come already: then there is nothing to open again.
      if (waiting) signInUrl = url;
    } catch (reason) {
      waiting = false;
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    }
  }

  async function reopen() {
    if (!signInUrl) return;
    try {
      await openLink(signInUrl);
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    }
  }

  async function cancel() {
    try {
      await googleCancelSignIn();
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    }
    waiting = false;
    signInUrl = null;
  }

  async function useOther(other: SourceInfo) {
    if (switching) return;
    switching = true;
    error = null;
    try {
      await setSource(other.kind);
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    } finally {
      switching = false;
    }
  }
</script>

<form class="connect" onsubmit={google || microsoft || markdown ? (event) => event.preventDefault() : submit}>
  {#if onback && ui?.chooseSource}
    <button class="quiet back" type="button" onclick={onback}>← Other ways to keep tasks</button>
  {/if}
  <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <circle cx="8" cy="15" r="4.2" />
    <path d="M11 12l8.5-8.5" />
    <path d="M16 7l2.6 2.6" />
  </svg>
  {#if google}
    <h2>{invalid ? "Sign in to Google again" : "Sign in to Google"}</h2>
    {#if !googleStatus}
      <p class="help" role="status">Checking the Google sign-in…</p>
    {:else if !googleStatus.clientSaved}
      <p class="help">Set up Google in Settings first.</p>
      <button class="primary" type="button" onclick={() => void openSettings()}>Open Settings</button>
    {:else if signingIn}
      <p class="help" role="status">Finish signing in in your browser.</p>
      {#if signInUrl}<button class="quiet" type="button" onclick={() => void reopen()}>Open the sign-in page again</button>{/if}
      <button class="plain" type="button" onclick={() => void cancel()}>Cancel</button>
    {:else}
      <p class="help">
        {#if invalid}{googleStatus.problem ?? "Google signed Tickpane out. Sign in with Google again."}{:else}Sign in with your Google account to see your Google Tasks here.{/if}
      </p>
      <button class="primary" type="button" onclick={() => void signIn()}>Sign in with Google</button>
    {/if}
  {:else if microsoft}
    <h2>{invalid ? "Sign in to Microsoft again" : "Sign in to Microsoft"}</h2>
    <p class="help">
      {#if invalid}{ui?.microsoft.problem ?? "Microsoft signed Tickpane out. Sign in with Microsoft again."}{:else}Sign in with Microsoft in Settings → Microsoft to see your Microsoft To Do tasks here.{/if}
    </p>
    <button class="primary" type="button" onclick={() => void openSettings()}>Open Settings</button>
  {:else if markdown}
    <h2>{invalid ? "Reconnect your notes folder" : "Keep your tasks on this PC"}</h2>
    <LocalStart {ui} {invalid} />
  {:else if notion}
    <h2>{invalid ? "Reconnect your Notion integration" : "Connect your Notion integration"}</h2>
    <p class="help">
      {invalid ? "Notion no longer accepts the saved token. Paste a new one." : "Paste your Notion integration token."}
      In Notion, create an internal integration under Settings → Connections → Develop or manage integrations, and copy its secret. Then share your task database with it.
    </p>
  {:else}
    <h2>{invalid ? "Reconnect your Todoist account" : "Connect your Todoist account"}</h2>
    <p class="help">
      {invalid ? "Todoist no longer accepts the saved token. Paste a new one." : "Paste your personal API token."}
      You can copy it in Todoist under Settings → Integrations → Developer.
    </p>
  {/if}

  {#if !google && !microsoft && !markdown}
    <input type="password" bind:value={token} placeholder={notion ? "Integration token" : "API token"} aria-label={notion ? "Notion integration token" : "Todoist API token"} autocomplete="off" spellcheck="false" disabled={busy} />
    <button class="primary" type="submit" disabled={busy || token.trim() === ""}>
      {busy ? "Connecting…" : "Connect"}
    </button>
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if notion && connectedNow}
    <p class="help">Now choose the database in Settings.</p>
    <button class="plain" type="button" onclick={() => void openSettings()}>Open settings</button>
  {/if}
  {#if pending > 0}
    <p class="help">{waitingForAccount(pending)}</p>
  {/if}
  <p class="note">{google || microsoft ? "The sign-in is stored in Windows Credential Manager on this PC." : markdown ? "No account and no internet needed: your tasks stay on this PC, unless you keep the folder in OneDrive or Dropbox." : "The token is stored in Windows Credential Manager on this PC."}</p>
  {#each others as other (other.kind)}
    <button class="quiet" type="button" disabled={switching || busy || signingIn} onclick={() => void useOther(other)}>{other.kind === "markdown" ? "Keep tasks on this PC instead" : `Use ${other.name} instead`}</button>
  {/each}
</form>

<style>
  .connect {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 22px 4px 8px;
    text-align: center;
  }

  svg {
    color: var(--text-3);
  }

  h2 {
    margin: 0;
    font-size: calc(var(--text-size) + 1px);
    font-weight: 600;
  }

  p {
    margin: 0;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  input {
    width: 100%;
    margin-top: 6px;
  }

  .primary {
    width: 100%;
    padding: 6px 12px;
    border: 0;
    border-radius: var(--radius-control);
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
    cursor: default;
    transition: filter 120ms ease;
  }

  .primary:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .primary:disabled {
    opacity: 0.45;
  }

  .primary:focus-visible {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }

  .error {
    color: var(--overdue);
  }

  .plain,
  .quiet {
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    font-size: var(--text-size-small);
    color: var(--text);
    cursor: default;
  }

  .quiet {
    border-color: transparent;
    background: transparent;
    color: var(--text-3);
  }

  .quiet:hover:not(:disabled) {
    color: var(--text-2);
    text-decoration: underline;
  }

  .plain:hover {
    background: var(--fill-active);
  }

  .plain:focus-visible,
  .quiet:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .quiet:disabled {
    opacity: 0.45;
  }

  .back {
    align-self: flex-start;
  }

  .note {
    margin-top: 2px;
    color: var(--text-3);
  }
</style>
