<!-- The torrent bar: the selected torrent's name and progress, pills for its Files, Peers,
     Trackers and Info pages, then Resume or Pause, Open folder and Remove. The list shows it
     over its rows while something is selected; the four pages keep it at their foot, with the
     page that is showing marked, so one click moves between them; clicking the marked pill
     again goes back to the list. -->
<script lang="ts" module>
  export type TorrentPage = "files" | "peers" | "trackers" | "info";
</script>

<script lang="ts">
  import { view, call } from "../view.svelte";
  import { PillButton } from "../lib/controls";
  import type { Torrent } from "./TorrentRow.svelte";

  let {
    current,
    over = false,
    onpage,
  }: {
    /** The page showing, marked on its pill; none on the list. */
    current?: TorrentPage;
    /** Glass over the list's rows, rather than a bar of its own under a page. */
    over?: boolean;
    onpage: (page: TorrentPage) => void;
  } = $props();

  const selected = $derived(((view["torrents"] ?? []) as Torrent[]).filter((t) => t.selected));
  const one = $derived(selected.length === 1 ? selected[0] : undefined);

  function peersOf(t: Torrent & { peers?: string }) {
    return t.peers ? t.peers.split(" ")[0] : "";
  }
</script>

{#if selected.length}
  <footer class="glass bar" class:over>
    <span class="who">
      {#if one}<span class="nm">{one.name}</span> <b>{one.percent}</b>
      {:else}<b>{selected.length} selected</b>{/if}
    </span>
    {#if one}
      <PillButton icon="file" label="Files" on={current === "files"} onclick={() => onpage("files")} />
      <PillButton icon="people" label="Peers" count={peersOf(one)} on={current === "peers"} onclick={() => onpage("peers")} />
      <PillButton icon="globe" label="Trackers" on={current === "trackers"} onclick={() => onpage("trackers")} />
      <PillButton icon="info" label="Info" on={current === "info"} onclick={() => onpage("info")} />
      <span class="gap"></span>
    {/if}
    {#if view["can-resume"]}
      <PillButton round icon="play" label="Resume" onclick={() => call("resume-selected")} />
    {/if}
    {#if view["can-pause"]}
      <PillButton round icon="pause" label="Pause" onclick={() => call("pause-selected")} />
    {/if}
    <PillButton round icon="folder" label="Open folder" onclick={() => call("open-folder-selected")} />
    <PillButton round icon="trash" label="Remove" disabled={!view["can-remove"]} onclick={() => call("remove-selected")} />
  </footer>
{/if}

<style>
  .bar {
    position: relative;
    z-index: 7;
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    height: 56px;
    padding: 0 12px;
    border-top: 1px solid var(--line);
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .over { position: absolute; right: 0; bottom: 0; left: 0; z-index: 5; }
  .who { display: flex; flex: 1; gap: 8px; min-width: 0; padding: 0 12px; font-size: 13px; }
  .who .nm { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who b { font-weight: 600; white-space: nowrap; }
  .gap { width: 8px; }
</style>
