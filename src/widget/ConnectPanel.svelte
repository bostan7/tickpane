<script lang="ts">
  import { connectSource, openSettings, setSource, type SourceInfo, type SourceKind } from "../lib/backend";

  let {
    invalid,
    kind = "todoist",
    other = null,
  }: {
    /** The service rejected a token that used to work, as opposed to none being saved yet. */
    invalid: boolean;
    /** The source being connected. */
    kind?: SourceKind;
    /** The other source, for a quiet "Use … instead"; null where there is nothing to switch to. */
    other?: SourceInfo | null;
  } = $props();

  const notion = $derived(kind === "notion");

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

  async function useOther() {
    if (!other || switching) return;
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

<form class="connect" onsubmit={submit}>
  <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <circle cx="8" cy="15" r="4.2" />
    <path d="M11 12l8.5-8.5" />
    <path d="M16 7l2.6 2.6" />
  </svg>
  {#if notion}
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

  <input type="password" bind:value={token} placeholder={notion ? "Integration token" : "API token"} aria-label={notion ? "Notion integration token" : "Todoist API token"} autocomplete="off" spellcheck="false" disabled={busy} />
  <button class="primary" type="submit" disabled={busy || token.trim() === ""}>
    {busy ? "Connecting…" : "Connect"}
  </button>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if notion && connectedNow}
    <p class="help">Now choose the database in Settings.</p>
    <button class="plain" type="button" onclick={() => void openSettings()}>Open settings</button>
  {/if}
  <p class="note">The token is stored in Windows Credential Manager on this PC.</p>
  {#if other}
    <button class="quiet" type="button" disabled={switching || busy} onclick={() => void useOther()}>Use {other.name} instead</button>
  {/if}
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

  .note {
    margin-top: 2px;
    color: var(--text-3);
  }
</style>
