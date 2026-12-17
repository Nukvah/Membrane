<!-- Blue switch, 36 × 20. -->
<script lang="ts">
  let {
    on = $bindable(false),
    label,
    disabled = false,
    onchange,
  }: { on?: boolean; label: string; disabled?: boolean; onchange?: (on: boolean) => void } = $props();
</script>

<button
  class="switch"
  class:on
  role="switch"
  aria-checked={on}
  aria-label={label}
  {disabled}
  onclick={() => {
    on = !on;
    onchange?.(on);
  }}><span class="knob"></span></button>

<style>
  .switch {
    position: relative;
    flex: none;
    width: 36px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 10px;
    background: var(--toggle-off);
    transition: background-color var(--fast);
  }
  .switch:disabled { opacity: 0.45; }
  .on { background: var(--accent); }
  .knob {
    position: absolute;
    top: 2px;
    left: 2px;
    width: 16px;
    height: 16px;
    border-radius: 8px;
    background: #FFFFFF;
    box-shadow: 0 0 2px #00000030;
    transition: transform var(--fast);
  }
  .on .knob { transform: translateX(16px); }
</style>
