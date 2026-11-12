<script lang="ts">
  // Choosing the Notion database and how its properties stand for a task's
  // date, done state, priority, project and tags. The form's rules (what each
  // field accepts, what is wrong, the mapping that is sent) are in
  // src/lib/notion-mapping.ts; this component holds the choices and shows them.
  import { onMount } from "svelte";
  import {
    getNotionMapping,
    notionDatabases,
    notionSchema,
    setNotionMapping,
    type NotionDatabase,
    type NotionMapping,
    type NotionSchema,
    type SourceInfo,
  } from "../lib/backend";
  import {
    buildMapping,
    choicesFor,
    formOf,
    LEVELS,
    mappingProblems,
    optionsByGroup,
    propertyById,
    withDoneOption,
    withDoneProperty,
    withPriorityProperty,
    type FormLevel,
    type MappingForm,
  } from "../lib/notion-mapping";

  let { source }: { source: SourceInfo } = $props();

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  /** The mapping that is saved, if any. */
  let saved = $state<NotionMapping | null>(null);
  let databases = $state<NotionDatabase[] | null>(null);
  let listing = $state(false);
  let listError = $state<string | null>(null);
  /** The data source chosen in the list. */
  let chosen = $state("");
  let schema = $state.raw<NotionSchema | null>(null);
  let loadingSchema = $state(false);
  let schemaError = $state<string | null>(null);
  let form = $state<MappingForm | null>(null);
  let saving = $state(false);
  /** Save was pressed: what is wrong with the form is shown from then on. */
  let tried = $state(false);
  let note = $state<{ tone: "ok" | "error"; text: string } | null>(null);

  /** The list, with the saved database even when Notion no longer lists it, so that the choice stays visible. */
  const choices = $derived.by(() => {
    const list = databases ?? [];
    if (saved && !list.some((each) => each.dataSourceId === saved!.dataSourceId)) {
      return [...list, { dataSourceId: saved.dataSourceId, databaseId: saved.databaseId, name: `${saved.databaseName} (not shared)` }];
    }
    return list;
  });
  const problems = $derived(form && schema ? mappingProblems(form, schema) : []);
  const doneProperty = $derived(form && schema ? propertyById(schema, form.doneId) : undefined);
  const priorityProperty = $derived(form && schema ? propertyById(schema, form.priorityId) : undefined);
  const statusGroups = $derived(doneProperty?.type === "status" ? optionsByGroup(doneProperty) : []);
  const openOptions = $derived((doneProperty?.options ?? []).filter((option) => form !== null && !form.doneOptionIds.includes(option.id)));
  const doneOptions = $derived((doneProperty?.options ?? []).filter((option) => form !== null && form.doneOptionIds.includes(option.id)));

  onMount(() => {
    getNotionMapping().then(
      (mapping) => {
        saved = mapping;
        if (mapping) {
          chosen = mapping.dataSourceId;
          void loadSchema(mapping.dataSourceId, mapping);
        }
      },
      (reason) => (listError = messageOf(reason)),
    );
    void refreshList();
  });

  async function refreshList() {
    if (listing) return;
    listing = true;
    listError = null;
    try {
      databases = await notionDatabases();
    } catch (reason) {
      listError = messageOf(reason);
    } finally {
      listing = false;
    }
  }

  /**
   * Reads the properties of a database and fills the form: from the saved
   * mapping while it still fits that database, else from Notion's suggestion.
   */
  async function loadSchema(dataSourceId: string, keep: NotionMapping | null) {
    loadingSchema = true;
    schemaError = null;
    note = null;
    tried = false;
    try {
      const next = await notionSchema(dataSourceId);
      // Meanwhile another database was chosen: this answer is old.
      if (chosen !== dataSourceId) return;
      schema = next;
      const own = keep && keep.dataSourceId === dataSourceId ? formOf(keep) : null;
      form = own && mappingProblems(own, next).length === 0 ? own : formOf(next.suggested);
    } catch (reason) {
      if (chosen !== dataSourceId) return;
      schema = null;
      form = null;
      schemaError = messageOf(reason);
    } finally {
      if (chosen === dataSourceId) loadingSchema = false;
    }
  }

  function choose(event: Event) {
    chosen = (event.currentTarget as HTMLSelectElement).value;
    schema = null;
    form = null;
    if (chosen !== "") void loadSchema(chosen, saved);
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (saving || !form || !schema) return;
    tried = true;
    note = null;
    const built = buildMapping(form, schema);
    if (built.mapping === null) return;
    saving = true;
    try {
      await setNotionMapping(built.mapping);
      saved = built.mapping;
      note = { tone: "ok", text: "Saved." };
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
    } finally {
      saving = false;
    }
  }

  const levelOf = (optionId: string): FormLevel => form?.levels[optionId] ?? 0;

  function setLevel(optionId: string, value: string) {
    if (!form) return;
    form = { ...form, levels: { ...form.levels, [optionId]: Number(value) as FormLevel } };
  }
</script>

<div class="setup">
  {#if source.setup && saved}
    <div class="remap" role="alert">
      <p>{source.setup}</p>
      <button class="button" type="button" disabled={loadingSchema || chosen === ""} onclick={() => void loadSchema(saved!.dataSourceId, null)}>Remap</button>
    </div>
  {:else if source.setup}
    <!-- Nothing is broken yet: there is simply no database chosen. -->
    <p class="note">{source.setup}</p>
  {/if}

  <p class="name">Database</p>
  <div class="line">
    <select aria-label="Notion database" value={chosen} disabled={listing && databases === null} onchange={choose}>
      <option value="">{listing && databases === null ? "Loading…" : "Choose a database"}</option>
      {#each choices as database (database.dataSourceId)}
        <option value={database.dataSourceId}>{database.name}</option>
      {/each}
    </select>
    <button class="button" type="button" disabled={listing} onclick={() => void refreshList()}>{listing ? "Loading…" : "Refresh"}</button>
  </div>
  {#if listError}
    <p class="note error" role="alert">{listError}</p>
  {:else if databases !== null && databases.length === 0}
    <p class="note">No database is shared with the integration yet. In Notion, open your task database, choose ··· → Connections and add the integration, then press Refresh.</p>
  {/if}

  {#if loadingSchema}
    <p class="note">Reading the database…</p>
  {:else if schemaError}
    <p class="note error" role="alert">{schemaError}</p>
  {:else if form && schema}
    <form class="mapping" onsubmit={save}>
      <p class="name">Mapping</p>
      <p class="note">Which property of “{schema.name}” holds what.</p>
      {#each schema.problems as problem (problem)}
        <p class="note warn">{problem}</p>
      {/each}

      <div class="field">
        <span class="label">Name</span>
        <span class="control fixed">{propertyById(schema, form.titleId)?.name ?? "(no title property)"}</span>
      </div>

      <label class="field">
        <span class="label">Date</span>
        <select class="control" bind:value={form.dateId}>
          <option value="">Choose…</option>
          {#each choicesFor(schema, "date") as property (property.id)}
            <option value={property.id}>{property.name}</option>
          {/each}
        </select>
      </label>

      <label class="field">
        <span class="label">Done</span>
        <select
          class="control"
          value={form.doneId}
          onchange={(event) => form && schema && (form = withDoneProperty(form, schema, event.currentTarget.value))}
        >
          <option value="">Choose…</option>
          {#each choicesFor(schema, "done") as property (property.id)}
            <option value={property.id}>{property.name} ({property.type})</option>
          {/each}
        </select>
      </label>

      {#if doneProperty?.type === "status"}
        <div class="sub">
          <p class="note">Which options mean done:</p>
          {#each statusGroups as group (group.id)}
            <p class="group">{group.name}</p>
            {#each group.options as option (option.id)}
              <label class="check">
                <input
                  type="checkbox"
                  checked={form.doneOptionIds.includes(option.id)}
                  onchange={(event) => form && schema && (form = withDoneOption(form, schema, option.id, event.currentTarget.checked))}
                />
                <span>{option.name}</span>
              </label>
            {/each}
          {/each}
          <label class="field">
            <span class="label wide">Ticking sets</span>
            <select class="control" bind:value={form.setDoneOptionId}>
              <option value="">Choose…</option>
              {#each doneOptions as option (option.id)}
                <option value={option.id}>{option.name}</option>
              {/each}
            </select>
          </label>
          <label class="field">
            <span class="label wide">Restoring sets</span>
            <select class="control" bind:value={form.setOpenOptionId}>
              <option value="">Choose…</option>
              {#each openOptions as option (option.id)}
                <option value={option.id}>{option.name}</option>
              {/each}
            </select>
          </label>
        </div>
      {/if}

      <label class="field">
        <span class="label">Priority</span>
        <select
          class="control"
          value={form.priorityId}
          onchange={(event) => form && schema && (form = withPriorityProperty(form, schema, event.currentTarget.value))}
        >
          <option value="">None</option>
          {#each choicesFor(schema, "priority") as property (property.id)}
            <option value={property.id}>{property.name}</option>
          {/each}
        </select>
      </label>
      {#if priorityProperty}
        <div class="sub">
          <p class="note">Which level each option stands for:</p>
          {#each priorityProperty.options as option (option.id)}
            <label class="field">
              <span class="label wide">{option.name}</span>
              <select class="control" value={String(levelOf(option.id))} onchange={(event) => setLevel(option.id, event.currentTarget.value)}>
                <option value="0">None</option>
                {#each LEVELS as level (level)}
                  <option value={String(level)}>P{level}</option>
                {/each}
              </select>
            </label>
          {/each}
        </div>
      {/if}

      <label class="field">
        <span class="label">Project</span>
        <select class="control" bind:value={form.projectId}>
          <option value="">None</option>
          {#each choicesFor(schema, "project") as property (property.id)}
            <option value={property.id}>{property.name} ({property.type === "relation" ? "relation" : "select"})</option>
          {/each}
        </select>
      </label>

      <label class="field">
        <span class="label">Tags</span>
        <select class="control" bind:value={form.tagsId}>
          <option value="">None</option>
          {#each choicesFor(schema, "tags") as property (property.id)}
            <option value={property.id}>{property.name}</option>
          {/each}
        </select>
      </label>

      {#if tried && problems.length > 0}
        <ul class="problems" role="alert">
          {#each problems as problem (problem)}
            <li>{problem}</li>
          {/each}
        </ul>
      {/if}
      {#if note}
        <p class="note {note.tone}" role={note.tone === "error" ? "alert" : "status"}>{note.text}</p>
      {/if}
      <div class="buttons">
        <button class="button primary" type="submit" disabled={saving}>{saving ? "Saving…" : "Save"}</button>
      </div>
    </form>
  {/if}
</div>

<style>
  .setup {
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--hairline);
  }

  p {
    margin: 0;
  }

  .name {
    font-weight: 600;
  }

  .note {
    margin-top: 2px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.warn {
    color: var(--warn);
  }

  .note.error {
    color: var(--overdue);
  }

  .note.ok {
    color: var(--ok);
  }

  .remap {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-bottom: 10px;
    padding: 8px 10px;
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--warn) 45%, transparent);
  }

  .remap p {
    flex: 1;
    min-width: 0;
    font-size: var(--text-size-small);
    color: var(--warn);
    overflow-wrap: anywhere;
  }

  .line {
    display: flex;
    gap: 6px;
    margin-top: 5px;
  }

  .line select {
    flex: 1;
  }

  .mapping {
    margin-top: 14px;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 30px;
  }

  .label {
    flex: none;
    width: 64px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .label.wide {
    width: 120px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .control {
    flex: 1;
    min-width: 0;
  }

  .control.fixed {
    padding: 4px 0;
    color: var(--text);
  }

  .sub {
    margin: 2px 0 6px 12px;
    padding-left: 10px;
    border-left: 1px solid var(--hairline);
  }

  .group {
    margin-top: 5px;
    font-size: var(--text-size-caption);
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 0;
    font-size: var(--text-size-small);
  }

  .check input {
    margin: 0;
  }

  select {
    padding: 4px 8px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-sunken);
    font: inherit;
    color: inherit;
  }

  select:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  select option {
    background: var(--surface-menu);
    color: var(--text);
  }

  .problems {
    margin: 8px 0 0;
    padding-left: 18px;
    font-size: var(--text-size-small);
    color: var(--overdue);
  }

  .buttons {
    display: flex;
    justify-content: flex-end;
    margin-top: 10px;
  }

  .button {
    flex: none;
    padding: 5px 11px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .button:hover:not(:disabled) {
    background: var(--fill-active);
  }

  .button:disabled {
    opacity: 0.45;
  }

  .button.primary {
    border-color: transparent;
    background: var(--accent);
    font-weight: 600;
    color: var(--on-accent);
  }

  .button.primary:hover:not(:disabled) {
    background: var(--accent);
    filter: brightness(1.08);
  }

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
