<!-- Free space (docs/design/source/settings-page, "Free space"): opens from the sidebar's
     Free space. Each drive Membrane saves to with what its torrents take, then the biggest
     torrents on disk. The numbers come from space.rs. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call } from "../view.svelte";
  import { IconButton, Icon } from "../lib/controls";
  import FolderIcon from "./settings/FolderIcon.svelte";

  let { onclose, onopen }: { onclose: () => void; onopen: (id: number) => void } = $props();

  type Drive = { name: string; size: string; free: string; membrane: number; other: number; low: boolean };
  type Big = { id: number; name: string; folder: string; size: string; share: number };
  const drives = $derived((view["space-drives"] ?? []) as Drive[]);
  const big = $derived((view["space-big"] ?? []) as Big[]);
  const pct = (x: number) => `${Math.min(1, Math.max(0, x)) * 100}%`;

  onMount(() => {
    call("space-opened", true);
    return () => call("space-opened", false);
  });
</script>

<div class="pop" role="dialog" aria-label="Disk space">
  <div class="ph"><Icon name="folder" size={16} />Disk space<small>where your torrents are saved</small></div>
  {#each drives as d}
    <div class="drv" class:low={d.low}>
      <span class="dn">{d.name}<small>{d.size}</small></span>
      <span class="fr"><b>{d.free}</b> free</span>
      <span class="db"><i class="mb" style:width={pct(d.membrane)}></i><i class="ot" style:width={pct(d.other)}></i></span>
    </div>
  {/each}
  <div class="key"><span><i class="mb"></i>Membrane's torrents</span><span><i class="ot"></i>Everything else</span></div>
  {#if view["space-note"]}
    <div class="warn"><Icon name="alert" size={15} />{view["space-note"]}</div>
  {/if}

  <div class="sub"><Icon name="sort" size={15} />Biggest torrents<small>size on disk</small></div>
  {#each big as b (b.id)}
    <div
      class="big"
      role="button"
      tabindex="0"
      onclick={() => onopen(b.id)}
      onkeydown={(e) => e.key === "Enter" && onopen(b.id)}
    >
      <FolderIcon />
      <span class="nm"><b>{b.name}</b><small>{b.folder}</small></span>
      <span class="sz">{b.size}</span>
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <span class="acts" onclick={(e) => e.stopPropagation()}>
        <IconButton icon="folder" label="Show in folder" onclick={() => call("space-folder", b.id)} />
        <IconButton
          icon="trash"
          label="Remove"
          onclick={() => {
            call("space-remove", b.id);
            onclose();
          }}
        />
      </span>
      <span class="ln"><i style:width={pct(b.share)}></i></span>
    </div>
  {:else}
    <p class="none">Nothing downloaded yet.</p>
  {/each}
  {#if big.length}
    <div class="pf">
      <button
        class="all"
        onclick={() => {
          call("space-show-all");
          onclose();
        }}><Icon name="sort" size={14} />Show all, biggest first</button
      >
    </div>
  {/if}
</div>

<style>
  .pf { display: flex; padding-top: 10px; }
  .all { display: inline-flex; align-items: center; gap: 6px; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .pop {
    position: fixed;
    left: 216px;
    bottom: 74px;
    z-index: 20;
    width: 420px;
    padding: 14px 16px 10px;
    border-radius: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 2px 6px #0000001a, 0 16px 40px #00000033;
  }
  .ph { display: flex; align-items: center; gap: 8px; margin-bottom: 4px; font-size: 14px; font-weight: 500; }
  .ph > :global(svg) { color: var(--ink-faint); }
  .ph small, .sub small { margin-left: auto; color: var(--ink-faint); font-size: 12px; font-weight: 400; }
  .drv { display: grid; grid-template-columns: 1fr auto; align-items: center; column-gap: 10px; row-gap: 6px; padding: 9px 0; border-bottom: 1px solid var(--line-soft); }
  .dn { font-weight: 500; }
  .dn small { margin-left: 6px; color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .fr { color: var(--ink-dim); font-size: 12.5px; }
  .fr b { color: var(--ink); font-weight: 500; }
  .db { display: flex; grid-column: 1 / 3; height: 6px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .db i { flex: none; height: 100%; }
  .mb { background: var(--accent); }
  .ot { background: var(--bar-paused); }
  .low .fr b { color: var(--warn); }
  .low .db .mb { background: var(--warn); }
  .key { display: flex; gap: 14px; padding: 8px 0 2px; color: var(--ink-faint); font-size: 12px; }
  .key i { display: inline-block; width: 9px; height: 9px; margin-right: 6px; border-radius: 2px; vertical-align: -1px; }
  .warn { display: flex; align-items: flex-start; gap: 8px; margin-top: 8px; padding: 8px 10px; border-radius: 8px; background: var(--peach-strong); color: var(--ink); font-size: 12.5px; }
  .warn > :global(svg) { flex: none; margin-top: 1px; color: var(--warn); }
  .sub { display: flex; align-items: center; gap: 8px; margin: 14px 0 4px; font-weight: 500; }
  .sub > :global(svg) { color: var(--ink-faint); }
  .big { position: relative; display: grid; grid-template-columns: 20px minmax(0, 1fr) auto; align-items: center; gap: 10px; height: 40px; margin: 0 -8px; padding: 0 8px; border-radius: 7px; cursor: default; }
  .big:hover { background: var(--surface-soft); }
  .nm { display: flex; flex-direction: column; min-width: 0; }
  .nm b, .nm small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .nm b { font-weight: 400; }
  .nm small { color: var(--ink-faint); font-size: 11.5px; }
  .sz { grid-column: 3; grid-row: 1; min-width: 56px; font-size: 12.5px; font-weight: 500; text-align: right; }
  .acts { display: none; grid-column: 3; grid-row: 1; gap: 2px; }
  .big:hover .sz { visibility: hidden; }
  .big:hover .acts { display: flex; }
  .ln { position: absolute; right: 8px; bottom: 2px; left: 38px; height: 2px; }
  .ln i { position: absolute; inset: 0 auto 0 0; border-radius: 1px; background: color-mix(in srgb, var(--accent) 35%, transparent); }
  .none { margin: 6px 0; color: var(--ink-faint); font-size: 12.5px; }
</style>
