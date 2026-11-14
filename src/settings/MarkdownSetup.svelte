<script lang="ts">
  // The options of the Markdown notes source: the note new tasks go to, the
  // heading under which they go, the notes to skip and the tag that marks a
  // task. The folder itself is chosen on the source's card (SourceSection).
  // What each option means and whether it is usable is decided in Rust; this
  // holds the form, sends it and shows what comes back.
  import { setMarkdownOptions, type MarkdownOptions, type UiState } from "../lib/backend";

  let { ui }: { ui: UiState } = $props();

  const DEFAULT_INBOX = "Tickpane.md";

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  /** The options as saved, as the backend last said. */
  const saved = $derived(ui.markdown.options);
  const savedKey = $derived(JSON.stringify(saved));

  let inbox = $state("");
  let heading = $state("");
  let ignoreText = $state("");
  let tagFilter = $state("");
  /** The saved options the form was last filled from: a change that comes from elsewhere (a restored backup) fills it again. */
  let filledFrom = $state<string | null>(null);

  $effect(() => {
    if (filledFrom === savedKey) return;
    filledFrom = savedKey;
    inbox = saved.inbox;
    heading = saved.heading;
    ignoreText = saved.ignore.join("\n");
    tagFilter = saved.tagFilter;
  });

  let saving = $state(false);
  let note = $state<{ tone: "ok" | "error"; text: string } | null>(null);

  /** What the form holds, as it is sent: a blank inbox means the default one, blank lines are dropped. */
  const options = $derived<MarkdownOptions>({
    inbox: inbox.trim() === "" ? DEFAULT_INBOX : inbox.trim(),
    heading: heading.trim(),
    ignore: ignoreText
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line !== ""),
    tagFilter: tagFilter.trim(),
  });
  const changed = $derived(JSON.stringify(options) !== savedKey);

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (saving) return;
    saving = true;
    note = null;
    try {
      await setMarkdownOptions(options);
      note = { tone: "ok", text: "Saved." };
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
    } finally {
      saving = false;
    }
  }
</script>

<form class="setup" onsubmit={save}>
  <p class="name">Notes options</p>

  <label class="field">
    <span class="label">Inbox note</span>
    <input type="text" bind:value={inbox} placeholder={DEFAULT_INBOX} aria-describedby="md-inbox-help" autocomplete="off" spellcheck="false" disabled={saving} />
  </label>
  <p class="note quiet" id="md-inbox-help">New tasks are added to this note, made if it is not there yet. Use a path inside the folder, such as Inbox/Tasks.md.</p>

  <label class="field">
    <span class="label">Heading</span>
    <input type="text" bind:value={heading} placeholder="optional, e.g. Tasks" aria-describedby="md-heading-help" autocomplete="off" spellcheck="false" disabled={saving} />
  </label>
  <p class="note quiet" id="md-heading-help">Add under this heading in the inbox note. Empty adds at the end of the note.</p>

  <label class="field top">
    <span class="label">Skip notes</span>
    <textarea
      bind:value={ignoreText}
      rows="3"
      placeholder={"Templates/\n*.excalidraw.md"}
      aria-describedby="md-ignore-help"
      autocomplete="off"
      spellcheck="false"
      disabled={saving}
    ></textarea>
  </label>
  <p class="note quiet" id="md-ignore-help">One pattern per line, such as <code>Templates/</code> or <code>*.excalidraw.md</code>. The .obsidian, .trash and .git folders are always skipped.</p>

  <label class="field">
    <span class="label">Only lines with</span>
    <input type="text" bind:value={tagFilter} placeholder="optional, e.g. #task" aria-describedby="md-tag-help" autocomplete="off" spellcheck="false" disabled={saving} />
  </label>
  <p class="note quiet" id="md-tag-help">Only task lines with this tag are shown. Empty shows every <code>- [ ]</code> line.</p>

  {#if ui.markdown.problems.length > 0}
    <ul class="problems" role="alert">
      {#each ui.markdown.problems as problem (problem)}<li>{problem}</li>{/each}
    </ul>
  {/if}

  <div class="buttons">
    {#if note}<p class="note {note.tone}" role={note.tone === "error" ? "alert" : "status"}>{note.text}</p>{/if}
    <button class="button primary" type="submit" disabled={saving || !changed}>{saving ? "Saving…" : "Save"}</button>
  </div>

  <p class="note quiet">Which lines are read, and what Tickpane changes in a note: see the notes guide, docs/markdown.md, on Tickpane’s GitHub page.</p>
</form>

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

  .note.quiet {
    color: var(--text-3);
  }

  .note.error {
    color: var(--overdue);
  }

  .note.ok {
    color: var(--ok);
  }

  code {
    font-family: Consolas, ui-monospace, monospace;
  }

  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }

  .field.top {
    align-items: flex-start;
  }

  .label {
    flex: none;
    width: 92px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .field input,
  .field textarea {
    flex: 1;
    min-width: 0;
  }

  textarea {
    padding: 5px 9px;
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

  textarea::placeholder {
    color: var(--text-3);
  }

  textarea:focus-visible {
    border-color: var(--accent);
    outline: none;
  }

  .problems {
    margin: 8px 0 0;
    padding-left: 18px;
    font-size: var(--text-size-small);
    color: var(--overdue);
  }

  .buttons {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    margin: 10px 0 8px;
  }

  .buttons .note {
    margin: 0;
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
