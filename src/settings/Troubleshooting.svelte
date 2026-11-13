<script lang="ts">
  // The "Troubleshooting" block of the settings: the diagnostics for a bug
  // report, and the log folder. Wording is in src/lib/backup.ts.
  import { onDestroy } from "svelte";
  import { diagnosticsReport, openLogFolder } from "../lib/backend";
  import { COPIED_TEXT, DIAGNOSTICS_HINT, errorText } from "../lib/backup";

  let copying = $state(false);
  let copied = $state(false);
  let opening = $state(false);
  let error = $state<string | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;

  onDestroy(() => clearTimeout(timer));

  async function copy() {
    if (copying) return;
    copying = true;
    error = null;
    copied = false;
    try {
      const text = await diagnosticsReport();
      await navigator.clipboard.writeText(text);
      copied = true;
      clearTimeout(timer);
      timer = setTimeout(() => (copied = false), 4000);
    } catch (reason) {
      error = errorText(reason);
    } finally {
      copying = false;
    }
  }

  async function openFolder() {
    if (opening) return;
    opening = true;
    error = null;
    try {
      await openLogFolder();
    } catch (reason) {
      error = errorText(reason);
    } finally {
      opening = false;
    }
  }
</script>

<section aria-labelledby="troubleshooting-heading">
  <h2 id="troubleshooting-heading">Troubleshooting</h2>
  <p class="note">{DIAGNOSTICS_HINT}</p>
  <div class="choices">
    <button class="button" type="button" disabled={copying} onclick={() => void copy()}>{copying ? "Copying…" : "Copy diagnostics"}</button>
    <button class="button" type="button" disabled={opening} onclick={() => void openFolder()}>Open log folder</button>
    {#if copied}<span class="ok" role="status">{COPIED_TEXT}</span>{/if}
  </div>
  {#if error}<p class="note error" role="alert">{error}</p>{/if}
</section>

<style>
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

  .note {
    margin-top: 3px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.error {
    color: var(--overdue);
  }

  .choices {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .ok {
    font-size: var(--text-size-small);
    color: var(--text-2);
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

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
