<script lang="ts">
  import { colorOf, plainText, priorityLevel } from "../lib/todoist";
  import type { Row } from "../lib/views";

  let { row }: { row: Row } = $props();

  const level = $derived(priorityLevel(row.task));
  const text = $derived(plainText(row.task.content));
  const hasMeta = $derived(
    row.due !== null || row.project !== null || row.task.labels.length > 0 || row.subtasks > 0,
  );
</script>

<li class="task">
  <span class="ring p{level}" role="img" aria-label="Priority {level}" title="Priority {level}"></span>
  <div class="text">
    <p class="content" title={text}>{text}</p>
    {#if hasMeta}
      <p class="meta">
        {#if row.due}
          <span class="due" class:overdue={row.due.overdue}>
            {#if row.due.recurring}
              <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" role="img" aria-label="Repeats">
                <path d="M2.5 8a5.5 5.5 0 0 1 9.6-3.6L13.5 6" />
                <path d="M13.5 2.5V6H10" />
                <path d="M13.5 8a5.5 5.5 0 0 1-9.6 3.6L2.5 10" />
                <path d="M2.5 13.5V10H6" />
              </svg>
            {/if}
            {row.due.text}
          </span>
        {/if}
        {#if row.project}
          <span class="project">
            <span class="dot" style:background={colorOf(row.project.color)}></span>{row.project.name}
          </span>
        {/if}
        {#each row.task.labels as label (label)}
          <span class="label">{label}</span>
        {/each}
        {#if row.subtasks > 0}
          <span class="subtasks" title="{row.subtasks} open {row.subtasks === 1 ? 'subtask' : 'subtasks'}">
            <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
              <path d="M4 2.5v7a2 2 0 0 0 2 2h6.5" />
              <path d="M4 5.5h8.5" />
            </svg>
            {row.subtasks}
          </span>
        {/if}
      </p>
    {/if}
  </div>
</li>

<style>
  .task {
    display: flex;
    gap: 10px;
    margin: 0 -8px;
    padding: 6px 8px;
    border-radius: var(--radius-control);
    transition: background-color 120ms ease;
  }

  .task:hover {
    background: var(--fill-hover);
  }

  .ring {
    flex: none;
    width: 15px;
    height: 15px;
    margin-top: 1.5px;
    border: 1.5px solid var(--priority);
    border-radius: 50%;
    background: color-mix(in srgb, var(--priority) 14%, transparent);
  }

  .ring.p1 {
    --priority: var(--p1);
  }

  .ring.p2 {
    --priority: var(--p2);
  }

  .ring.p3 {
    --priority: var(--p3);
  }

  .ring.p4 {
    --priority: var(--text-3);
    background: transparent;
  }

  .text {
    flex: 1;
    min-width: 0;
  }

  .content {
    display: -webkit-box;
    margin: 0;
    overflow: hidden;
    overflow-wrap: anywhere;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 9px;
    margin: 2px 0 0;
    font-size: 11.5px;
    color: var(--text-2);
  }

  .meta > span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
    white-space: nowrap;
  }

  .due.overdue {
    color: var(--overdue);
  }

  .project {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }

  .label {
    padding: 0 6px;
    border-radius: 999px;
    background: var(--fill-hover);
  }
</style>
