<!-- A grey note at a group's foot. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  let { children }: { children: Snippet } = $props();
</script>

<p class="note">{@render children()}</p>

<style>
  .note { margin: 0; padding: 10px 18px 12px; color: var(--ink-dim); font-size: 12px; }
</style>
