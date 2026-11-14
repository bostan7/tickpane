<script lang="ts">
  // A text with the places a search found marked. The text is the user's own:
  // it goes in as text nodes only, never as HTML.
  import { markParts } from "../lib/find";
  import type { Range } from "../lib/search";

  let {
    text,
    marks,
  }: {
    text: string;
    /** Where the search found something, as offsets into `text`. */
    marks: Range[];
  } = $props();

  const parts = $derived(markParts(text, marks));
</script>

<!-- On one line: the template must add no spaces between the pieces. -->
{#each parts as part, index (index)}{#if part.marked}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}

<style>
  mark {
    border-radius: 2px;
    background: var(--search-mark);
    color: var(--search-mark-text);
  }
</style>
