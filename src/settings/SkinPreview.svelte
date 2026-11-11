<script lang="ts">
  // A small drawing of the widget in one skin. The skin's variables are set on
  // this element only, so the rest of the window keeps the skin in use. Values
  // that are not allowed are dropped. A variable the skin does not name shows
  // Default's value, as the real widget would with that skin in use.
  import { previewPairs } from "../lib/skin";

  let { vars }: { vars: Record<string, string> } = $props();

  function skinVars(node: HTMLElement, current: Record<string, string>) {
    let set: string[] = [];
    const apply = (next: Record<string, string>) => {
      for (const name of set) node.style.removeProperty(name);
      const pairs = previewPairs(next);
      for (const [name, value] of pairs) node.style.setProperty(name, value);
      set = pairs.map(([name]) => name);
    };
    apply(current);
    return { update: apply };
  }
</script>

<div class="mini" aria-hidden="true" use:skinVars={vars}>
  <p class="title">Today</p>
  <div class="task">
    <span class="tick p1"></span>
    <span class="label">Send the report</span>
  </div>
  <div class="task">
    <span class="tick p2"></span>
    <span class="label">Call the dentist</span>
    <span class="late">Mon</span>
  </div>
  <span class="chip">Add a task</span>
</div>

<style>
  .mini {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px 9px 9px;
    border-radius: var(--radius-window);
    background:
      linear-gradient(180deg, var(--sheen) 0, transparent 40px),
      rgba(var(--solid), 0.8);
    box-shadow: inset 0 0 0 1px var(--hairline-strong);
    font-family: var(--font-skin, var(--font-text));
    font-size: var(--text-size-caption);
    color: var(--text);
    color-scheme: var(--color-scheme);
  }

  .title {
    margin: 0 0 2px;
    font-size: var(--text-size-small);
    font-weight: 600;
  }

  .task {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 3px 4px;
    border-radius: var(--radius-control);
    background: var(--fill-hover);
  }

  .tick {
    flex: none;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-3);
  }

  .tick.p1 {
    box-shadow: inset 0 0 0 1.5px var(--p1);
  }

  .tick.p2 {
    box-shadow: inset 0 0 0 1.5px var(--p2);
  }

  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .late {
    flex: none;
    color: var(--overdue);
  }

  .chip {
    align-self: flex-start;
    margin-top: 2px;
    padding: 1px 7px;
    border-radius: var(--radius-control);
    background: var(--accent);
    color: var(--on-accent);
  }
</style>
