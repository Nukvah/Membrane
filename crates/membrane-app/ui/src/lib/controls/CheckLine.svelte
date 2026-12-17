<!-- A checkbox with its label. `option` is the lighter one used in dialogs (CheckOption);
     `note` is grey text after the label ("coming later"). -->
<script lang="ts">
  import Check from "./Check.svelte";

  let {
    checked = $bindable(false),
    label,
    note = "",
    option = false,
    disabled = false,
    onchange,
  }: {
    checked?: boolean;
    label: string;
    note?: string;
    option?: boolean;
    disabled?: boolean;
    onchange?: (checked: boolean) => void;
  } = $props();

  function toggle() {
    if (disabled) return;
    checked = !checked;
    onchange?.(checked);
  }
</script>

<button
  class="line"
  class:option
  role="checkbox"
  aria-checked={checked}
  {disabled}
  onclick={toggle}
>
  <Check state={checked ? 2 : 0} />
  <span class="label">{label}</span>
  {#if note}<span class="note">{option ? "· " : ""}{note}</span>{/if}
</button>

<style>
  .line {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    height: 22px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink);
    font-size: 13px;
    font-weight: 500;
  }
  .line:disabled { opacity: 0.5; }
  .note { color: var(--ink-dim); font-size: 12px; font-weight: 300; }
  .option { gap: 9px; font-weight: 300; }
  .option .note { color: var(--ink-faint); }
  .option:disabled { opacity: 1; color: var(--ink-faint); }
  .option:disabled :global(.box) { opacity: 0.5; }
</style>
