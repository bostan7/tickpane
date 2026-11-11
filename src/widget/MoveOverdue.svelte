<script lang="ts">
  // The control in the heading of the Overdue list that moves every overdue
  // task to today. One click would change many tasks, so the first click only
  // asks, in place, and nothing is sent until the answer is "Move". Asking
  // first was chosen over undoing afterwards: taking the move back would be a
  // second round of changes that can itself fail halfway.

  let {
    count,
    onmove,
  }: {
    /** How many tasks would be moved. */
    count: number;
    /** Moves them. Resolves when Todoist has answered, whatever the answer. */
    onmove: () => Promise<void>;
  } = $props();

  /** How long the question stays up before it is taken back. */
  const QUESTION_MS = 8000;

  let asking = $state(false);
  let busy = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => () => clearTimeout(timer));

  function ask() {
    asking = true;
    clearTimeout(timer);
    timer = setTimeout(() => (asking = false), QUESTION_MS);
  }

  function cancel() {
    asking = false;
    clearTimeout(timer);
  }

  async function move() {
    if (busy) return;
    clearTimeout(timer);
    busy = true;
    try {
      await onmove();
    } finally {
      busy = false;
      asking = false;
    }
  }

  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !asking || busy) return;
    // Said to be dealt with, so that the same Esc does not also end a peek.
    event.preventDefault();
    cancel();
  }
</script>

<svelte:window onkeydown={cancelOnEscape} />

{#if busy}
  <span class="moving" role="status">Moving…</span>
{:else if asking}
  <span class="ask" role="group" aria-label="Move overdue tasks to today">
    <span class="question">Move {count === 1 ? "it" : `all ${count}`} to today?</span>
    <button class="choice yes" type="button" onclick={move}>Move</button>
    <button class="choice" type="button" onclick={cancel}>Cancel</button>
  </span>
{:else}
  <button class="start" type="button" title="Move every overdue task to today. Times of day and repeats are kept." onclick={ask}>Move to today</button>
{/if}

<style>
  .start,
  .choice {
    flex: none;
    padding: 1px 7px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font-size: var(--text-size-smaller);
    font-weight: 600;
    cursor: default;
    transition: background-color 120ms ease;
  }

  .start {
    margin-right: -7px;
    color: var(--text-2);
  }

  .start:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .ask {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 2px;
    margin-right: -7px;
  }

  .question,
  .moving {
    flex: none;
    font-size: var(--text-size-smaller);
    font-weight: 400;
    color: var(--text);
  }

  .question {
    margin-right: 4px;
  }

  .choice {
    color: var(--text-2);
  }

  .choice.yes {
    color: var(--accent);
  }

  .choice:hover {
    background: var(--fill-hover);
  }

  .start:focus-visible,
  .choice:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
