<!-- A torrent's BitTorrent version as a small rounded square, like a version tag: "v1" in
     grey, "v2" in the accent (clients without v2 can't use it), a hybrid as one tag split
     "v1 | v2" with the v2 half tinted. Nothing for an unknown version. Used by the Add torrent
     window and the Info page, beside their titles. -->
<script lang="ts">
  let { version }: { version: string } = $props();
</script>

{#if version === "hybrid"}
  <span class="ver both" title="Hybrid: BitTorrent v1 and v2 in one, every client can use it"><b>v1</b><b>v2</b></span>
{:else if version === "v2"}
  <span class="ver v2" title="BitTorrent v2 only: clients without v2 can't use it">v2</span>
{:else if version === "v1"}
  <span class="ver" title="BitTorrent v1">v1</span>
{/if}

<style>
  .ver {
    display: inline-flex;
    flex: none;
    overflow: hidden;
    border: 1px solid var(--line);
    border-radius: 5px;
    color: var(--ink-dim);
    font-size: 11px;
    font-weight: 500;
    line-height: 16px;
    letter-spacing: 0.2px;
  }
  .ver:not(.both) { padding: 0 6px; }
  .ver.v2 { border-color: color-mix(in srgb, var(--accent) 45%, transparent); color: var(--accent); }
  .both b { padding: 0 6px; font-weight: 500; }
  .both b + b {
    border-left: 1px solid color-mix(in srgb, var(--accent) 45%, transparent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
    color: var(--accent);
  }
</style>
