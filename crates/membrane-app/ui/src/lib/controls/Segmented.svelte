<!-- Grey track, the chosen option white. -->
<script lang="ts">
  let {
    options,
    current = $bindable(0),
    label = "",
    onchange,
  }: { options: string[]; current?: number; label?: string; onchange?: (i: number) => void } = $props();
</script>

<div class="track" role="radiogroup" aria-label={label}>
  {#each options as o, i}
    <button
      role="radio"
      aria-checked={i === current}
      class:on={i === current}
      onclick={() => {
        current = i;
        onchange?.(i);
      }}>{o}</button>
  {/each}
</div>

<style>
  .track {
    display: inline-flex;
    height: 32px;
    padding: 2px;
    border-radius: 8px;
    background: var(--field);
  }
  button {
    padding: 0 12px;
    border: 1px solid transparent;
    border-radius: 6px;
    background: transparent;
    color: var(--ink-dim);
    font-size: 12.5px;
    font-weight: 300;
  }
  .on {
    border-color: var(--line);
    background: var(--surface);
    color: var(--ink);
    font-weight: 500;
    box-shadow: 0 0 2px color-mix(in srgb, var(--shadow) 20%, transparent);
  }
</style>
