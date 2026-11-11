<script lang="ts">
  // The round button that completes a task, in the colour of its priority.
  // A task that cannot be completed, which Todoist uses as a heading, gets a
  // dot in its place. Used by the rows and by an opened task's subtasks.
  let {
    level,
    label,
    completable = true,
    oncomplete,
  }: {
    /** 1 (P1, urgent) to 4 (normal), as the Todoist apps number them. */
    level: 1 | 2 | 3 | 4;
    /** The task's name, for the button's "Complete …". */
    label: string;
    completable?: boolean;
    oncomplete: () => void;
  } = $props();
</script>

{#if completable}
  <button class="tick p{level}" type="button" aria-label="Complete {label}" title="Complete · priority {level}" onclick={oncomplete}>
    <span class="ring">
      <svg class="check" width="9" height="9" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <path d="M2.6 6.4 5 8.7l4.4-5" />
      </svg>
    </span>
  </button>
{:else}
  <!-- Todoist does not let this one be completed; it serves as a heading. -->
  <span class="tick" aria-hidden="true"><span class="bullet"></span></span>
{/if}

<style>
  /* The ring is 15px; the button around it is larger so it is easy to hit. */
  .tick {
    display: grid;
    flex: none;
    place-items: center;
    width: 22px;
    height: 22px;
    margin: -2px -3.5px 0;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    color: var(--priority);
    cursor: default;
  }

  .tick.p1 {
    --priority: var(--p1);
  }

  .tick.p2 {
    --priority: var(--p2);
  }

  .tick.p3 {
    --priority: var(--p3);
  }

  .tick.p4 {
    --priority: var(--text-3);
  }

  .ring {
    display: grid;
    place-items: center;
    width: 15px;
    height: 15px;
    border: 1.5px solid var(--priority);
    border-radius: 50%;
    background: color-mix(in srgb, var(--priority) 14%, transparent);
    transition: background-color 120ms ease;
  }

  .p4 .ring {
    background: transparent;
  }

  .check {
    opacity: 0;
    transition: opacity 120ms ease;
  }

  .tick:hover .ring,
  .tick:focus-visible .ring {
    background: color-mix(in srgb, var(--priority) 30%, transparent);
  }

  .tick:hover .check,
  .tick:focus-visible .check {
    opacity: 1;
  }

  .tick:active .ring {
    background: var(--priority);
  }

  .tick:active .check {
    color: var(--on-tick);
  }

  .bullet {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--text-3);
  }

  .tick:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
