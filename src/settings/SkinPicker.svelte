<script lang="ts">
  // The Skin section of the settings: the skins on offer as cards, with install,
  // remove and drop-a-file. Choosing a card puts that skin in use everywhere at
  // once (the backend sends it to every window), so this page keeps no copy of
  // which one is chosen beyond what the backend last said.
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import {
    dismissSkinNotice,
    installSkin,
    listSkins,
    onSkinChanged,
    openSkinsFolder,
    pickSkinFile,
    removeSkin,
    setSkin,
    skinLook,
    type SkinSummary,
  } from "../lib/backend";
  import SkinPreview from "./SkinPreview.svelte";

  let { notice = null }: { notice?: string | null } = $props();

  let skins = $state<SkinSummary[]>([]);
  let current = $state<string | null>(null);
  let note = $state<{ tone: "error" | "note"; text: string; useId?: string } | null>(null);
  /** The installed skin whose Remove question is showing. */
  let removing = $state<string | null>(null);
  let busy = $state(false);
  let dropping = $state(false);

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  async function refresh() {
    try {
      skins = await listSkins();
    } catch (reason) {
      console.error("could not list the skins", reason);
    }
  }

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then(
        (stop) => (disposed ? stop() : stops.push(stop)),
        (error) => console.error("could not subscribe", error),
      );

    skinLook().then((look) => (current = look.id), () => {});
    keep(onSkinChanged((look) => (current = look.id)));
    keep(
      getCurrentWebview().onDragDropEvent((event) => {
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") dropping = true;
        else if (payload.type === "leave") dropping = false;
        else if (payload.type === "drop") {
          dropping = false;
          void installPaths(payload.paths);
        }
      }),
    );
    void refresh();
    window.addEventListener("focus", refresh);
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      window.removeEventListener("focus", refresh);
    };
  });

  async function choose(id: string) {
    if (id === current || busy) return;
    note = null;
    try {
      current = (await setSkin(id)).id;
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
    }
  }

  async function installPaths(paths: string[]) {
    if (busy) return;
    busy = true;
    note = null;
    try {
      for (const path of paths) {
        if (!path.toLowerCase().endsWith(".json")) {
          note = { tone: "error", text: "That is not a skin file." };
          continue;
        }
        try {
          const done = await installSkin(path);
          note = {
            tone: "note",
            text: `${done.updated ? "Updated" : "Installed"} “${done.skin.name}”.`,
            useId: done.skin.id,
          };
        } catch (reason) {
          note = { tone: "error", text: messageOf(reason) };
        }
      }
    } finally {
      busy = false;
      await refresh();
    }
  }

  async function install() {
    if (busy) return;
    let path: string | null = null;
    try {
      path = await pickSkinFile();
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
      return;
    }
    if (path) await installPaths([path]);
  }

  async function remove(id: string) {
    if (busy) return;
    busy = true;
    note = null;
    try {
      await removeSkin(id);
      removing = null;
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
    } finally {
      busy = false;
      await refresh();
      skinLook().then((look) => (current = look.id), () => {});
    }
  }

  async function folder() {
    try {
      await openSkinsFolder();
    } catch (reason) {
      note = { tone: "error", text: messageOf(reason) };
    }
  }

  /** Arrow keys move the choice among the working skins, as in any radio group. */
  function arrow(event: KeyboardEvent, index: number) {
    const usable = skins.filter((skin) => !skin.problem);
    const at = usable.findIndex((skin) => skin.id === skins[index].id);
    let next = at;
    if (event.key === "ArrowRight" || event.key === "ArrowDown") next = (at + 1) % usable.length;
    else if (event.key === "ArrowLeft" || event.key === "ArrowUp") next = (at - 1 + usable.length) % usable.length;
    else return;
    event.preventDefault();
    void choose(usable[next].id);
    (event.currentTarget as HTMLElement).closest(".cards")?.querySelectorAll<HTMLElement>(".pick")[next]?.focus();
  }

  /** What opens at the bottom of the screen must not open out of sight. */
  function reveal(node: HTMLElement) {
    node.scrollIntoView({ block: "nearest" });
  }
</script>

<section aria-labelledby="skin-heading" class:dropping>
  <h2 id="skin-heading">Skin</h2>

  {#if notice}
    <div class="notice" role="alert">
      <p>{notice}</p>
      <button class="button" type="button" onclick={() => void dismissSkinNotice()}>Dismiss</button>
    </div>
  {/if}

  <p class="lead">A skin sets the colours, text and shapes of Tickpane. It applies at once.</p>

  <div class="cards" role="radiogroup" aria-label="Skin">
    {#each skins as skin, index (skin.id)}
      {#if skin.problem}
        <div class="card broken">
          <p class="name">{skin.name}</p>
          <p class="note error">{skin.problem}</p>
          {#if removing === skin.id}
            <div class="confirm" role="alertdialog" aria-label="Remove {skin.name}" use:reveal>
              <p class="note">Delete this file from the skins folder?</p>
              <div class="choices">
                <button class="button danger" type="button" disabled={busy} onclick={() => void remove(skin.id)}>Remove</button>
                <button class="button" type="button" disabled={busy} onclick={() => (removing = null)}>Cancel</button>
              </div>
            </div>
          {:else}
            <button class="button" type="button" onclick={() => (removing = skin.id)}>Remove…</button>
          {/if}
        </div>
      {:else}
        <div class="card" class:chosen={skin.id === current}>
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <div
            class="pick"
            role="radio"
            aria-checked={skin.id === current}
            tabindex={skin.id === current || (current === null && index === 0) ? 0 : -1}
            title={skin.description ?? skin.name}
            onclick={() => void choose(skin.id)}
            onkeydown={(event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                void choose(skin.id);
              } else arrow(event, index);
            }}
          >
            <SkinPreview vars={skin.vars} />
            <p class="name">{skin.name}</p>
            <p class="note">{skin.builtIn ? "" : `by ${skin.author} · `}v{skin.version}</p>
          </div>
          {#if !skin.builtIn}
            {#if removing === skin.id}
              <div class="confirm" role="alertdialog" aria-label="Remove {skin.name}" use:reveal>
                <p class="note">Delete “{skin.name}” from the skins folder?</p>
                <div class="choices">
                  <button class="button danger" type="button" disabled={busy} onclick={() => void remove(skin.id)}>Remove</button>
                  <button class="button" type="button" disabled={busy} onclick={() => (removing = null)}>Cancel</button>
                </div>
              </div>
            {:else}
              <button class="button quiet" type="button" onclick={() => (removing = skin.id)}>Remove…</button>
            {/if}
          {/if}
        </div>
      {/if}
    {/each}
  </div>

  <div class="actions">
    <button class="button" type="button" disabled={busy} onclick={() => void install()}>Install a skin…</button>
    <button class="button" type="button" onclick={() => void folder()}>Open skins folder</button>
  </div>

  {#if note}
    <div class="note-row" role={note.tone === "error" ? "alert" : "status"}>
      <p class="note {note.tone === 'error' ? 'error' : ''}">{note.text}</p>
      {#if note.useId && note.useId !== current}
        <button class="button" type="button" onclick={() => void choose(note!.useId!)}>Use it</button>
      {/if}
    </div>
  {/if}

  <p class="note quiet">
    {dropping ? "Drop the file to install it." : "Skins are files ending in .tickpane-skin.json. Anyone can make one: see the skin guide, docs/skins.md, on Tickpane’s GitHub page."}
  </p>
</section>

<style>
  /* The settings page's "section + section" gap (18px) does not reach this
     component's section, so it keeps the same gap on both sides itself; the
     4px padding is for the drop outline. */
  section {
    padding: 4px;
    margin: 14px -4px;
    border-radius: var(--radius-control);
  }

  section.dropping {
    box-shadow: inset 0 0 0 2px var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }

  p {
    margin: 0;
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

  .lead {
    margin-bottom: 8px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .notice {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    margin-bottom: 8px;
    padding: 9px 10px 9px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--warn) 45%, transparent);
  }

  .notice p {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
    font-size: var(--text-size-small);
    color: var(--warn);
    user-select: text;
    -webkit-user-select: text;
  }

  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 10px;
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding: 6px;
    border-radius: var(--radius-control);
    box-shadow: inset 0 0 0 1px var(--hairline);
  }

  .card.chosen {
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .card.broken {
    align-items: flex-start;
    grid-column: 1 / -1;
  }

  .pick {
    display: flex;
    flex-direction: column;
    gap: 3px;
    cursor: default;
  }

  .name {
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card.broken .name {
    max-width: 100%;
  }

  .note {
    font-size: var(--text-size-small);
    color: var(--text-2);
    overflow-wrap: anywhere;
  }

  .note.quiet {
    margin-top: 8px;
    color: var(--text-3);
  }

  .note.error {
    color: var(--overdue);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 10px;
  }

  .note-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 8px;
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

  .button.danger {
    border-color: color-mix(in srgb, var(--overdue) 55%, transparent);
    font-weight: 600;
    color: var(--overdue);
  }

  .button.quiet {
    align-self: flex-start;
    border-color: transparent;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .confirm {
    scroll-margin: 14px;
    padding: 8px 10px 10px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--overdue) 35%, transparent);
  }

  .choices {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }

  .pick:focus-visible,
  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
</style>
