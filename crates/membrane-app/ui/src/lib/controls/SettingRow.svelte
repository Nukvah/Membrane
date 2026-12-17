<!-- "Label / grey hint" on the left, controls on the right, a hairline below unless last.
     `inset` pads the row inside a group whose hairlines run edge to edge. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  let {
    label,
    hint = "",
    last = false,
    inset = 0,
    children,
  }: { label: string; hint?: string; last?: boolean; inset?: number; children?: Snippet } = $props();
</script>

<div class="row" class:last style:padding-inline="{inset}px">
  <div class="text">
    <div class="label">{label}</div>
    {#if hint}<div class="hint">{hint}</div>{/if}
  </div>
  <div class="controls">{@render children?.()}</div>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    gap: 16px;
    min-height: 56px;
    padding-block: 11px;
    border-bottom: 1px solid var(--line);
  }
  .last { border-bottom: 0; }
  .text { flex: 1; display: flex; flex-direction: column; gap: 2px; }
  .label { color: var(--ink); font-size: 13.5px; font-weight: 500; }
  .hint { color: var(--ink-dim); font-size: 12.5px; }
  .controls { display: flex; align-items: center; justify-content: flex-end; gap: 10px; }
</style>
