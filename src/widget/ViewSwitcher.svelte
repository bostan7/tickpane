<script lang="ts">
  import { colorOf, type Project, type SavedFilter } from "../lib/todoist";
  import { projectChoices, type View, type ViewOptions } from "../lib/views";

  let {
    view,
    title,
    projects,
    options = {},
    filters,
    showProjects = true,
    showFilters = true,
    filtersTitle = "Filters",
    onselect,
  }: {
    view: View;
    title: string;
    projects: Project[];
    /** What the views know of the shown sources: in multi mode the projects are listed under each source's name. */
    options?: ViewOptions;
    filters: SavedFilter[];
    /** A shown source has projects: the menu lists them; without, "All tasks" is the one list of tasks. */
    showProjects?: boolean;
    /** A shown source has saved filters and filter queries (Todoist). */
    showFilters?: boolean;
    /** The heading over the filters: whose they are, in multi mode ("Todoist filters"). */
    filtersTitle?: string;
    onselect: (view: View) => void;
  } = $props();

  let open = $state(false);
  let query = $state("");
  let root = $state<HTMLDivElement>();

  /** With one source, its project tree under "Projects"; in multi mode, each source's under its own name. */
  const choices = $derived(projectChoices(projects, options));

  function choose(next: View) {
    open = false;
    onselect(next);
  }

  function submitQuery(event: SubmitEvent) {
    event.preventDefault();
    const typed = query.trim();
    if (typed === "") return;
    query = "";
    choose({ kind: "filter", query: typed, name: null });
  }

  function closeOnOutsidePress(event: PointerEvent) {
    if (open && root && !root.contains(event.target as Node)) open = false;
  }

  function closeOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open) return;
    // Said to be dealt with, so that the same Esc does not also end a peek.
    event.preventDefault();
    open = false;
  }
</script>

<svelte:window onpointerdown={closeOnOutsidePress} onkeydown={closeOnEscape} />

<div class="switcher" bind:this={root}>
  <button class="title" type="button" aria-haspopup="menu" aria-expanded={open} title="Change view" onclick={() => (open = !open)}>
    <span class="name">{title}</span>
    <svg class="chevron" class:open width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M2.5 4.5 6 8l3.5-3.5" />
    </svg>
  </button>

  {#if open}
    <div class="menu" role="menu" aria-label="Views">
      <button type="button" role="menuitemradio" aria-checked={view.kind === "today"} onclick={() => choose({ kind: "today" })}>Today</button>
      <button type="button" role="menuitemradio" aria-checked={view.kind === "day"} title="Today laid out by time, with your events" onclick={() => choose({ kind: "day" })}>Timeline</button>
      <button type="button" role="menuitemradio" aria-checked={view.kind === "upcoming"} onclick={() => choose({ kind: "upcoming" })}>Upcoming</button>
      <button type="button" role="menuitemradio" aria-checked={view.kind === "projects"} onclick={() => choose({ kind: "projects" })}>{showProjects ? "All projects" : "All tasks"}</button>

      {#if showProjects}
        {#each choices as choice (choice.source ?? "")}
          {#if choice.source && choice.name}
            <p class="heading source-heading"><span class="source-mark" style:background="var(--source-{choice.source})" aria-hidden="true"></span>{choice.name}</p>
          {:else}
            <p class="heading">Projects</p>
          {/if}
          {#each choice.projects as { project, depth } (project.id)}
            <button
              type="button"
              role="menuitemradio"
              aria-checked={view.kind === "project" && view.projectId === project.id}
              style:padding-left="{10 + depth * 14}px"
              onclick={() => choose({ kind: "project", projectId: project.id })}
            >
              <span class="dot" style:background={colorOf(project.color)}></span>
              <span class="item-name">{project.name}</span>
            </button>
          {/each}
        {/each}
      {/if}

      {#if showFilters}
      <p class="heading">{filtersTitle}</p>
      {#each filters as filter (filter.id)}
        <button
          type="button"
          role="menuitemradio"
          aria-checked={view.kind === "filter" && view.query === filter.query}
          title={filter.query}
          onclick={() => choose({ kind: "filter", query: filter.query, name: filter.name })}
        >
          <span class="item-name">{filter.name}</span>
        </button>
      {/each}
      <form onsubmit={submitQuery}>
        <input bind:value={query} type="text" placeholder="Type a filter, e.g. p1 & today" aria-label="Filter query" autocomplete="off" spellcheck="false" />
        <button class="apply" type="submit" aria-label="Apply filter" title="Apply filter" disabled={query.trim() === ""}>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M3 8h9.5" />
            <path d="M9 4.5 12.5 8 9 11.5" />
          </svg>
        </button>
      </form>
      {/if}
    </div>
  {/if}
</div>

<style>
  .switcher {
    position: relative;
    min-width: 0;
  }

  .title {
    display: flex;
    align-items: center;
    gap: 6px;
    /* The negative margins line the text up with the subtitle; add them back
       here or the button ends up narrower than its own label. */
    max-width: calc(100% + 14px);
    margin: -3px -7px;
    padding: 3px 7px;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    font-family: var(--font-display);
    font-size: var(--text-size-title);
    font-weight: 600;
    line-height: 1.25;
    cursor: default;
    transition: background-color 120ms ease;
  }

  .title:hover,
  .title[aria-expanded="true"] {
    background: var(--fill-hover);
  }

  .title:focus-visible,
  .menu button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -1px;
  }

  .name,
  .item-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chevron {
    flex: none;
    color: var(--text-2);
    transition: transform 140ms ease;
  }

  .chevron.open {
    transform: rotate(180deg);
  }

  .menu {
    position: absolute;
    top: calc(100% + 8px);
    left: -7px;
    z-index: 10;
    display: flex;
    flex-direction: column;
    width: min(264px, calc(100vw - 22px));
    max-height: calc(100vh - 86px);
    padding: 5px;
    overflow-y: auto;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-window);
    background: var(--surface-menu);
    box-shadow: 0 10px 28px var(--shadow-strong);
  }

  .menu button {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    padding: 6px 10px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    text-align: left;
    cursor: default;
  }

  .menu button:hover {
    background: var(--fill-hover);
  }

  .menu button[aria-checked="true"] {
    background: var(--fill-active);
    color: var(--accent);
  }

  .heading {
    margin: 8px 10px 3px;
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  /* Several sources shown: each source's projects under its name, with its mark. */
  .source-heading {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .source-mark {
    flex: none;
    width: var(--source-mark-size);
    height: var(--source-mark-size);
    border-radius: var(--source-mark-radius);
  }

  form {
    display: flex;
    flex: none;
    gap: 4px;
    margin: 4px 5px 5px;
  }

  input {
    flex: 1;
    min-width: 0;
  }

  .menu .apply {
    justify-content: center;
    width: 30px;
    padding: 0;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    color: var(--text-2);
  }

  .menu .apply:disabled {
    opacity: 0.4;
  }
</style>
