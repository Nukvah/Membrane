<!-- Small rounded label ("Open", "Default", "Not available"). -->
<script lang="ts">
  import type { Snippet } from "svelte";
  let {
    ink = "var(--ink-dim)",
    fill = "var(--field)",
    children,
  }: { ink?: string; fill?: string; children: Snippet } = $props();
</script>

<span class="pill" style:color={ink} style:background={fill}>{@render children()}</span>

<style>
  .pill {
    display: inline-flex;
    align-items: center;
    height: 22px;
    padding: 0 9px;
    border-radius: 11px;
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
  }
</style>
