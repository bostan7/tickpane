<script lang="ts">
  // The "On this PC, no account" block: what it does, the one-click choice,
  // the folder dialog, and the honest limits. Used by the first-start chooser
  // and by the connect screen of the Markdown notes source.
  import { pickMarkdownFolder, useThisPc, type UiState } from "../lib/backend";
  import { testRunNote, THIS_PC_FALLBACK_PLACE, THIS_PC_LIMITS, thisPcNote, thisPcPlace, thisPcSentence } from "../lib/local-start";

  let { ui, invalid = false }: { ui: UiState | null; invalid?: boolean } = $props();

  let busy = $state<"one-click" | "folder" | null>(null);
  let error = $state<string | null>(null);

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");
  const place = $derived(ui ? thisPcPlace(ui) : THIS_PC_FALLBACK_PLACE);
  /** The whole path of the note, on hover. */
  const full = $derived((ui && thisPcNote(ui)) ?? undefined);

  async function oneClick() {
    if (busy) return;
    busy = "one-click";
    error = null;
    try {
      // On success the backend switches the widget to the task list.
      await useThisPc(null);
    } catch (reason) {
      error = messageOf(reason);
    } finally {
      busy = null;
    }
  }

  async function chooseFolder() {
    if (busy) return;
    busy = "folder";
    error = null;
    try {
      const folder = await pickMarkdownFolder();
      // Cancelled: nothing to say.
      if (folder !== null) await useThisPc(folder);
    } catch (reason) {
      error = messageOf(reason);
    } finally {
      busy = null;
    }
  }
</script>

<div class="local">
  {#if invalid}
    <p class="help">Tickpane cannot read the saved notes folder. Choose it again.</p>
    <button class="primary" type="button" disabled={busy !== null} onclick={() => void chooseFolder()}>{busy === "folder" ? "Connecting…" : "Choose the folder…"}</button>
    <button class="plain" type="button" disabled={busy !== null} onclick={() => void oneClick()}>{busy === "one-click" ? "Setting up…" : "Keep my tasks on this PC"}</button>
  {:else}
    <p class="help" title={full}>{thisPcSentence(place)}</p>
    <button class="primary" type="button" disabled={busy !== null} onclick={() => void oneClick()}>{busy === "one-click" ? "Setting up…" : "Keep my tasks on this PC"}</button>
    <button class="quiet" type="button" title="An Obsidian vault, or a folder in OneDrive or Dropbox" disabled={busy !== null} onclick={() => void chooseFolder()}>{busy === "folder" ? "Connecting…" : "Choose another folder…"}</button>
    <!-- For a folder people already have, such as a vault: what Tickpane writes there, said before the dialog. -->
    <p class="note folder-note">Tickpane changes only task lines; try it on a copy first.</p>
  {/if}
  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  {#if ui?.markdown.testRoot}
    <p class="note">{testRunNote(ui.markdown.testRoot)}</p>
  {/if}
  <div class="limits">
    <p class="limits-title">Good to know</p>
    <ul>
      {#each THIS_PC_LIMITS as limit (limit)}
        <li>{limit}</li>
      {/each}
    </ul>
  </div>
</div>

<style>
  .local {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
  }

  /* Right under the button it is about. */
  .folder-note {
    margin-top: -4px;
    font-size: var(--text-size-caption);
    text-align: center;
  }

  p {
    margin: 0;
    font-size: var(--text-size-small);
    color: var(--text-2);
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

  .plain,
  .quiet {
    align-self: center;
    padding: 4px 10px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    font-size: var(--text-size-small);
    color: var(--text);
    cursor: default;
  }

  .plain:hover:not(:disabled) {
    background: var(--fill-active);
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

  .plain:focus-visible,
  .quiet:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .plain:disabled,
  .quiet:disabled {
    opacity: 0.45;
  }

  .error {
    color: var(--overdue);
  }

  .note {
    color: var(--text-3);
  }

  .limits {
    margin-top: 2px;
    text-align: left;
  }

  .limits-title {
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-3);
  }

  ul {
    margin: 3px 0 0;
    padding-left: 16px;
    font-size: var(--text-size-caption);
    color: var(--text-3);
  }

  li + li {
    margin-top: 1px;
  }
</style>
