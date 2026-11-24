<script lang="ts">
  // The "Back up and restore" block of the settings. Export writes one file;
  // Import shows what the chosen file would change and only restores after
  // "Restore". A backup never signs in or connects a source; it can change which connected sources are shown. Wording and
  // decisions are in src/lib/backup.ts.
  import { applyBackup, exportBackup, pickBackup, previewBackup, type BackupPreview } from "../lib/backend";
  import {
    errorText,
    hasAnythingToRestore,
    ignoredLine,
    NOTHING_TO_RESTORE,
    notionMappingLine,
    originLine,
    RESTORED_TEXT,
    savedText,
    skinLine,
    calendarsLine,
    changeLine,
  } from "../lib/backup";

  let exporting = $state(false);
  let saved = $state<string | null>(null);

  let picking = $state(false);
  let path = $state<string | null>(null);
  let preview = $state<BackupPreview | null>(null);
  let restoring = $state(false);
  /** What came back from a restore: a note, then "Restored.". */
  let result = $state<{ note: string | null } | null>(null);
  let error = $state<string | null>(null);

  const busy = $derived(exporting || picking || restoring);
  const anything = $derived(preview ? hasAnythingToRestore(preview) : false);
  const notion = $derived(preview ? notionMappingLine(preview.notionMapping) : null);
  const calendars = $derived(preview ? calendarsLine(preview.calendars) : null);
  const ignored = $derived(preview ? ignoredLine(preview.ignored) : null);

  async function exportIt() {
    if (busy) return;
    exporting = true;
    error = null;
    saved = null;
    result = null;
    try {
      saved = savedText(await exportBackup());
    } catch (reason) {
      error = errorText(reason);
    } finally {
      exporting = false;
    }
  }

  async function importIt() {
    if (busy) return;
    picking = true;
    error = null;
    saved = null;
    result = null;
    try {
      const chosen = await pickBackup();
      if (!chosen) return;
      const next = await previewBackup(chosen);
      path = chosen;
      preview = next;
    } catch (reason) {
      error = errorText(reason);
    } finally {
      picking = false;
    }
  }

  async function restore() {
    if (restoring || !path) return;
    restoring = true;
    error = null;
    try {
      const note = await applyBackup(path);
      result = { note: note ?? null };
      close();
    } catch (reason) {
      error = errorText(reason);
    } finally {
      restoring = false;
    }
  }

  function close() {
    preview = null;
    path = null;
  }

  /** What opens at the bottom of the screen must not open out of sight. */
  function reveal(node: HTMLElement) {
    node.scrollIntoView({ block: "nearest" });
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key === "Escape" && preview && !restoring) {
      event.stopPropagation();
      close();
    }
  }
</script>

<section aria-labelledby="backup-heading">
  <h2 id="backup-heading">Back up and restore</h2>
  <p class="note">A backup holds your settings, the Notion mapping, the calendars you chose and your installed skins. It never holds a sign-in.</p>

  <div class="choices">
    <button class="button" type="button" disabled={busy || preview !== null} onclick={() => void exportIt()}>{exporting ? "Saving…" : "Export…"}</button>
    <button class="button" type="button" disabled={busy || preview !== null} onclick={() => void importIt()}>{picking ? "Reading…" : "Import…"}</button>
  </div>

  {#if saved}<p class="note" role="status">{saved}</p>{/if}

  {#if preview}
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div class="card" role="group" aria-labelledby="backup-preview-title" use:reveal onkeydown={onKeydown}>
      <p class="name" id="backup-preview-title">Restore this backup?</p>
      <p class="note path">{originLine(preview)}</p>

      {#if anything}
        <ul class="list" aria-label="What would change">
          {#each preview.changes as change (change.setting)}
            <li>{changeLine(change)}</li>
          {/each}
          {#each preview.skins as skin (skin.file)}
            <li class:problem={!skin.ok}>{skinLine(skin)}</li>
          {/each}
          {#if notion}<li class:problem={preview.notionMapping === "invalid"}>{notion}</li>{/if}
          {#if calendars}<li>{calendars}</li>{/if}
        </ul>
      {:else}
        <p class="note">{NOTHING_TO_RESTORE}</p>
        {#if preview.skins.length > 0 || notion || calendars}
          <ul class="list" aria-label="In the file">
            {#each preview.skins as skin (skin.file)}
              <li class:problem={!skin.ok}>{skinLine(skin)}</li>
            {/each}
            {#if notion}<li class:problem={preview.notionMapping === "invalid"}>{notion}</li>{/if}
            {#if calendars}<li>{calendars}</li>{/if}
          </ul>
        {/if}
      {/if}

      {#if ignored}<p class="note warn">{ignored}</p>{/if}
      {#if preview.sourceNote}<p class="note quiet">{preview.sourceNote}</p>{/if}

      <div class="choices">
        {#if anything}
          <button class="button primary" type="button" disabled={restoring} onclick={() => void restore()}>{restoring ? "Restoring…" : "Restore"}</button>
          <button class="button" type="button" disabled={restoring} onclick={close}>Cancel</button>
        {:else}
          <button class="button" type="button" onclick={close}>Close</button>
        {/if}
      </div>
    </div>
  {/if}

  {#if result}
    {#if result.note}<p class="note warn" role="status">{result.note}</p>{/if}
    <p class="note" role="status">{RESTORED_TEXT}</p>
  {/if}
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

  .name {
    font-size: var(--text-size);
    font-weight: 600;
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

  .note.warn {
    color: var(--warn);
  }

  .note.error {
    color: var(--overdue);
  }

  .note.path {
    user-select: text;
    -webkit-user-select: text;
  }

  .card {
    scroll-margin: 14px;
    margin-top: 10px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 8px 0 0;
    padding: 0 0 0 16px;
    font-size: var(--text-size-small);
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .list li.problem {
    color: var(--warn);
  }

  .choices {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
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

  .button.primary {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    font-weight: 600;
    color: var(--accent);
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
