<script lang="ts">
  import { onMount, untrack } from "svelte";
  import type { Capabilities, TaskEdit } from "../lib/backend";
  import type { Day } from "../lib/dates";
  import { draftOf, draftProblem, editFor, MAX_DESCRIPTION, noteLength, type Draft } from "../lib/edits";
  import { colorOf, type Project, type Task } from "../lib/todoist";
  import { projectsOfSource, projectTree } from "../lib/views";
  import DuePicker from "./DuePicker.svelte";

  let {
    task,
    today,
    weekStart,
    projects,
    caps,
    onsave,
    onclose,
  }: {
    task: Task;
    today: Day;
    /** The day the calendar's weeks start on, 0 (Sunday) to 6. */
    weekStart: number;
    projects: Project[];
    /** What the task's own source can do: fields it cannot use are left out. */
    caps: Capabilities;
    /** Rejects with a message for the user if the change does not go through. */
    onsave: (edit: TaskEdit) => Promise<void>;
    onclose: () => void;
  } = $props();

  const LEVELS = [1, 2, 3, 4] as const;

  // Nothing is sent until Save, so a change made elsewhere meanwhile is only
  // overwritten in the fields the user actually touched.
  let draft = $state<Draft>(untrack(() => draftOf(task)));
  let saving = $state(false);
  let error = $state<string | null>(null);
  let projectsOpen = $state(false);
  let nameField = $state<HTMLInputElement>();
  let projectList = $state<HTMLDivElement>();

  // The list opens downwards, which near the bottom of the widget is out of sight.
  $effect(() => {
    if (projectsOpen) projectList?.scrollIntoView({ block: "nearest" });
  });

  /** The projects of the task's own source only: a task never moves to another source. */
  const own = $derived(projectsOfSource(projects, task.source));
  const tree = $derived(projectTree(own));
  const project = $derived(own.find((each) => each.id === draft.projectId) ?? null);

  onMount(() => {
    nameField?.focus();
    const end = nameField?.value.length ?? 0;
    nameField?.setSelectionRange(end, end);
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (saving) return;
    const problem = draftProblem(draft, caps.editDescriptions);
    if (problem) {
      error = problem;
      return;
    }
    const edit = editFor(task, draft, today, caps.editDescriptions);
    if (!edit) {
      onclose();
      return;
    }
    saving = true;
    error = null;
    try {
      await onsave(edit);
      onclose();
    } catch (reason) {
      error = typeof reason === "string" ? reason : "Something went wrong. Try again.";
    } finally {
      saving = false;
    }
  }

  function closeOnEscape(event: KeyboardEvent) {
    if (event.key !== "Escape") return;
    // Esc belongs to the editor, even while it is saving: it does not also end a peek.
    event.preventDefault();
    if (!saving) onclose();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form class="editor" aria-label="Edit task" onsubmit={save} onkeydown={closeOnEscape}>
  <input class="name" bind:this={nameField} bind:value={draft.content} type="text" aria-label="Task name" placeholder="Task name" autocomplete="off" spellcheck="false" readonly={saving} />

  <div class="field">
    <span class="label">Due</span>
    <div class="control">
      <DuePicker day={draft.day} {today} {weekStart} onpick={(day) => (draft.day = day)} />
    </div>
  </div>

  {#if caps.timesOfDay}
  <label class="field">
    <span class="label">Time</span>
    <span class="control">
      <input class="time" bind:value={draft.time} type="text" aria-label="Due time" placeholder="none" title="For example 14:30 or 2pm. Leave empty for no time." autocomplete="off" spellcheck="false" readonly={saving} />
    </span>
  </label>
  {/if}

  {#if caps.priorities}
  <div class="field">
    <span class="label">Priority</span>
    <div class="control levels" role="radiogroup" aria-label="Priority">
      {#each LEVELS as level (level)}
        <button class="level p{level}" type="button" role="radio" aria-checked={draft.level === level} aria-label="Priority {level}" onclick={() => (draft.level = level)}>
          P{level}
        </button>
      {/each}
    </div>
  </div>
  {/if}

  {#if caps.projects && caps.moveTasks}
  <div class="field">
    <span class="label">Project</span>
    <div class="control">
      <button class="project" type="button" aria-expanded={projectsOpen} aria-label="Project: {project?.name ?? 'unknown'}" onclick={() => (projectsOpen = !projectsOpen)}>
        <span class="dot" style:background={colorOf(project?.color)}></span>
        <span class="project-name">{project?.name ?? "Choose a project"}</span>
        <svg class="chevron" class:open={projectsOpen} width="10" height="10" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M2.5 4.5 6 8l3.5-3.5" />
        </svg>
      </button>
      {#if projectsOpen}
        <div class="projects" role="listbox" aria-label="Move to project" bind:this={projectList}>
          {#each tree as { project: each, depth } (each.id)}
            <button
              type="button"
              role="option"
              aria-selected={each.id === draft.projectId}
              style:padding-left="{8 + depth * 12}px"
              onclick={() => {
                draft.projectId = each.id;
                projectsOpen = false;
              }}
            >
              <span class="dot" style:background={colorOf(each.color)}></span>
              <span class="project-name">{each.name}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  </div>
  {/if}

  {#if caps.editDescriptions}
  <label class="field top">
    <span class="label">Notes</span>
    <span class="control">
      <textarea class="notes" bind:value={draft.description} rows="3" aria-label="Notes" placeholder="Notes" spellcheck="false" readonly={saving}></textarea>
      {#if noteLength(draft.description) > MAX_DESCRIPTION - 500}
        <span class="count" class:over={noteLength(draft.description) > MAX_DESCRIPTION}>{noteLength(draft.description)} / {MAX_DESCRIPTION}</span>
      {/if}
    </span>
  </label>
  {/if}

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}

  <div class="buttons">
    <button class="plain" type="button" disabled={saving} onclick={onclose}>Cancel</button>
    <button class="primary" type="submit" disabled={saving || draft.content.trim() === ""}>{saving ? "Saving…" : "Save"}</button>
  </div>
</form>

<style>
  .editor {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .name {
    width: 100%;
  }

  .field {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .field.top {
    align-items: flex-start;
  }

  .field.top .label {
    padding-top: 4px;
  }

  .notes {
    display: block;
    width: 100%;
    min-height: var(--notes-min-height);
    max-height: var(--notes-max-height);
    box-sizing: border-box;
    padding: var(--notes-padding);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-sunken);
    font: inherit;
    font-size: var(--text-size-small);
    color: inherit;
    resize: vertical;
    user-select: text;
    -webkit-user-select: text;
  }

  .notes::placeholder {
    color: var(--text-3);
  }

  .notes:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  .count {
    display: block;
    margin-top: 2px;
    font-size: var(--text-size-smaller);
    color: var(--text-3);
    text-align: right;
  }

  .count.over {
    color: var(--overdue);
  }

  .label {
    flex: none;
    width: 50px;
    font-size: var(--text-size-smaller);
    color: var(--text-3);
  }

  .control {
    flex: 1;
    min-width: 0;
  }

  .time {
    width: 92px;
    padding: 3px 8px;
    font-size: var(--text-size-small);
  }

  .levels {
    display: flex;
    gap: 5px;
  }

  .level {
    padding: 3px 10px;
    border: 1px solid var(--hairline);
    border-radius: 999px;
    background: transparent;
    font-size: var(--text-size-small);
    line-height: 1.4;
    color: var(--text-2);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .level:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .level.p1 {
    --priority: var(--p1);
  }

  .level.p2 {
    --priority: var(--p2);
  }

  .level.p3 {
    --priority: var(--p3);
  }

  .level.p4 {
    --priority: var(--text-2);
  }

  .level[aria-checked="true"] {
    border-color: color-mix(in srgb, var(--priority) 60%, transparent);
    background: color-mix(in srgb, var(--priority) 18%, transparent);
    color: var(--priority);
    font-weight: 600;
  }

  .project {
    display: flex;
    align-items: center;
    gap: 7px;
    max-width: 100%;
    padding: 3px 9px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: transparent;
    font-size: var(--text-size-small);
    line-height: 1.4;
    cursor: default;
  }

  .project:hover,
  .project[aria-expanded="true"] {
    background: var(--fill-hover);
  }

  .project-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  .chevron {
    flex: none;
    color: var(--text-2);
    transition: transform 140ms ease;
  }

  .chevron.open {
    transform: rotate(180deg);
  }

  .projects {
    display: flex;
    flex-direction: column;
    max-height: 132px;
    margin-top: 5px;
    padding: 3px;
    overflow-y: auto;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
  }

  .projects button {
    display: flex;
    flex: none;
    align-items: center;
    gap: 7px;
    padding: 4px 8px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    font-size: var(--text-size-small);
    text-align: left;
    cursor: default;
  }

  .projects button:hover {
    background: var(--fill-hover);
  }

  .projects button[aria-selected="true"] {
    background: var(--fill-active);
    color: var(--accent);
  }

  .error {
    margin: 0;
    font-size: var(--text-size-small);
    color: var(--overdue);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
    margin-top: 2px;
  }

  .plain,
  .primary {
    padding: 4px 13px;
    border-radius: var(--radius-control);
    font-size: var(--text-size-small);
    cursor: default;
  }

  .plain {
    border: 1px solid var(--hairline);
    background: transparent;
    color: var(--text-2);
  }

  .plain:hover:not(:disabled) {
    background: var(--fill-hover);
    color: var(--text);
  }

  .primary {
    border: 0;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
    transition: filter 120ms ease;
  }

  .primary:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .primary:disabled,
  .plain:disabled {
    opacity: 0.45;
  }

  .level:focus-visible,
  .project:focus-visible,
  .projects button:focus-visible,
  .plain:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .primary:focus-visible {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }
</style>
