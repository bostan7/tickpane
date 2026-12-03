<script lang="ts">
  // The "Updates" block of the settings. Tickpane looks for a new version by
  // itself (the switch) or on "Check now"; it installs only when "Install and
  // restart" is pressed. The state comes from src-tauri/src/updates.rs; wording
  // and decisions are in src/lib/updates.ts. Release notes are shown as text.
  import { onMount } from "svelte";
  import { checkForUpdate, getUpdateState, installUpdate, onUpdateState, setCheckForUpdates } from "../lib/backend";
  import {
    AUTOMATIC_NOTE,
    canCheckNow,
    checkLabel,
    errorLine,
    INSTALL_NOTE,
    installLabel,
    plainNotes,
    releasedLine,
    showInstall,
    statusLine,
    type UpdateState,
  } from "../lib/updates";
  import Toggle from "./Toggle.svelte";

  let current = $state<UpdateState | null>(null);
  /** An answer to a button that failed before Rust could say it in the state. */
  let failure = $state<string | null>(null);
  let heading: HTMLHeadingElement | undefined;

  const error = $derived(failure ?? (current ? errorLine(current) : null));
  const notes = $derived(plainNotes(current?.update?.notes));
  const released = $derived(releasedLine(current?.update?.date));

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  onMount(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    onUpdateState((next) => (current = next)).then((unlisten) => (disposed ? unlisten() : (stop = unlisten)));
    getUpdateState().then(
      // An event that came first is newer and stays.
      (initial) => (current ??= initial),
      (reason) => console.error("could not read the update state", reason),
    );
    return () => {
      disposed = true;
      stop?.();
    };
  });

  /** Brings the block into view and puts the keyboard on its heading. Called by the settings page. */
  export function reveal() {
    heading?.scrollIntoView({ block: "start" });
    heading?.focus({ preventScroll: true });
  }

  async function run(action: () => Promise<UpdateState | void>) {
    failure = null;
    try {
      const next = await action();
      if (next) current = next;
    } catch (reason) {
      failure = messageOf(reason);
    }
  }
</script>

<section aria-labelledby="updates-heading">
  <h2 id="updates-heading" tabindex="-1" bind:this={heading}>Updates</h2>

  {#if current}
    <div class="row switch">
      <div>
        <p class="name">Check for updates automatically</p>
        <p class="note">{AUTOMATIC_NOTE}</p>
      </div>
      <Toggle
        checked={current.automatic}
        label="Check for updates automatically"
        disabled={!current.canCheck}
        onchange={(next) => void run(() => setCheckForUpdates(next))}
      />
    </div>

    <div class="row switch">
      <div>
        <p class="status">
          <span role="status">{statusLine(current)}</span>
          {#if current.mock}<span class="tag" title="A test run against a stand-in for the update server">mock</span>{/if}
        </p>
        {#if error}<p class="note error" role="alert">{error}</p>{/if}
      </div>
      <button class="button" type="button" disabled={!canCheckNow(current)} onclick={() => void run(checkForUpdate)}>{checkLabel(current)}</button>
    </div>

    {#if current.update && current.canCheck}
      <div class="card">
        <p class="name">Tickpane {current.update.version}</p>
        {#if released}<p class="note">{released}</p>{/if}
        {#if notes}<p class="notes">{notes}</p>{/if}
        {#if showInstall(current) || current.phase !== "idle"}
          <div class="choices">
            <button class="button primary" type="button" disabled={current.phase !== "idle"} onclick={() => void run(installUpdate)}>{installLabel(current)}</button>
          </div>
          <p class="note">{INSTALL_NOTE}</p>
        {/if}
      </div>
    {/if}
  {/if}
</section>

<style>
  section {
    scroll-margin-top: var(--settings-space-m);
  }

  h2 {
    margin: 0 0 var(--settings-heading-gap);
    padding-bottom: var(--settings-heading-padding);
    border-bottom: 1px solid var(--hairline);
    font-size: var(--text-size-caption);
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--text-3);
    text-transform: uppercase;
  }

  h2:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  p {
    margin: 0;
  }

  .row {
    display: grid;
    align-items: start;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: var(--settings-gap);
    padding: var(--settings-row-padding);
  }

  .row > :global(:last-child) {
    margin-top: var(--settings-control-nudge);
  }

  .name {
    font-size: var(--text-size);
    font-weight: 600;
  }

  .status {
    font-size: var(--text-size);
    overflow-wrap: anywhere;
  }

  .note {
    margin-top: var(--settings-space-xs);
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.error {
    color: var(--overdue);
  }

  .notes {
    margin-top: var(--settings-space-s);
    font-size: var(--text-size-small);
    color: var(--text);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }

  .tag {
    margin-left: var(--settings-space-s);
    padding: var(--settings-tag-padding);
    border-radius: var(--radius-pill);
    background: color-mix(in srgb, var(--warn) 20%, transparent);
    font-size: var(--text-size-caption);
    color: var(--warn);
  }

  .card {
    margin-top: var(--settings-space-s);
    padding: var(--settings-card-padding);
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .choices {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--settings-space-m);
  }

  .button {
    flex: none;
    margin-top: var(--settings-space-s);
    padding: var(--settings-button-padding);
    border: 1px solid var(--hairline);
    border-radius: var(--radius-control);
    background: var(--fill-hover);
    cursor: default;
    transition: background-color 120ms ease;
  }

  .button.primary {
    border-color: color-mix(in srgb, var(--accent) 55%, transparent);
    font-weight: 600;
    color: var(--accent);
  }

  .button:hover:not(:disabled) {
    background: var(--fill-active);
  }

  .button:disabled {
    opacity: 0.45;
  }

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
