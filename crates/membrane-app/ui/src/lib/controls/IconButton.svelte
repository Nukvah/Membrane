<!-- Plain 32 px icon button, grey only on hover (the toolbar's); `soft` is the 34 px one on a
     grey tile. `label` is its name for screen readers and its tooltip. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import { tooltip } from "./tooltip";
  import type { IconName } from "../icons";

  let {
    icon,
    label,
    soft = false,
    filled = false,
    disabled = false,
    onclick,
  }: {
    icon: IconName;
    label: string;
    soft?: boolean;
    filled?: boolean;
    disabled?: boolean;
    onclick?: (e: MouseEvent) => void;
  } = $props();
</script>

<button class:soft aria-label={label} {disabled} {onclick} use:tooltip={label}>
  <Icon name={icon} size={16} {filled} />
</button>

<style>
  button {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    padding: 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--ink-dim);
    transition: background-color var(--fast);
  }
  button:hover:not(:disabled) { background: var(--field); }
  button:disabled { opacity: 0.4; }
  .soft { width: 34px; height: 34px; border-radius: 11px; background: var(--surface-soft); color: var(--ink); }
  .soft:hover:not(:disabled) { background: var(--line); }
</style>
