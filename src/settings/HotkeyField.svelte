<script lang="ts">
  // The field for choosing one of the hotkeys: the one that opens quick add,
  // or the one that brings the widget to the front. A combination can be
  // pressed in it or typed into it; either way it only fills the field, and
  // Enter or "Set" puts it to use. Nothing is taken over by accident that way,
  // such as Ctrl+V by someone who meant to paste.
  import { hotkeyCaution, setHotkey, type HotkeyAction, type HotkeyStatus } from "../lib/backend";
  import { HOTKEY_WORDS, readKeyPress } from "../lib/hotkeys";

  let { action, label, hotkey }: { action: HotkeyAction; label: string; hotkey: HotkeyStatus } = $props();

  const words = $derived(HOTKEY_WORDS[action]);
  const DEFAULT = $derived(words.default);

  /** What the field holds while it differs from the hotkey in use. */
  let draft = $state<string | null>(null);
  /** The modifier keys held so far, while waiting for the key itself. */
  let held = $state("");
  let busy = $state(false);
  /** Why the last attempt was refused, in the backend's words. */
  let error = $state<string | null>(null);
  /** A key was pressed that cannot be part of a hotkey. */
  let unusable = $state(false);
  /** A warning about the hotkey in use, such as a character it takes away. */
  let caution = $state<string | null>(null);

  const shown = $derived(held || (draft ?? hotkey.combination));
  const wanted = $derived((draft ?? hotkey.combination).trim());
  const dirty = $derived(draft !== null && wanted !== hotkey.combination);

  // The warning belongs to the hotkey in use, and changes when that does.
  $effect(() => {
    const combination = hotkey.state === "active" ? hotkey.combination : "";
    let stale = false;
    if (combination === "") {
      caution = null;
    } else {
      hotkeyCaution(action, combination).then(
        (text) => !stale && (caution = text),
        () => !stale && (caution = null),
      );
    }
    return () => {
      stale = true;
    };
  });

  async function apply(text: string) {
    if (busy) return;
    busy = true;
    error = null;
    unusable = false;
    try {
      await setHotkey(action, text.trim());
      // The state that comes back holds the combination, written the tidy way.
      draft = null;
    } catch (reason) {
      draft = text;
      error = typeof reason === "string" ? reason : "The hotkey could not be changed.";
    } finally {
      busy = false;
    }
  }

  function revert() {
    draft = null;
    held = "";
    error = null;
    unusable = false;
  }

  function readKey(event: KeyboardEvent) {
    if (busy) return;
    const reading = readKeyPress(event);
    if (reading.kind === "typing") {
      if (event.key === "Enter") {
        event.preventDefault();
        if (dirty) void apply(wanted);
      } else if (event.key === "Escape") {
        revert();
      }
      return;
    }
    // A combination shown to the field: it must not also do what it usually does.
    event.preventDefault();
    unusable = reading.kind === "unusable";
    if (reading.kind === "held") {
      held = reading.text;
    } else if (reading.kind === "combination") {
      held = "";
      error = null;
      draft = reading.text;
    } else {
      held = "";
    }
  }

  function typed(event: Event) {
    error = null;
    unusable = false;
    draft = (event.currentTarget as HTMLInputElement).value;
  }
</script>

<div class="hotkey">
  <div class="line">
    <input
      type="text"
      value={shown}
      aria-label={label}
      placeholder="No hotkey"
      title="Press the keys you want, or type them, such as Ctrl+Alt+Y"
      autocomplete="off"
      spellcheck="false"
      readonly={busy}
      oninput={typed}
      onkeydown={readKey}
      onkeyup={() => (held = "")}
      onblur={() => (held = "")}
    />
    {#if dirty}
      <button class="button primary" type="button" disabled={busy} onclick={() => void apply(wanted)}>Set</button>
      <button class="button" type="button" disabled={busy} onclick={revert}>Cancel</button>
    {:else}
      <button class="button" type="button" title="Go back to {DEFAULT}" disabled={busy || (hotkey.combination === DEFAULT && hotkey.state === "active")} onclick={() => void apply(DEFAULT)}>
        Default
      </button>
      <button class="button" type="button" title="Have no hotkey" disabled={busy || hotkey.state === "off"} onclick={() => void apply("")}>Off</button>
    {/if}
  </div>

  {#if error}
    <p class="say error" role="alert">
      {error}
      {#if hotkey.state === "active"}{hotkey.combination} stays the hotkey.{/if}
    </p>
  {:else if unusable}
    <p class="say warn" role="status">That key cannot be part of a hotkey. Use a letter, a digit, F1 to F24, or a key such as Space or Home.</p>
  {:else if dirty}
    <p class="say" role="status">Press Enter to use {wanted === "" ? "no hotkey" : wanted}, Esc to leave it as it was.</p>
  {:else if hotkey.problem}
    <p class="say warn" role="status">{hotkey.problem} {words.without}</p>
  {:else if hotkey.state === "off"}
    <p class="say" role="status">No hotkey. {words.without}</p>
  {:else}
    <p class="say" role="status">{hotkey.combination} {words.does}. To change it, click the field and press the new keys.</p>
    {#if caution}<p class="say warn">{caution}</p>{/if}
  {/if}
</div>

<style>
  .line {
    display: flex;
    gap: 6px;
  }

  input {
    flex: 1;
    min-width: 0;
    font-weight: 600;
    letter-spacing: 0.01em;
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
    opacity: 0.4;
  }

  .button.primary {
    border-color: transparent;
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .button.primary:hover:not(:disabled) {
    background: var(--accent);
    filter: brightness(1.08);
  }

  .button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .say {
    margin: 6px 1px 0;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .say.warn {
    color: var(--warn);
  }

  .say.error {
    color: var(--overdue);
  }
</style>
