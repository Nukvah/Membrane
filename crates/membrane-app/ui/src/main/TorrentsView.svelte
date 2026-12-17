<!-- The main area: a glass top bar (title, Sort, Search, Add), the torrent list scrolling
     under it, and a glass bottom bar for the selected torrent with pills that open its
     Files, Peers, Trackers and Info pages. -->
<script lang="ts">
  import { view, call } from "../view.svelte";
  import { CaptionButtons, Icon, Menu, PillButton, dragWindow } from "../lib/controls";
  import TorrentRow, { type Torrent } from "./TorrentRow.svelte";

  let { onpage }: { onpage: (page: "files" | "peers" | "trackers" | "info") => void } = $props();

  // Index shared with list.rs Column.
  const sorts = ["Name", "Size", "Progress", "Status", "Down", "Up", "Time", "Peers", "Ratio"];

  const torrents = $derived((view["torrents"] ?? []) as Torrent[]);
  // Unfinished first, then the finished ones under a quiet label, each in the list's order.
  const active = $derived(torrents.filter((t) => t.progress < 1));
  const finished = $derived(torrents.filter((t) => t.progress >= 1));
  const selected = $derived(torrents.filter((t) => t.selected));
  const one = $derived(selected.length === 1 ? selected[0] : undefined);

  let sortButton: HTMLButtonElement | undefined = $state();
  let sortOpen = $state(false);
  let search = $state(view["search"] ?? "");

  function press(t: Torrent, e: MouseEvent) {
    call("row-pressed", t.id, e.ctrlKey || e.metaKey, e.shiftKey);
  }
  // Space pauses the selected torrents, or resumes them when none is running. Not while typing
  // or on a focused button, where Space is that control's own key.
  function key(e: KeyboardEvent) {
    if (e.key !== " " || e.repeat || e.ctrlKey || e.metaKey || e.altKey || !selected.length) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, button, [contenteditable]")) return;
    e.preventDefault();
    if (view["can-pause"]) call("pause-selected");
    else if (view["can-resume"]) call("resume-selected");
  }
  function peersOf(t: Torrent & { peers?: string }) {
    return t.peers ? t.peers.split(" ")[0] : "";
  }
</script>

<svelte:window onkeydown={key} />

<section class="area">
  <header class="glass top" use:dragWindow>
    <h1>{view["list-title"] ?? ""}</h1>
    <span class="count">{view["torrent-count"] ?? 0}</span>
    <span class="grow"></span>
    <PillButton icon="sort" label="Sort" bind:el={sortButton} onclick={() => (sortOpen = !sortOpen)}>
      <span class="dim">Sort by</span> {sorts[view["sort-column"] ?? 2] ?? ""}
    </PillButton>
    <label class="search">
      <Icon name="search" size={15} />
      <input
        placeholder="Search"
        bind:value={search}
        oninput={() => call("search-edited", search)}
      />
    </label>
    <PillButton icon="plus" label="Add" accent onclick={() => call("open-add", false)} />
    <div class="captions"><CaptionButtons /></div>
  </header>

  <div class="list" role="listbox" aria-label="Torrents">
    {#each active as t (t.id)}
      <TorrentRow {t} onpress={(e) => press(t, e)} onopen={() => call("row-opened", t.id)} />
    {/each}
    {#if finished.length && active.length}<div class="label">Finished</div>{/if}
    {#each finished as t (t.id)}
      <TorrentRow {t} onpress={(e) => press(t, e)} onopen={() => call("row-opened", t.id)} />
    {/each}
    {#if !torrents.length}<p class="empty">{view["list-note"] || "No torrents here"}</p>{/if}
  </div>

  {#if selected.length}
    <footer class="glass bottom">
      <span class="who">
        {#if one}<span class="nm">{one.name}</span> <b>{one.percent}</b>
        {:else}<b>{selected.length} selected</b>{/if}
      </span>
      {#if one}
        <PillButton icon="file" label="Files" onclick={() => onpage("files")} />
        <PillButton icon="people" label="Peers" count={peersOf(one)} onclick={() => onpage("peers")} />
        <PillButton icon="globe" label="Trackers" onclick={() => onpage("trackers")} />
        <PillButton icon="info" label="Info" onclick={() => onpage("info")} />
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
</section>

{#if sortOpen && sortButton}
  <Menu
    anchor={sortButton}
    items={sorts.map((label, i) => ({ label, strong: i === (view["sort-column"] ?? 2) }))}
    onpick={(i) => {
      sortOpen = false;
      call("sort-pick", i);
    }}
    onclose={() => (sortOpen = false)}
  />
{/if}

<style>
  /* The list fills the area and scrolls under the two glass bars. */
  .area { position: relative; flex: 1; min-width: 0; }
  .list {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: var(--bar-height) 0 57px;
  }
  .list::-webkit-scrollbar-track { margin: var(--bar-height) 0 57px; }
  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .top {
    top: 0;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 24px;
    border-bottom: 1px solid var(--line);
  }
  .captions { position: absolute; top: 0; right: 0; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; white-space: nowrap; }
  .count { color: var(--ink-faint); }
  .grow { flex: 1; }
  .dim { color: var(--ink-dim); font-weight: 400; }
  .search {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    width: 220px;
    height: 34px;
    padding: 0 13px 0 11px;
    border-radius: 999px;
    background: var(--pill);
    color: var(--ink-faint);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    cursor: text;
  }
  .search input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); }
  .search input::placeholder { color: var(--ink-faint); }

  .bottom {
    bottom: 0;
    height: 56px;
    padding: 0 12px;
    border-top: 1px solid var(--line);
  }
  .who { display: flex; flex: 1; gap: 8px; min-width: 0; padding: 0 12px; font-size: 13px; }
  .who .nm { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .who b { font-weight: 600; white-space: nowrap; }
  .gap { width: 8px; }

  .label {
    display: flex;
    align-items: flex-end;
    height: 38px;
    padding: 0 24px 8px;
    color: var(--ink-faint);
    font-size: 12px;
  }
  .empty { margin: 80px 0; color: var(--ink-faint); text-align: center; }
</style>
