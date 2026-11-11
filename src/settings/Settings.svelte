<script lang="ts">
  // The settings screen. Every control takes effect at once: there is no Save
  // button and nothing needs a restart. The backend applies and keeps each
  // change, and this page shows the state that comes back, so what it shows is
  // what is in force. The window itself is run by src-tauri/src/settings_window.rs.
  import { onMount } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { nearestTextSize, OPACITY, TEXT_SIZES, WIDTH } from "../lib/appearance";
  import {
    checkReminders,
    closeSettings,
    disconnectAccount,
    dismissSettingsProblem,
    getAutostart,
    getData,
    getUiState,
    glassNote,
    onSyncStatus,
    onUiState,
    setAutostart,
    setCompact,
    setOpacity,
    setReminderLead,
    setReminders,
    setTextSize,
    setWidth,
    settingsReady,
    SOURCE_NAME,
    testReminder,
    type Autostart,
    type SyncStatus,
    type UiState,
  } from "../lib/backend";
  import ConnectPanel from "../widget/ConnectPanel.svelte";
  import HotkeyField from "./HotkeyField.svelte";
  import SkinPicker from "./SkinPicker.svelte";
  import Toggle from "./Toggle.svelte";

  let ui = $state<UiState | null>(null);
  let status = $state<SyncStatus | null>(null);
  /** What Windows has registered. Read from the registry, never remembered. */
  let autostart = $state<Autostart | null>(null);
  let autostartError = $state<string | null>(null);
  /** Why the glass is a solid colour for now, when Windows is the reason. */
  let glass = $state<string | null>(null);

  /** A slider's own value while it is being dragged, so that it does not wait for the round trip. */
  let dragged = $state<{ opacity?: number; width?: number }>({});

  /** When a reminder comes, in minutes before the task's time. Kept in step with REMINDER_LEADS in src-tauri/src/settings.rs. */
  const LEADS = [
    { minutes: 0, name: "On time", title: "At the task's time" },
    { minutes: 5, name: "5 min", title: "5 minutes before" },
    { minutes: 10, name: "10 min", title: "10 minutes before" },
    { minutes: 15, name: "15 min", title: "15 minutes before" },
    { minutes: 30, name: "30 min", title: "30 minutes before" },
    { minutes: 60, name: "1 hour", title: "An hour before" },
  ];
  /** Said for a moment after the test reminder is sent. */
  let testSent = $state(false);
  let testTimer: ReturnType<typeof setTimeout> | undefined;

  /** The question before disconnecting is showing. */
  let confirming = $state(false);
  let disconnecting = $state(false);
  let accountNote = $state<{ tone: "error" | "note"; text: string } | null>(null);

  const opacity = $derived(dragged.opacity ?? ui?.opacity ?? OPACITY.normal);
  const width = $derived(Math.round(dragged.width ?? ui?.width ?? WIDTH.min));
  const textSize = $derived(nearestTextSize(ui?.textSize ?? 100));
  const auth = $derived(status?.auth ?? null);

  /** How far along its track a slider is, for colouring the part behind the thumb. */
  const filled = (value: number, range: { min: number; max: number }) =>
    `${Math.min(100, Math.max(0, ((value - range.min) / (range.max - range.min)) * 100))}%`;

  /** What the "Start with Windows" switch shows, and says under it. */
  const startup = $derived.by((): { on: boolean; text: string } => {
    switch (autostart?.state) {
      case "on":
        return { on: true, text: "Windows starts Tickpane when you sign in." };
      case "elsewhere":
        return { on: true, text: "Windows starts another copy of Tickpane when you sign in:" };
      case "disabled":
        return { on: false, text: "Switched off in Windows’ own list (Task Manager → Startup apps). Turning it on here switches it on there too." };
      case "off":
        return { on: false, text: "Tickpane starts only when you open it." };
      default:
        return { on: false, text: "" };
    }
  });

  const messageOf = (reason: unknown) => (typeof reason === "string" ? reason : "Something went wrong. Try again.");

  onMount(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const keep = (subscription: Promise<() => void>) =>
      subscription.then((stop) => (disposed ? stop() : stops.push(stop)));

    keep(onUiState((next) => (ui = next)));
    keep(onSyncStatus((next) => (status = next)));

    Promise.all([getUiState(), getData()])
      .then(([initialUi, bundle]) => {
        ui = initialUi;
        // Unless an update has already come in, which is newer.
        status ??= bundle.status;
      })
      .catch((error) => console.error("could not read the settings", error))
      .finally(() => settingsReady());

    // The startup entry can be changed in Task Manager, and energy saver comes
    // and goes: both are asked again whenever this window comes to the front.
    askWindows();
    window.addEventListener("focus", askWindows);

    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
      window.removeEventListener("focus", askWindows);
      clearTimeout(testTimer);
    };
  });

  function tryReminder() {
    void testReminder();
    testSent = true;
    clearTimeout(testTimer);
    testTimer = setTimeout(() => (testSent = false), 6000);
  }

  function askWindows() {
    // Notifications can be switched off for Tickpane in Windows' settings meanwhile.
    void checkReminders();
    getAutostart().then(
      (next) => (autostart = next),
      (error) => console.error("could not read the startup entry", error),
    );
    glassNote().then(
      (next) => (glass = next),
      () => (glass = null),
    );
  }

  function slideOpacity(event: Event, keep: boolean) {
    const value = Number((event.currentTarget as HTMLInputElement).value);
    dragged.opacity = keep ? undefined : value;
    void setOpacity(value, keep);
  }

  function slideWidth(event: Event, keep: boolean) {
    const value = Number((event.currentTarget as HTMLInputElement).value);
    dragged.width = keep ? undefined : value;
    void setWidth(value, keep);
  }

  async function switchAutostart(enabled: boolean) {
    autostartError = null;
    try {
      autostart = await setAutostart(enabled);
    } catch (reason) {
      autostartError = messageOf(reason);
      askWindows();
    }
  }

  async function disconnect() {
    if (disconnecting) return;
    disconnecting = true;
    accountNote = null;
    try {
      const note = await disconnectAccount();
      accountNote = note ? { tone: "note", text: note } : null;
      confirming = false;
    } catch (reason) {
      accountNote = { tone: "error", text: messageOf(reason) };
    } finally {
      disconnecting = false;
    }
  }

  /** What opens at the bottom of the screen, such as the question before disconnecting, must not open out of sight. */
  function reveal(node: HTMLElement) {
    node.scrollIntoView({ block: "nearest" });
  }

  function beginDrag(event: MouseEvent) {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button")) return;
    void getCurrentWindow().startDragging();
  }
</script>

<svelte:window oncontextmenu={(event) => event.preventDefault()} />

<main class="sheet" class:no-backdrop={ui?.backdrop === "none"}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="head" onmousedown={beginDrag}>
    <div class="titles">
      <h1>Settings</h1>
      <p class="sub">
        Tickpane{#if ui}&nbsp;{ui.version}{/if}
        {#if ui?.mockApi}<span class="tag" title="A test run against a stand-in for the Todoist API">mock API</span>{/if}
      </p>
    </div>
    <button class="icon-button" type="button" title="Close" aria-label="Close settings" onclick={() => void closeSettings()}>
      <svg width="14" height="14" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" aria-hidden="true">
        <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" />
      </svg>
    </button>
  </header>

  {#if ui?.settingsProblem}
    <div class="banner" role="alert">
      <p>{ui.settingsProblem}</p>
      <button class="button" type="button" onclick={() => void dismissSettingsProblem()}>OK</button>
    </div>
  {/if}

  <div class="body">
    {#if ui}
      <section aria-labelledby="hotkey-heading">
        <h2 id="hotkey-heading">Hotkeys</h2>
        <p class="name field-name" id="quick-add-hotkey">Quick add</p>
        <HotkeyField action="quickAdd" label="Quick add hotkey" hotkey={ui.hotkey} />
        <p class="name field-name second" id="peek-hotkey">Peek</p>
        <HotkeyField action="peek" label="Peek hotkey" hotkey={ui.peekHotkey} />
      </section>

      <section aria-labelledby="widget-heading">
        <h2 id="widget-heading">Widget</h2>
        <p class="lead">These change the widget on your desktop straight away. If windows cover it, press Win+D, then click this window in the taskbar.</p>

        <div class="row">
          <label for="opacity">Glass opacity</label>
          <input
            id="opacity"
            type="range"
            min={OPACITY.min}
            max={OPACITY.max}
            step={OPACITY.step}
            value={opacity}
            style:--filled={filled(opacity, OPACITY)}
            oninput={(event) => slideOpacity(event, false)}
            onchange={(event) => slideOpacity(event, true)}
          />
          <span class="value">{opacity}%</span>
        </div>
        {#if glass}<p class="note warn">{glass}</p>{/if}

        <div class="row">
          <label for="width">Width</label>
          <input
            id="width"
            type="range"
            min={WIDTH.min}
            max={WIDTH.max}
            step={WIDTH.step}
            value={Math.min(width, WIDTH.max)}
            style:--filled={filled(width, WIDTH)}
            oninput={(event) => slideWidth(event, false)}
            onchange={(event) => slideWidth(event, true)}
          />
          <span class="value">{width}</span>
        </div>

        <div class="row">
          <span class="name" id="text-size-label">Text size</span>
          <div class="segments" role="radiogroup" aria-labelledby="text-size-label">
            {#each TEXT_SIZES as size (size.percent)}
              <button type="button" role="radio" aria-checked={size.percent === textSize.percent} title="{size.percent}%" onclick={() => void setTextSize(size.percent)}>
                {size.name}
              </button>
            {/each}
          </div>
        </div>

        <div class="row switch">
          <div>
            <p class="name">Compact</p>
            <p class="note">Folds the widget down to its title and a task count. A click on it opens it again.</p>
          </div>
          <Toggle checked={ui.compact} label="Compact" onchange={(next) => void setCompact(next)} />
        </div>
        <p class="note quiet">To move the widget or change its height, unlock it and drag.</p>
      </section>

      <SkinPicker notice={ui.skinNotice} />

      <section aria-labelledby="reminders-heading">
        <h2 id="reminders-heading">Reminders</h2>
        <div class="row switch">
          <div>
            <p class="name">Remind me</p>
            <p class="note">A Windows notification when a task with a time comes due, with Done and Snooze. Tasks with only a date get none.</p>
          </div>
          <Toggle checked={ui.reminders} label="Reminders" onchange={(next) => void setReminders(next)} />
        </div>
        <div class="row">
          <span class="name" id="lead-label">When</span>
          <div class="segments" role="radiogroup" aria-labelledby="lead-label">
            {#each LEADS as lead (lead.minutes)}
              <button type="button" role="radio" aria-checked={lead.minutes === ui.reminderLead} disabled={!ui.reminders} title={lead.title} onclick={() => void setReminderLead(lead.minutes)}>
                {lead.name}
              </button>
            {/each}
          </div>
        </div>
        {#if ui.reminderNote}<p class="note warn" role="status">{ui.reminderNote}</p>{/if}
        <div class="row switch">
          <p class="note quiet">Do not disturb is Windows' own: it holds reminders back, or lets them through, as you set it there.</p>
          <button class="button" type="button" disabled={!ui.reminders} onclick={tryReminder}>{testSent ? "Sent" : "Show a test reminder"}</button>
        </div>
      </section>

      <section aria-labelledby="windows-heading">
        <h2 id="windows-heading">Windows</h2>
        <div class="row switch" title={autostart ? `Startup entry “${autostart.entry}”, for your Windows account only` : undefined}>
          <div>
            <p class="name">Start with Windows</p>
            <p class="note" role="status">{startup.text}</p>
            {#if autostart?.state === "elsewhere" && autostart.otherProgram}
              <p class="note path">{autostart.otherProgram}</p>
              <button class="button" type="button" onclick={() => void switchAutostart(true)}>Start this copy instead</button>
            {/if}
            {#if autostartError}<p class="note error" role="alert">{autostartError}</p>{/if}
          </div>
          <Toggle checked={startup.on} label="Start with Windows" disabled={autostart === null} onchange={(next) => void switchAutostart(next)} />
        </div>
      </section>

      <section aria-labelledby="account-heading">
        <h2 id="account-heading">Account</h2>
        {#if auth === "ok" || (auth === "invalid" && confirming)}
          {#if confirming}
            <div class="confirm" role="alertdialog" aria-labelledby="confirm-title" aria-describedby="confirm-text" use:reveal>
              <p class="name" id="confirm-title">Disconnect from {SOURCE_NAME}?</p>
              <p class="note" id="confirm-text">
                The token and the copy of your tasks kept on this PC are removed, and the widget goes back to its connect screen. Nothing changes in {SOURCE_NAME}.
              </p>
              <div class="choices">
                <button class="button danger" type="button" disabled={disconnecting} onclick={() => void disconnect()}>
                  {disconnecting ? "Disconnecting…" : "Disconnect"}
                </button>
                <button class="button" type="button" disabled={disconnecting} onclick={() => (confirming = false)}>Cancel</button>
              </div>
            </div>
          {:else}
            <div class="row switch">
              <div>
                <p class="name">{SOURCE_NAME}</p>
                <p class="note">Connected. The API token is kept in Windows Credential Manager as “{ui.tokenEntry}”.</p>
              </div>
              <button class="button" type="button" onclick={() => ((confirming = true), (accountNote = null))}>Disconnect…</button>
            </div>
          {/if}
        {:else if auth !== null}
          <ConnectPanel invalid={auth === "invalid"} />
          {#if auth === "invalid"}
            <button class="button quiet" type="button" onclick={() => ((confirming = true), (accountNote = null))}>Remove the saved token instead…</button>
          {/if}
        {/if}
        {#if accountNote}
          <p class="note {accountNote.tone === 'error' ? 'error' : 'warn'}" role="alert">{accountNote.text}</p>
        {/if}
      </section>
    {/if}
  </div>
</main>

<style>
  .sheet {
    display: flex;
    flex-direction: column;
    height: 100%;
    border-radius: var(--radius-window);
    /* The widget's sheen; the acrylic behind the window supplies the colour.
       The hairline is a little stronger than the widget's, as on the quick-add
       box, to give the window an edge over a dark one behind it. */
    background: linear-gradient(180deg, var(--sheen) 0, transparent 160px);
    box-shadow: inset 0 0 0 1px var(--hairline-strong);
  }

  /* No blur available: carry the darkness ourselves so text stays readable. */
  .sheet.no-backdrop {
    background-color: rgba(var(--solid), 0.96);
  }

  .head {
    display: flex;
    flex: none;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    padding: 16px 12px 12px 20px;
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--text-size-title);
    font-weight: 600;
    line-height: 1.25;
  }

  .sub {
    margin: 2px 0 0;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .tag {
    margin-left: 4px;
    padding: 1px 7px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--warn) 20%, transparent);
    font-size: var(--text-size-caption);
    color: var(--warn);
  }

  .icon-button {
    display: grid;
    flex: none;
    place-items: center;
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

  .banner {
    display: flex;
    flex: none;
    align-items: flex-start;
    gap: 10px;
    margin: 0 20px 12px;
    padding: 9px 10px 9px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-raised);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--warn) 45%, transparent);
  }

  .banner p {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow-wrap: anywhere;
    font-size: var(--text-size-small);
    color: var(--warn);
    /* It names a file and a folder, which are worth copying. */
    user-select: text;
    -webkit-user-select: text;
  }

  .body {
    flex: 1;
    min-height: 0;
    padding: 0 12px 18px 20px;
    overflow-y: auto;
    scrollbar-gutter: stable;
  }

  section + section {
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

  .lead {
    margin-bottom: 6px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .row {
    display: grid;
    grid-template-columns: 92px minmax(0, 1fr) 40px;
    align-items: center;
    gap: 12px;
    min-height: 34px;
  }

  /* A label with its explanation on the left, a switch or a button on the right. */
  .row.switch {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    padding: 6px 0;
  }

  .row.switch > :global(:last-child) {
    margin-top: 1px;
  }

  .segments {
    display: flex;
    grid-column: 2 / -1;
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

  .segments button:hover {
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

  .value {
    font-size: var(--text-size-small);
    font-variant-numeric: tabular-nums;
    color: var(--text-2);
    text-align: right;
  }

  .note {
    margin-top: 2px;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  /* The name over each hotkey field. */
  .field-name {
    margin-bottom: 5px;
  }

  .field-name.second {
    margin-top: 14px;
  }

  .note.quiet {
    color: var(--text-3);
  }

  .note.warn {
    margin-bottom: 4px;
    color: var(--warn);
  }

  .note.error {
    color: var(--overdue);
  }

  .note.path {
    overflow-wrap: anywhere;
    color: var(--text);
    user-select: text;
    -webkit-user-select: text;
  }

  /* The slider: a thin track, coloured up to the thumb. */
  input[type="range"] {
    width: 100%;
    height: 22px;
    margin: 0;
    padding: 0;
    border: 0;
    border-radius: 999px;
    background: transparent;
    appearance: none;
    -webkit-appearance: none;
  }

  input[type="range"]::-webkit-slider-runnable-track {
    height: 4px;
    border-radius: 999px;
    background: linear-gradient(to right, var(--accent) var(--filled, 50%), var(--track) var(--filled, 50%));
  }

  input[type="range"]::-webkit-slider-thumb {
    width: 14px;
    height: 14px;
    margin-top: -5px;
    border-radius: 50%;
    background: var(--thumb);
    box-shadow: 0 0 0 1px var(--thumb-edge);
    appearance: none;
    -webkit-appearance: none;
  }

  input[type="range"]:hover::-webkit-slider-thumb {
    filter: brightness(1.06);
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
    margin-top: 4px;
    border-color: transparent;
    background: transparent;
    font-size: var(--text-size-small);
    color: var(--text-2);
  }

  .row.switch .button {
    margin-top: 6px;
  }

  .confirm {
    /* Room below it when it is scrolled into view. */
    scroll-margin: 14px;
    padding: 10px 12px 12px;
    border-radius: var(--radius-control);
    background: var(--surface-sunken);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--overdue) 35%, transparent);
  }

  .choices {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }

  .icon-button:focus-visible,
  .button:focus-visible,
  .segments button:focus-visible,
  input[type="range"]:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }

  .segments button:focus-visible {
    outline-offset: -2px;
  }
</style>
