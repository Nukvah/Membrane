<!-- Small capitals with an icon (the limit boxes in Torrent options). -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { IconName } from "../icons";
  let {
    text,
    icon,
    tint = "var(--ink-dim)",
    ink = "var(--tile-title)",
  }: { text: string; icon?: IconName; tint?: string; ink?: string } = $props();
</script>

<div class="title">
  {#if icon}<span style:color={tint}><Icon name={icon} size={15} /></span>{/if}
  <span class="text" style:color={ink}>{text}</span>
</div>

<style>
  .title { display: flex; align-items: center; gap: 9px; height: 24px; }
  .text { font-size: 11px; font-weight: 600; letter-spacing: 0.9px; }
</style>
