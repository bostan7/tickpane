<script lang="ts">
  // The changes waiting to be sent, shown in place of the tasks. Each row can be
  // discarded; one that may already have reached the service asks first. Esc
  // cancels such a question first, then closes the list (the widget layers Esc).
  import { onMount } from "svelte";
  import type { PendingRow } from "../lib/pending";

  interface Props {
    /** Each row names its own source (`sourceName`), which its texts speak of. */
    rows: PendingRow[];
    /** Several sources are shown: each row shows its source's mark and name. */
    multi?: boolean;
    /** Rejects when the discard failed (the widget has said why). */
    ondiscard: (row: PendingRow) => Promise<void>;
    onclose: () => void;
  }

  let { rows, multi = false, ondiscard, onclose }: Props = $props();

  /** The row that is being asked about. */
  let asking = $state<string | null>(null);
  /** Discards asked for, so that a second click does not ask again. */
  let sent = $state<string[]>([]);
  let closeButton = $state<HTMLButtonElement>();

  function discard(row: PendingRow) {
    if (row.question !== null && asking !== row.id) {
      asking = row.id;
      return;
    }
    if (sent.includes(row.id)) return;
    asking = null;
    sent = [...sent, row.id];
    // A discard that failed can be tried again.
    void ondiscard(row).catch(() => (sent = sent.filter((id) => id !== row.id)));
  }

  function keydown(event: KeyboardEvent) {
    if (event.key === "Escape" && asking !== null) {
      event.preventDefault();
      asking = null;
    }
  }

  // Opened from the keyboard (during a peek, say), the keyboard comes along.
  onMount(() => {
    if (document.activeElement?.closest("footer")) closeButton?.focus();
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section class="pending" aria-labelledby="pending-title" onkeydown={keydown}>
  <header class="pending-head">
    <h2 id="pending-title">Waiting to send</h2>
    <span class="count">{rows.length}</span>
    <button class="close" type="button" aria-label="Back to the tasks" title="Back to the tasks (Esc)" bind:this={closeButton} onclick={onclose}>
      <svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
        <path d="M3 3l6 6M9 3l-6 6" />
      </svg>
    </button>
  </header>

  {#if rows.length === 0}
    <p class="empty">Nothing is waiting to be sent.</p>
  {:else}
    <ul class="pending-rows">
      {#each rows as row (row.id)}
        <li class="pending-row">
          <svg class="mark" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <circle cx="8" cy="8" r="6.2" />
            <path d="M8 4.6V8l2.2 1.4" />
          </svg>
          <span class="text">
            <span class="name" title={row.label}>{row.label}</span>
            <span class="meta" title={row.detail ?? undefined}>
              {#if multi && row.source}
                <span class="source-mark" style:background="var(--source-{row.source})" role="img" aria-label={row.sourceName} title={row.sourceName}></span>
                <span class="source-name">{row.sourceName} ·</span>
              {/if}
              <span class="when">{row.when}</span>
              {#if row.tries}<span class="tries">{row.tries}</span>{/if}
            </span>
            {#if asking === row.id && row.question}
              <span class="question" role="alert">{row.question}</span>
            {/if}
          </span>
          {#if asking === row.id}
            <span class="buttons">
              <button class="discard" type="button" onclick={() => discard(row)}>Discard</button>
              <button class="keep" type="button" onclick={() => (asking = null)}>Keep</button>
            </span>
          {:else}
            <button class="discard" type="button" disabled={sent.includes(row.id)} title="Forget this change; {row.sourceName} is not told" onclick={() => discard(row)}>Discard</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .pending {
    padding-bottom: 4px;
  }

  .pending-head {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 0 0 4px;
    padding: 4px 0;
    border-bottom: 1px solid var(--hairline);
  }

  h2 {
    margin: 0;
    font-size: var(--text-size-small);
    font-weight: 600;
    color: var(--text-2);
  }

  .count {
    flex: 1;
    font-size: var(--text-size-small);
    color: var(--text-3);
  }

  .close {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .close:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .empty {
    margin: 0;
    padding: 18px 0 8px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    text-align: center;
  }

  .pending-rows {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .pending-row {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 5px 0;
  }

  .pending-row + .pending-row {
    border-top: 1px solid var(--done-edge);
  }

  .mark {
    flex: none;
    color: var(--pending-mark);
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .name {
    overflow: hidden;
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-size: var(--text-size-caption);
    color: var(--text-3);
    white-space: nowrap;
  }

  .when {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tries {
    flex: none;
  }

  /* Several sources shown: the dot that marks the change's source, and its name. */
  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  .source-name {
    flex: none;
  }

  .question {
    margin-top: 2px;
    font-size: var(--text-size-caption);
    color: var(--warn);
    white-space: normal;
  }

  .buttons {
    display: flex;
    flex: none;
    gap: 4px;
  }

  .discard,
  .keep {
    flex: none;
    padding: 2px 9px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--done-surface);
    font-size: var(--text-size-small);
    color: var(--accent);
    cursor: default;
  }

  .keep {
    color: var(--text-2);
  }

  .discard:hover:not(:disabled),
  .keep:hover {
    background: var(--fill-hover);
  }

  .discard:disabled {
    opacity: 0.45;
  }

  .close:focus-visible,
  .discard:focus-visible,
  .keep:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
