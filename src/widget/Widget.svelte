<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { getUiState, onUiState, setLocked, widgetReady, type UiState } from "../lib/backend";

  let ui = $state<UiState | null>(null);
  let now = $state(new Date());

  // Until the backend answers, behave as locked so nothing can be dragged by accident.
  const locked = $derived(ui?.locked ?? true);

  const dateLabel = $derived(
    now.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" }),
  );

  const layerLabel = $derived.by(() => {
    switch (ui?.pin.mode) {
      case "desktop":
        return "Desktop, behind all windows";
      case "fallback":
        return "Fallback, bottom of the stack";
      case "disabled":
        return "Off (debug run)";
      default:
        return "Checking…";
    }
  });

  const displayLabel = $derived.by(() => {
    if (!ui?.monitor) return "Unknown";
    // Windows names monitors like \\.\DISPLAY1.
    const name = ui.monitor.name.replace(/^\\\\\.\\/, "");
    return `${name} · ${Math.round(ui.monitor.scale * 100)}%`;
  });

  const statusLabel = $derived.by(() => {
    if (!ui) return "Starting…";
    if (!locked) return "Drag the header to move, an edge to resize";
    if (ui.pin.mode === "desktop") return "Pinned to desktop";
    if (ui.pin.mode === "fallback") return "Desktop not found, staying behind windows";
    return "Pinning is off";
  });

  onMount(() => {
    let disposed = false;
    let stopListening: (() => void) | undefined;

    onUiState((next) => (ui = next)).then((stop) => {
      if (disposed) stop();
      else stopListening = stop;
    });

    getUiState()
      .then((initial) => (ui = initial))
      .catch((error) => console.error("could not read the widget state", error))
      .finally(() => widgetReady());

    const clock = setInterval(() => (now = new Date()), 30_000);

    return () => {
      disposed = true;
      stopListening?.();
      clearInterval(clock);
    };
  });

  function beginDrag(event: MouseEvent) {
    if (locked || event.button !== 0) return;
    if ((event.target as HTMLElement).closest("button")) return;
    void getCurrentWindow().startDragging();
  }

  function toggleLock() {
    if (ui) void setLocked(!ui.locked);
  }
</script>

<svelte:window oncontextmenu={(event) => event.preventDefault()} />

<main class="card" class:unlocked={!locked} class:no-backdrop={ui?.backdrop === "none"}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="header" onmousedown={beginDrag}>
    <div class="titles">
      <h1>Today</h1>
      <p class="date">{dateLabel}</p>
    </div>

    <button
      class="icon-button"
      class:active={!locked}
      type="button"
      title={locked ? "Unlock to move and resize" : "Lock position"}
      aria-label={locked ? "Unlock to move and resize" : "Lock position"}
      aria-pressed={!locked}
      onclick={toggleLock}
    >
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <rect x="3.5" y="7.5" width="9" height="6" rx="1.5" />
        {#if locked}
          <path d="M5.5 7.5V5.2a2.5 2.5 0 0 1 5 0v2.3" />
        {:else}
          <path d="M5.5 7.5V5.2a2.5 2.5 0 0 1 4.85-.85" />
        {/if}
      </svg>
    </button>
  </header>

  <section class="body">
    <div class="empty">
      <svg width="30" height="30" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="12" cy="12" r="8.5" />
        <path d="M8.4 12.3l2.4 2.4 4.8-5.2" />
      </svg>
      <p class="empty-title">No account connected yet</p>
      <p class="empty-text">Task syncing arrives in the next milestone.</p>
    </div>

    <dl class="facts">
      <div><dt>Layer</dt><dd>{layerLabel}</dd></div>
      <div><dt>Show desktop</dt><dd>{ui?.pin.showDesktop ? "Active" : "Inactive"}</dd></div>
      <div><dt>Display</dt><dd>{displayLabel}</dd></div>
      <div><dt>Position</dt><dd>{locked ? "Locked" : "Unlocked"}</dd></div>
    </dl>
  </section>

  <footer class="footer">
    <span class="dot" class:warn={ui !== null && ui.pin.mode !== "desktop"}></span>
    <span class="status">{statusLabel}</span>
    {#if ui}<span class="version">v{ui.version}</span>{/if}
  </footer>
</main>

<style>
  .card {
    display: flex;
    flex-direction: column;
    height: 100%;
    border-radius: var(--radius-window);
    /* A faint sheen at the top edge; the acrylic backdrop supplies the body colour. */
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.05) 0, rgba(255, 255, 255, 0) 140px);
    box-shadow: inset 0 0 0 1px var(--hairline);
    transition: box-shadow 160ms ease;
  }

  /* No blur available: carry the darkness ourselves so text stays readable. */
  .card.no-backdrop {
    background-color: rgba(22, 22, 26, 0.86);
  }

  .card.unlocked {
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 70%, transparent);
  }

  .header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 16px 12px 10px 18px;
  }

  .unlocked .header {
    cursor: grab;
  }

  .unlocked .header:active {
    cursor: grabbing;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: 17px;
    font-weight: 600;
    line-height: 1.25;
  }

  .date {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--text-2);
  }

  .icon-button {
    display: grid;
    place-items: center;
    flex: none;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-2);
    cursor: default;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .icon-button:hover {
    background: var(--fill-hover);
    color: var(--text);
  }

  .icon-button:active {
    background: var(--fill-active);
  }

  .icon-button.active {
    color: var(--accent);
  }

  .icon-button:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .body {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 18px;
    min-height: 0;
    padding: 4px 18px 12px;
    overflow: auto;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 26px 8px 6px;
    color: var(--text-2);
    text-align: center;
  }

  .empty svg {
    margin-bottom: 10px;
    color: var(--text-3);
  }

  .empty-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    color: var(--text);
  }

  .empty-text {
    margin: 4px 0 0;
    font-size: 12px;
  }

  .facts {
    display: flex;
    flex-direction: column;
    margin: 0;
    border-top: 1px solid var(--hairline);
  }

  .facts div {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--hairline);
  }

  dt {
    flex: none;
    color: var(--text-2);
  }

  dd {
    margin: 0;
    text-align: right;
  }

  .footer {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 18px 12px;
    font-size: 11.5px;
    color: var(--text-3);
  }

  .dot {
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--ok);
  }

  .dot.warn {
    background: var(--warn);
  }

  .status {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .version {
    flex: none;
  }
</style>
