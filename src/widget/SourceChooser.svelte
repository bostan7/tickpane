<script lang="ts">
  // The first start: where should the tasks be kept? "On this PC, no account"
  // is the main choice; the accounts are the alternative under it.
  import { setSource, type SourceKind, type UiState } from "../lib/backend";
  import LocalStart from "./LocalStart.svelte";

  let { ui, onpick }: { ui: UiState; onpick: (kind: SourceKind) => void } = $props();

  const accounts: { kind: SourceKind; name: string }[] = [
    { kind: "todoist", name: "Todoist" },
    { kind: "notion", name: "Notion" },
    { kind: "googletasks", name: "Google Tasks" },
    { kind: "microsofttodo", name: "Microsoft To Do" },
  ];

  let switching = $state<SourceKind | null>(null);
  let error = $state<string | null>(null);

  async function pick(kind: SourceKind) {
    if (switching) return;
    switching = kind;
    error = null;
    try {
      if (ui.source.kind !== kind) await setSource(kind);
      onpick(kind);
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    } finally {
      switching = null;
    }
  }
</script>

<div class="chooser">
  <h2>Where should Tickpane keep your tasks?</h2>

  <section class="main" aria-labelledby="this-pc-title">
    <div class="title">
      <h3 id="this-pc-title">On this PC</h3>
      <span class="tag">No account</span>
    </div>
    <LocalStart {ui} />
  </section>

  <section class="accounts" aria-labelledby="accounts-title">
    <h3 id="accounts-title">Or use an account</h3>
    <div class="buttons">
      {#each accounts as account (account.kind)}
        <button class="plain" type="button" disabled={switching !== null} onclick={() => void pick(account.kind)}>{account.name}</button>
      {/each}
    </div>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
  </section>
</div>

<style>
  .chooser {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 6px 2px 8px;
  }

  h2 {
    margin: 0;
    font-size: calc(var(--text-size) + 1px);
    font-weight: 600;
    text-align: center;
  }

  h3 {
    margin: 0;
    font-size: var(--text-size);
    font-weight: 600;
  }

  .main {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .title {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .main h3 {
    font-size: calc(var(--text-size) + 1px);
  }

  .tag {
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    font-size: var(--text-size-caption);
    color: var(--accent);
  }

  .accounts {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .accounts h3 {
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .plain {
    flex: 1 1 auto;
    padding: 5px 10px;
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

  .plain:disabled {
    opacity: 0.45;
  }

  .plain:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .error {
    margin: 0;
    font-size: var(--text-size-small);
    color: var(--overdue);
  }
</style>
