<!-- The torrent list's right-click menu: what the torrent is (name, a progress ring in its
     bar colour, what it is doing) and its four pages as tiles, then the actions in groups,
     each with its icon: start or stop, Open folder; Torrent settings, Pieces in order; Move
     to (a submenu of the favourite folders), Rename; Check files again, Ask trackers for
     peers; Copy magnet link, Save .torrent file; Remove last, in red. Several selected: a
     count instead, and the actions say how many they touch. -->
<script lang="ts" module>
  export type MenuFolder = { path: string; label: string; detail: string; free: string; favorite: boolean; here: boolean };
  export type TorrentMenuInfo = {
    count: number;
    size: string;
    "in-order": number;
    settings: string;
    trackers: number;
    folders: MenuFolder[];
    remote: boolean;
  };
</script>

<script lang="ts">
  import { view, call } from "../../view.svelte";
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import ContextMenu from "./ContextMenu.svelte";

  type Row = {
    id: number; name: string; size: string; progress: number; percent: string; status: number;
    tone: number; eta: string; peers: string; error: string; selected: boolean;
  };

  let {
    at,
    info,
    onpage,
    onclose,
  }: {
    at: { x: number; y: number };
    info: TorrentMenuInfo;
    onpage: (page: "files" | "peers" | "trackers" | "info") => void;
    onclose: () => void;
  } = $props();

  const rows = $derived(((view["torrents"] ?? []) as Row[]).filter((t) => t.selected));
  const one = $derived(rows.length === 1 ? rows[0] : undefined);
  // main.rs status_code: 0 queued, 1 downloading, 2 seeding, 3 paused, 4 stalled, 5 error,
  // 6 checking, 7 getting the file list. row_tone 5 is an error, 6 finished and stopped.
  const runs = (t: Row) => [1, 2, 4, 6, 7].includes(t.status) && t.tone !== 5;
  const running = $derived(rows.filter(runs).length);
  const stopped = $derived(rows.length - running);
  const local = $derived(!info.remote);

  let subOpen = $state(false);
  let moveItem: HTMLButtonElement | undefined = $state();
  let moveRect: DOMRect | undefined = $state();
  let menu: ContextMenu | undefined = $state();

  function openSub() {
    if (!moveItem) return;
    moveRect = moveItem.getBoundingClientRect();
    subOpen = true;
  }

  function act(name: string, ...args: unknown[]) {
    onclose();
    call(name, ...args);
  }

  async function copyMagnets() {
    onclose();
    const text = (await call("magnet-links")) as string;
    if (text) await navigator.clipboard?.writeText(text);
  }

  function statusLine(t: Row): string {
    if (t.tone === 5) return t.error || "Error";
    switch (t.status) {
      case 0: return `Queued · ${t.size}`;
      case 1: return [`Downloading · ${t.percent}`, t.eta && t.eta !== "∞" ? `${t.eta} left` : ""].filter(Boolean).join(" · ");
      case 2: return `Seeding · ${t.size}`;
      case 3: return t.tone === 6 ? `Completed · ${t.size}` : `Paused at ${t.percent} · ${t.size}`;
      case 4: return `Stuck at ${t.percent} · no one is sending`;
      case 6: return `Checking files · ${t.percent}`;
      case 7: return "Getting the file list";
    }
    return t.size;
  }
  const ringColour = (t: Row) =>
    ["var(--bar-down)", "var(--bar-done)", "var(--bar-paused)", "var(--bar-paused)", "var(--bar-stuck)", "var(--bar-stuck)", "var(--bar-done)"][t.tone] ?? "var(--bar-paused)";

  type Start = { icon: IconName; label: string; hint?: string; key?: string; lead?: boolean; action: string };
  const starts = $derived.by((): Start[] => {
    if (one) {
      if (one.tone === 5) return [{ icon: "play", label: "Resume", key: "Space", action: "resume-selected" }];
      if (one.status === 0)
        return [
          { icon: "play", label: "Start now", hint: "skips the queue", lead: true, action: "resume-selected" },
          { icon: "pause", label: "Pause", key: "Space", action: "pause-selected" },
        ];
      if (one.status === 3)
        return [{ icon: "play", label: one.tone === 6 ? "Seed again" : "Resume", key: "Space", lead: true, action: "resume-selected" }];
      return [{ icon: "pause", label: "Pause", hint: one.status === 2 ? "stops seeding" : "", key: "Space", action: "pause-selected" }];
    }
    const out: Start[] = [];
    if (running) out.push({ icon: "pause", label: `Pause ${running}`, key: "Space", action: "pause-selected" });
    if (stopped) out.push({ icon: "play", label: `Resume ${stopped}`, key: running ? "" : "Space", lead: !running, action: "resume-selected" });
    return out;
  });

  const peers = $derived(one?.peers ? one.peers.split(" ")[0] : "");
  const ring = 2 * Math.PI * 12;
</script>

<ContextMenu bind:this={menu} {at} {onclose}>
  {#if one}
    <div class="hd">
      <svg class="ring" viewBox="0 0 30 30" width="30" height="30" aria-hidden="true">
        <circle cx="15" cy="15" r="12" class="track" />
        <circle cx="15" cy="15" r="12" stroke={ringColour(one)} stroke-linecap="round"
          stroke-dasharray="{ring * Math.min(1, one.progress)} {ring}" transform="rotate(-90 15 15)" />
      </svg>
      <div class="tl">
        <div class="t">{one.name}</div>
        <div class="s" class:bad={one.tone === 4 || one.tone === 5}>{statusLine(one)}</div>
      </div>
    </div>
    <div class="pages">
      <button data-mi disabled={one.status === 7} onclick={() => { onclose(); onpage("files"); }}><Icon name="file" size={16} /><span>Files</span></button>
      <button data-mi onclick={() => { onclose(); onpage("peers"); }}><Icon name="people" size={16} /><span>Peers{#if peers} <span class="c">{peers}</span>{/if}</span></button>
      <button data-mi onclick={() => { onclose(); onpage("trackers"); }}><Icon name="globe" size={16} /><span>Trackers{#if info.trackers} <span class="c">{info.trackers}</span>{/if}</span></button>
      <button data-mi onclick={() => { onclose(); onpage("info"); }}><Icon name="info" size={16} /><span>Info</span></button>
    </div>
    <hr />
  {:else}
    <div class="hd">
      <span class="tile blue">{rows.length}</span>
      <div class="tl">
        <div class="t">{rows.length} torrents</div>
        <div class="s">{[running ? `${running} running` : "", stopped ? `${stopped} stopped` : ""].filter(Boolean).join(", ")} · {info.size}</div>
      </div>
    </div>
    <hr />
  {/if}

  {#each starts as s}
    <button class="mi" class:lead={s.lead} data-mi onclick={() => act(s.action)}>
      <Icon name={s.icon} size={16} /><span class="lb">{s.label}</span>
      {#if s.hint}<span class="h">{s.hint}</span>{/if}
      {#if s.key}<span class="kbd">{s.key}</span>{/if}
    </button>
  {/each}
  {#if one && local}
    <button class="mi" data-mi onclick={() => act("open-folder-selected")}>
      <Icon name="folder" size={16} /><span class="lb">Open folder</span><span class="h">double-click</span>
    </button>
  {/if}

  {#if local}
    {#if one || info["in-order"] >= 0}<hr />{/if}
    {#if one}
      <button class="mi" data-mi onclick={() => act("options-selected")}>
        <Icon name="gear" size={16} /><span class="lb">Torrent settings…</span>
        {#if info.settings}<span class="h set">{info.settings}</span>{/if}
      </button>
    {/if}
    {#if info["in-order"] >= 0}
      <button class="mi" data-mi onclick={() => act("sequential-selected", info["in-order"] !== 1)}>
        <Icon name="sort" size={16} /><span class="lb">Pieces in order</span>
        <span class="sw" class:on={info["in-order"] === 1} class:mixed={info["in-order"] === 2}></span>
      </button>
    {/if}
    <hr />
    <button class="mi" class:open={subOpen} data-mi data-sub bind:this={moveItem}
      onmouseenter={openSub} onclick={openSub}>
      <Icon name="arrow-right-long" size={16} /><span class="lb">Move to</span>
      <span class="chev"><Icon name="chevron-right" size={14} /></span>
    </button>
    {#if one}
      <button class="mi" data-mi onmouseenter={() => (subOpen = false)} onclick={() => act("rename-selected")}>
        <Icon name="edit" size={16} /><span class="lb">Rename…</span><span class="kbd">F2</span>
      </button>
    {/if}
    <hr />
    <button class="mi" data-mi disabled={!view["can-recheck"]} onmouseenter={() => (subOpen = false)} onclick={() => act("recheck-selected")}>
      <Icon name="shield" size={16} /><span class="lb">Check files again</span>
      {#if one?.tone === 5}<span class="h">once they are back</span>{/if}
    </button>
    <button class="mi" data-mi disabled={!view["can-reannounce"]} onclick={() => act("reannounce-selected")}>
      <Icon name="refresh" size={16} /><span class="lb">Ask trackers for peers</span>
      {#if !view["can-reannounce"]}<span class="h">while running</span>{/if}
    </button>
    <hr />
    <button class="mi" data-mi onclick={copyMagnets}>
      <Icon name="link" size={16} /><span class="lb">{one ? "Copy magnet link" : `Copy ${rows.length} magnet links`}</span>
      <span class="kbd">Ctrl C</span>
    </button>
    {#if one}
      <button class="mi" data-mi disabled={one.status === 7} onclick={() => act("export-selected")}>
        <Icon name="download" size={16} /><span class="lb">Save .torrent file…</span>
        {#if one.status === 7}<span class="h">no file list yet</span>{/if}
      </button>
    {/if}
  {/if}
  <hr />
  <button class="mi danger" data-mi onmouseenter={() => (subOpen = false)} onclick={() => act("remove-selected")}>
    <Icon name="trash" size={16} /><span class="lb">{one ? "Remove…" : `Remove ${rows.length} torrents…`}</span>
    <span class="kbd">Del</span>
  </button>
</ContextMenu>

{#if subOpen && moveRect}
  <ContextMenu beside={moveRect} width={296} sub {onclose} onleft={() => { subOpen = false; moveItem?.focus(); }}>
    {#each info.folders as f}
      <button class="mi" class:here={f.here} data-mi onclick={() => act("move-to", f.path)}>
        {#if f.favorite}<span class="fav"><Icon name="heart" size={16} /></span>{:else}<Icon name="folder" size={16} />{/if}
        <span class="lb">{f.label}<small>{f.detail}</small></span>
        {#if f.here}<span class="ck"><Icon name="check" size={16} /></span>{:else if f.free}<span class="h">{f.free}</span>{/if}
      </button>
    {/each}
    {#if info.folders.length}<hr />{/if}
    <button class="mi" data-mi onclick={() => act("move-selected")}>
      <Icon name="folder" size={16} /><span class="lb">Other folder…</span>
    </button>
    <div class="note">
      <Icon name="info" size={14} />
      <span>Moves the files there; {rows.length > 1 ? "they keep" : "it keeps"} going from the new place.</span>
    </div>
  </ContextMenu>
{/if}

<style>
  .ring { flex: none; }
  .ring circle { fill: none; stroke-width: 3.2; }
  .ring .track { stroke: var(--bar-track); }
  .pages { display: grid; grid-template-columns: repeat(4, 1fr); gap: 4px; padding: 2px 2px 4px; }
  .pages button {
    display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 8px 0 7px;
    border: 0; border-radius: 8px; outline: none; background: var(--field);
    color: var(--ink); font-size: 12px; font-weight: 400;
  }
  .pages button :global(svg) { color: var(--ink-dim); }
  .pages button:hover, .pages button:focus-visible { background: var(--row-icon-selected); }
  .pages button:hover :global(svg), .pages button:focus-visible :global(svg) { color: var(--accent); }
  .pages button:disabled { opacity: 0.4; }
  .pages .c { color: var(--ink-faint); margin-left: 3px; }
</style>
