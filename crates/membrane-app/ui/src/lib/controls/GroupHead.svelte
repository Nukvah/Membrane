<!-- A group's title and hint; a switch or anything else goes on the right. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  let {
    title,
    hint = "",
    hintInk = "var(--ink-dim)",
    line = true,
    children,
  }: { title: string; hint?: string; hintInk?: string; line?: boolean; children?: Snippet } = $props();
</script>

<div class="head" class:line>
  <div class="text">
    <div class="title">{title}</div>
    {#if hint}<div class="hint" style:color={hintInk}>{hint}</div>{/if}
  </div>
  <div class="controls">{@render children?.()}</div>
</div>

<style>
  .head { display: flex; align-items: center; gap: 16px; padding: 14px 18px; }
  .line { border-bottom: 1px solid var(--line); }
  .text { flex: 1; display: flex; flex-direction: column; gap: 2px; }
  .title { color: var(--ink); font-size: 14px; font-weight: 600; }
  .hint { font-size: 12.5px; }
  .controls { display: flex; align-items: center; justify-content: flex-end; }
</style>
