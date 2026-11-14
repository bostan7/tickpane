<script lang="ts">
  // The search field, where the add box sits. What is typed updates the list
  // under it at once (the widget does the finding). Esc clears and closes it,
  // Down goes to the first result and Enter opens it.
  import { onMount } from "svelte";

  let {
    query = $bindable(""),
    status,
    title,
    onclose,
    ondown,
    onenter,
  }: {
    query?: string;
    /** The line under the field: a hint, or how many tasks match. */
    status: string;
    /** The field's tooltip: what is searched. */
    title: string;
    /** Esc: the widget clears the search and goes back to the view. */
    onclose: () => void;
    /** Down: the keyboard goes to the first result. */
    ondown: () => void;
    /** Enter: the first result opens in its list. */
    onenter: () => void;
  } = $props();

  let field = $state<HTMLInputElement>();

  onMount(() => field?.focus());

  /** Puts the cursor in the field, with what is typed selected if `select`. */
  export function focusField(select: boolean) {
    field?.focus();
    if (select) field?.select();
  }

  function clear() {
    query = "";
    field?.focus();
  }

  function onkeydown(event: KeyboardEvent) {
    if (event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
    if (event.key === "Escape") {
      // Said to be dealt with, so that the same Esc does not also end a peek.
      event.preventDefault();
      onclose();
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      ondown();
    } else if (event.key === "Enter") {
      event.preventDefault();
      onenter();
    }
  }
</script>

<div class="search" role="search">
  <div class="field">
    <svg class="glass" width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
      <circle cx="7" cy="7" r="4.3" />
      <path d="M10.2 10.2 13.5 13.5" />
    </svg>
    <input
      bind:this={field}
      bind:value={query}
      type="text"
      role="searchbox"
      aria-label="Search tasks"
      aria-describedby="search-status"
      placeholder="Search tasks"
      {title}
      autocomplete="off"
      spellcheck="false"
      {onkeydown}
    />
    {#if query !== ""}
      <button class="clear" type="button" aria-label="Clear the search" title="Clear" onclick={clear}>
        <svg width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true">
          <path d="M3 3l6 6M9 3l-6 6" />
        </svg>
      </button>
    {/if}
  </div>
  <p class="note" id="search-status" aria-live="polite">{status}</p>
</div>

<style>
  .search {
    padding: 0 var(--window-padding) 8px;
  }

  .field {
    position: relative;
    display: flex;
    align-items: center;
  }

  .glass {
    position: absolute;
    left: 9px;
    color: var(--text-3);
    pointer-events: none;
  }

  input {
    flex: 1;
    min-width: 0;
    padding-left: 28px;
    padding-right: 28px;
  }

  .clear {
    position: absolute;
    right: 4px;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-2);
    cursor: default;
  }

  .clear:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .clear:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .note {
    margin: 5px 1px 0;
    overflow: hidden;
    font-size: var(--text-size-smaller);
    color: var(--text-3);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
