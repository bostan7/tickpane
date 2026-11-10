<script lang="ts">
  let {
    checked,
    label,
    disabled = false,
    onchange,
  }: {
    checked: boolean;
    /** What the switch turns on and off, for screen readers. */
    label: string;
    disabled?: boolean;
    /** Called with the state the user asked for. The switch itself shows `checked`. */
    onchange: (checked: boolean) => void;
  } = $props();
</script>

<button class="toggle" type="button" role="switch" aria-checked={checked} aria-label={label} {disabled} onclick={() => onchange(!checked)}>
  <span class="knob"></span>
</button>

<style>
  .toggle {
    position: relative;
    flex: none;
    width: 36px;
    height: 20px;
    padding: 0;
    border: 1px solid var(--control-border);
    border-radius: 999px;
    background: var(--fill-sunken);
    cursor: default;
    transition:
      background-color 140ms ease,
      border-color 140ms ease;
  }

  .knob {
    position: absolute;
    top: 3px;
    left: 3px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--text-2);
    transition:
      transform 140ms ease,
      background-color 140ms ease;
  }

  .toggle[aria-checked="true"] {
    border-color: var(--accent);
    background: var(--accent);
  }

  .toggle[aria-checked="true"] .knob {
    background: var(--on-accent);
    transform: translateX(16px);
  }

  .toggle:hover:not(:disabled) .knob {
    transform: scale(1.12);
  }

  .toggle[aria-checked="true"]:hover:not(:disabled) .knob {
    transform: translateX(16px) scale(1.12);
  }

  .toggle:disabled {
    opacity: 0.45;
  }

  .toggle:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  @media (prefers-reduced-motion: reduce) {
    .toggle,
    .knob {
      transition: none;
    }
  }
</style>
