<script lang="ts">
  // The "Source" section of the settings: which service the tasks come from,
  // and one card per service with its token, its state and, for Notion, the
  // database and the mapping. Every action takes effect at once, through the
  // backend, and the state that comes back is what this shows.
  import { connectSource, disconnectSource, googleSignOut, microsoftSignOut, openMarkdownFolder, pickMarkdownFolder, setParseAddText, setSource, useThisPc, type SourceInfo, type SourceKind, type SyncStatus, type UiState } from "../lib/backend";
  import { googleTasksCardNote, googleTasksShowsConnected, SIGN_OUT_TEXT } from "../lib/google";
  import { MICROSOFT_SIGN_OUT_TEXT, microsoftTodoCardNote, microsoftTodoShowsConnected } from "../lib/microsoft";
  import { testRunNote, THIS_PC_LIMITS, thisPcNote, thisPcPlace } from "../lib/local-start";
  import MarkdownSetup from "./MarkdownSetup.svelte";
  import NotionSetup from "./NotionSetup.svelte";
  import Toggle from "./Toggle.svelte";

  let { ui, status }: { ui: UiState; status: SyncStatus | null } = $props();

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  let switching = $state(false);
  let switchError = $state<string | null>(null);

  /** The token being typed, per source. */
  let tokens = $state<Record<string, string>>({});
  let connecting = $state<SourceKind | null>(null);
  let connectErrors = $state<Record<string, string | null>>({});
  /** The source whose question before disconnecting is showing. */
  let confirming = $state<SourceKind | null>(null);
  let disconnecting = $state(false);
  let notes = $state<Record<string, { tone: "error" | "note"; text: string } | null>>({});

  /**
   * The sources as the cards show them. For the active one, what must be done
   * in Settings comes from the sync status, which a sync updates the moment it
   * finds a problem (a mapped property deleted, the database no longer shared)
   * or finds it gone; the copy in the UI state only changes with the next one.
   */
  const cards = $derived(ui.sources.map((source) => (source.active && status ? { ...source, setup: status.setup } : source)));

  /** The active source's token was turned down: the saved token is no use, and a new one is asked for. */
  const rejected = (source: SourceInfo) => source.active && source.connected && status?.auth === "invalid";

  async function choose(kind: SourceKind) {
    if (switching || ui.source.kind === kind) return;
    switching = true;
    switchError = null;
    try {
      await setSource(kind);
    } catch (reason) {
      switchError = messageOf(reason);
    } finally {
      switching = false;
    }
  }

  async function connect(event: SubmitEvent, source: SourceInfo) {
    event.preventDefault();
    if (connecting) return;
    connecting = source.kind;
    connectErrors[source.kind] = null;
    notes[source.kind] = null;
    try {
      await connectSource(source.kind, tokens[source.kind] ?? "");
      tokens[source.kind] = "";
    } catch (reason) {
      connectErrors[source.kind] = messageOf(reason);
    } finally {
      connecting = null;
    }
  }

  /** The folder dialog, then the connection: for Markdown notes the folder is what a token is for the others. */
  async function chooseFolder(source: SourceInfo) {
    if (connecting) return;
    connecting = source.kind;
    connectErrors[source.kind] = null;
    notes[source.kind] = null;
    try {
      const folder = await pickMarkdownFolder();
      // Cancelled: nothing changes.
      if (folder !== null) await connectSource(source.kind, folder);
    } catch (reason) {
      connectErrors[source.kind] = messageOf(reason);
    } finally {
      connecting = null;
    }
  }

  /** One click: makes the folder on this PC (when it is not there yet), connects it and makes it the source in use. */
  async function keepOnThisPc(source: SourceInfo) {
    if (connecting) return;
    connecting = source.kind;
    connectErrors[source.kind] = null;
    notes[source.kind] = null;
    try {
      await useThisPc(null);
    } catch (reason) {
      connectErrors[source.kind] = messageOf(reason);
    } finally {
      connecting = null;
    }
  }

  async function openFolder(source: SourceInfo) {
    connectErrors[source.kind] = null;
    try {
      await openMarkdownFolder();
    } catch (reason) {
      connectErrors[source.kind] = messageOf(reason);
    }
  }

  let parseError = $state<string | null>(null);

  async function switchParse(on: boolean) {
    parseError = null;
    try {
      await setParseAddText(on);
    } catch (reason) {
      parseError = messageOf(reason);
    }
  }

  async function disconnect(source: SourceInfo) {
    if (disconnecting) return;
    disconnecting = true;
    notes[source.kind] = null;
    try {
      // One Google sign-in serves Tasks and Calendar, so disconnecting Google Tasks signs both out.
      // Likewise one Microsoft sign-in serves To Do and Outlook.
      const note = source.kind === "googletasks" ? await googleSignOut() : source.kind === "microsofttodo" ? await microsoftSignOut() : await disconnectSource(source.kind);
      notes[source.kind] = note ? { tone: "note", text: note } : null;
      confirming = null;
    } catch (reason) {
      notes[source.kind] = { tone: "error", text: messageOf(reason) };
    } finally {
      disconnecting = false;
    }
  }

  /** What opens at the bottom of the screen, such as the question before disconnecting, must not open out of sight. */
  function reveal(node: HTMLElement) {
    node.scrollIntoView({ block: "nearest" });
  }
</script>

<section aria-labelledby="source-heading">
  <h2 id="source-heading">Source</h2>

  <div class="row">
    <span class="label" id="source-choice">Show tasks from</span>
    <div class="segments" role="radiogroup" aria-labelledby="source-choice" aria-busy={switching}>
      {#each ui.sources as source (source.kind)}
        <button type="button" role="radio" aria-checked={source.active} disabled={switching} onclick={() => void choose(source.kind)}>
          {source.name}
        </button>
      {/each}
    </div>
  </div>
  {#if switching}<p class="note" role="status">Switching…</p>{/if}
  {#if switchError}<p class="note error" role="alert">{switchError}</p>{/if}

  {#each cards as source (source.kind)}
    {@const others = ui.sources.filter((each) => each.kind !== source.kind).map((each) => each.name)}
    {@const microsoft = source.kind === "microsofttodo"}
    <!-- "google" is any source that signs in elsewhere (in its own section) and has no token to paste. -->
    {@const google = source.kind === "googletasks" || microsoft}
    {@const markdown = source.kind === "markdown"}
    {@const signInNote = microsoft ? microsoftTodoCardNote(source, ui.microsoft) : googleTasksCardNote(source, ui.google)}
    <!-- Signed in for the calendar alone: not "Connected."; the sentence that the tasks were not allowed says what to do. -->
    {@const showsConnected = microsoft ? microsoftTodoShowsConnected(ui.microsoft) : !google || googleTasksShowsConnected(ui.google)}
    <div class="card" class:active={source.active}>
      <div class="head">
        <p class="name">{source.name}</p>
        {#if source.active}<span class="badge">In use</span>{/if}
      </div>
      {#if markdown}<p class="note quiet">On this PC, no account</p>{/if}

      {#if confirming === source.kind}
        <div class="confirm" role="alertdialog" aria-labelledby="confirm-title-{source.kind}" aria-describedby="confirm-text-{source.kind}" use:reveal>
          <p class="name" id="confirm-title-{source.kind}">Disconnect from {source.name}?</p>
          <p class="note" id="confirm-text-{source.kind}">
            {#if google}
              {microsoft ? MICROSOFT_SIGN_OUT_TEXT : SIGN_OUT_TEXT}
            {:else if markdown}
              Only the copy of the task lines kept on this PC is removed. Your notes are not touched{others.length > 0 ? `, and ${others.join(" and ")} ${others.length > 1 ? "stay" : "stays"} as ${others.length > 1 ? "they are" : "it is"}` : ""}.
            {:else}
              Only {source.name}’s token and the copy of its tasks kept on this PC are removed. Nothing changes in {source.name}{others.length > 0 ? `, and ${others.join(" and ")} ${others.length > 1 ? "stay" : "stays"} as ${others.length > 1 ? "they are" : "it is"}` : ""}.
            {/if}
            {#if source.active}The widget goes back to its connect screen.{/if}
          </p>
          <div class="choices">
            <button class="button danger" type="button" disabled={disconnecting} onclick={() => void disconnect(source)}>
              {disconnecting ? "Disconnecting…" : "Disconnect"}
            </button>
            <button class="button" type="button" disabled={disconnecting} onclick={() => (confirming = null)}>Cancel</button>
          </div>
        </div>
      {:else}
        {#if source.connected && !showsConnected && !rejected(source)}
          <!-- Nothing here: the not-allowed sentence below stands in for it. -->
        {:else if source.connected}
          <p class="note">
            {#if microsoft && rejected(source)}{ui.microsoft.problem ?? "Microsoft no longer accepts the saved sign-in. Sign in with Microsoft again in the Microsoft section below."}
            {:else if google && rejected(source)}{ui.google.problem ?? "Google no longer accepts the saved sign-in. Sign in with Google again in the Google section below."}
            {:else if markdown && rejected(source)}Tickpane cannot read the notes folder{ui.markdown.folder ? ` ${ui.markdown.folder}` : ""}. Choose it again below.
            {:else if markdown}Connected. Folder: {ui.markdown.folder ?? "unknown"}
            {:else if rejected(source)}{source.name} no longer accepts the saved token. Paste a new one below.
            {:else}Connected. The {google ? "sign-in" : "token"} is kept in Windows Credential Manager as “{source.tokenEntry}”.{/if}
          </p>
        {:else}
          <p class="note">Not connected.</p>
        {/if}
        <!-- Only once connected: before that, connecting is the thing to do. Notion's own block below says it, with Remap. -->
        {#if source.setup && (source.connected || google) && !(source.kind === "notion" && !rejected(source))}<p class="note warn">{source.setup}</p>{/if}

        {#if google}
          <!-- No token to paste: the sign-in is in the Google or Microsoft section. -->
          {#if signInNote}<p class="note">{signInNote}</p>{/if}
        {:else if markdown}
          {#if !source.connected || rejected(source)}
            <p class="note quiet" title={thisPcNote(ui) ?? undefined}>
              Keep your tasks in a file on this PC, {thisPcPlace(ui)}, that you can open in any text editor. No account needed.
            </p>
            <div class="choices">
              <button class="button primary" type="button" disabled={connecting !== null} onclick={() => void keepOnThisPc(source)}>
                {connecting === source.kind ? "Setting up…" : "Keep my tasks on this PC"}
              </button>
              <button class="button" type="button" disabled={connecting !== null} onclick={() => void chooseFolder(source)}>Choose another folder…</button>
            </div>
            <p class="note quiet">
              For an Obsidian vault, or a folder in OneDrive or Dropbox. Tickpane changes only the task lines you change; try it on a copy of your notes first.
            </p>
          {:else}
            <div class="choices">
              <button class="button" type="button" disabled={connecting !== null} onclick={() => void chooseFolder(source)}>
                {connecting === source.kind ? "Connecting…" : "Change folder…"}
              </button>
              <button class="button" type="button" disabled={connecting !== null} onclick={() => void openFolder(source)}>Open folder</button>
            </div>
          {/if}
          {#if ui.markdown.testRoot}<p class="note quiet">{#if !source.connected || rejected(source)}{`${testRunNote(ui.markdown.testRoot)} `}{/if}This test run only opens folders inside {ui.markdown.testRoot}.</p>{/if}
          <ul class="limits">
            {#each THIS_PC_LIMITS as limit (limit)}<li>{limit}</li>{/each}
          </ul>
          {#if connectErrors[source.kind]}<p class="note error" role="alert">{connectErrors[source.kind]}</p>{/if}
        {:else if !source.connected || rejected(source)}
          <form class="token" onsubmit={(event) => void connect(event, source)}>
            <input
              type="password"
              bind:value={tokens[source.kind]}
              placeholder={source.kind === "notion" ? "Integration token" : "API token"}
              aria-label="{source.name} {source.kind === 'notion' ? 'integration' : 'API'} token"
              autocomplete="off"
              spellcheck="false"
              disabled={connecting !== null}
            />
            <button class="button" type="submit" disabled={connecting !== null || (tokens[source.kind] ?? "").trim() === ""}>
              {connecting === source.kind ? "Connecting…" : "Connect"}
            </button>
          </form>
          <p class="note quiet">
            {#if source.kind === "notion"}
              In Notion, create an internal integration under Settings → Connections → Develop or manage integrations, copy its secret, and share your task database with it.
            {:else}
              You can copy the token in Todoist under Settings → Integrations → Developer.
            {/if}
          </p>
          {#if connectErrors[source.kind]}<p class="note error" role="alert">{connectErrors[source.kind]}</p>{/if}
        {/if}

        {#if source.connected}
          <button class="button {rejected(source) ? 'quiet' : ''}" type="button" onclick={() => ((confirming = source.kind), (notes[source.kind] = null))}>
            {rejected(source) ? (google ? "Remove the saved sign-in instead…" : "Remove the saved token instead…") : "Disconnect…"}
          </button>
        {/if}

        {#if source.kind === "notion" && source.connected && !rejected(source)}
          <NotionSetup {source} />
        {/if}
        {#if markdown && source.connected && !rejected(source)}
          <MarkdownSetup {ui} />
        {/if}
      {/if}

      {#if notes[source.kind]}
        <p class="note {notes[source.kind]?.tone === 'error' ? 'error' : 'warn'}" role="alert">{notes[source.kind]?.text}</p>
      {/if}
    </div>
  {/each}

  <div class="row switch">
    <div>
      <p class="name">Read the text of a new task</p>
      <p class="note">Tickpane reads a day, p1 to p4, #project and @label from what you type, in English, for Notion, Google Tasks, Markdown notes and Microsoft To Do. Todoist reads the text itself. Turn it off to add each task exactly as typed.</p>
    </div>
    <Toggle checked={ui.parseAddText} label="Read the text of a new task" onchange={(next) => void switchParse(next)} />
  </div>
  {#if parseError}<p class="note error" role="alert">{parseError}</p>{/if}
</section>

<style>
  /* The settings page's "section + section" gap and heading style do not reach
     this component's section, so it carries them itself. */
  section {
    margin-top: 18px;
  }

  h2 {
    margin: 0 0 9px;
    padding-bottom: 5px;
    border-bottom: 1px solid var(--hairline);
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  p {
    margin: 0;
  }

  .row {
    display: grid;
    grid-template-columns: 112px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    min-height: 34px;
  }

  /* A label with its explanation on the left, a switch on the right. */
  .row.switch {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    margin-top: 14px;
    padding: 6px 0;
  }

  .row.switch > :global(:last-child) {
    margin-top: 1px;
  }

  .label {
    font-size: var(--text-size);
  }

  .segments {
    display: flex;
    overflow: hidden;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
  }

  .segments button {
    flex: 1;
    padding: 5px 0;
    border: 0;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .segments button + button {
    border-left: 1px solid var(--hairline);
  }

  .segments button:hover:not(:disabled) {
    background: var(--fill-hover);
    color: var(--text);
  }

  .segments button[aria-checked="true"] {
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    font-weight: 600;
    color: var(--accent);
  }

  .segments button:disabled {
    opacity: 0.45;
  }

  .segments button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .card {
    margin-top: 10px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .card.active {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 45%, transparent);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .name {
    font-weight: 600;
  }

  .badge {
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    font-size: var(--text-size-caption);
    color: var(--accent);
  }

  .note {
    margin-top: 3px;
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.quiet {
    color: var(--text-3);
  }

  .note.warn {
    color: var(--warn);
  }

  .note.error {
    color: var(--overdue);
  }

  .token {
    display: flex;
    gap: 6px;
    margin-top: 8px;
  }

  .token input {
    flex: 1;
    min-width: 0;
  }

  .button {
    flex: none;
    margin-top: 8px;
    padding: 5px 11px;
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .token .button {
    margin-top: 0;
  }

  .button:hover:not(:disabled) {
    background: var(--fill-active);
  }

  .button:disabled {
    opacity: 0.45;
  }

  .button.danger {
    border-color: color-mix(in srgb, var(--overdue) 55%, transparent);
    font-weight: 600;
    color: var(--overdue);
  }

  .button.quiet {
    border-color: transparent;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .confirm {
    scroll-margin: 14px;
    margin-top: 6px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--overdue) 35%, transparent);
  }

  .choices {
    display: flex;
    gap: 8px;
  }

  .choices .button {
    margin-top: 10px;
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

  .limits {
    margin: 8px 0 0;
    padding-left: 16px;
    font-size: var(--text-size-caption);
    color: var(--text-3);
  }
</style>
