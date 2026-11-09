<script lang="ts">
  import { onMount } from "svelte";

  let {
    onadd,
    onclose,
  }: {
    /** Resolves to a line saying what was added; rejects with a message for the user. */
    onadd: (text: string) => Promise<string>;
    onclose: () => void;
  } = $props();

  /** How long "Added to …" stays up. */
  const CONFIRMATION_MS = 8000;

  let text = $state("");
  let busy = $state(false);
  let note = $state<{ tone: "ok" | "error"; text: string } | null>(null);
  let field = $state<HTMLInputElement>();
  let noteTimer: ReturnType<typeof setTimeout> | undefined;

  onMount(() => {
    field?.focus();
    return () => clearTimeout(noteTimer);
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const typed = text.trim();
    if (busy || typed === "") return;
    busy = true;
    note = null;
    clearTimeout(noteTimer);
    try {
      const added = await onadd(typed);
      // Ready for the next one; the text stays if adding failed.
      text = "";
      note = { tone: "ok", text: added };
      noteTimer = setTimeout(() => (note = null), CONFIRMATION_MS);
    } catch (reason) {
      note = { tone: "error", text: typeof reason === "string" ? reason : "Something went wrong. Try again." };
    } finally {
      busy = false;
      // Back to the field, wherever the press came from, ready for the next task or another try.
      field?.focus();
    }
  }

  function closeOnEscape(event: KeyboardEvent) {
    if (event.key === "Escape") onclose();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form class="add" onsubmit={submit} onkeydown={closeOnEscape}>
  <div class="row">
    <input
      bind:this={field}
      bind:value={text}
      type="text"
      aria-label="New task"
      placeholder="Add a task, e.g. Dentist tomorrow 9am p1"
      title="Todoist reads dates, #project, @label and p1 to p4 from the text."
      autocomplete="off"
      spellcheck="false"
      readonly={busy}
    />
    <button class="go" type="submit" aria-label="Add" title="Add task (Enter)" aria-busy={busy} disabled={text.trim() === ""}>
      <svg class:busy width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M13 3.5v4a2 2 0 0 1-2 2H3.5" />
        <path d="M6.5 6.5l-3 3 3 3" />
      </svg>
    </button>
  </div>
  {#if note}
    <p class="note {note.tone}" role={note.tone === "error" ? "alert" : "status"}>{note.text}</p>
  {/if}
</form>

<style>
  .add {
    padding: 0 18px 8px;
  }

  .row {
    display: flex;
    gap: 5px;
  }

  input {
    flex: 1;
    min-width: 0;
  }

  .go {
    display: grid;
    flex: none;
    place-items: center;
    width: 32px;
    padding: 0;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .go:hover:not(:disabled) {
    background: var(--fill-hover);
    color: var(--text);
  }

  .go:disabled {
    opacity: 0.4;
  }

  .go:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .busy {
    animation: pulse 900ms ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  .note {
    margin: 5px 1px 0;
    overflow: hidden;
    font-size: 11.5px;
    color: var(--text-2);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .note.ok {
    color: var(--ok);
  }

  .note.error {
    color: var(--overdue);
    white-space: normal;
  }

  @media (prefers-reduced-motion: reduce) {
    .busy {
      animation: none;
    }
  }
</style>
