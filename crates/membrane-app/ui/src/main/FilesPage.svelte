<!-- The Files page: replaces the list for one torrent. Back, "Files" over the torrent's
     name, search and Short names, then the tree: checkbox, name (wraps, never cut), size,
     bar, percentage and priority. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, Menu, PillButton, dragWindow } from "../lib/controls";

  let { title, onback }: { title: string; onback: () => void } = $props();

  type Line = {
    depth: number;
    shown: string;
    tail: string;
    folder: boolean;
    expanded: boolean;
    checked: number;
    size: string;
    percent: string;
    progress: number;
    priority: number;
    complete: boolean;
  };

  // detail_view.rs tree_item: 0 high, 1 normal, 2 skip, 3 mixed (a folder).
  const priorities = ["High", "Normal", "Skip"];

  const lines = $derived((view["DetailData.files"] ?? []) as Line[]);
  const short = $derived(!!view["DetailData.short-names"]);
  let query = $state("");
  let menu: { line: number; anchor: HTMLElement } | undefined = $state();

  function toggleShort() {
    set("DetailData.short-names", !short);
    call("DetailData.short-names-changed", !short);
  }
</script>

<section class="page">
  <header class="top" use:dragWindow>
    <PillButton icon="chevron-left" label="Back" onclick={onback} />
    <div class="title">
      <h1>Files</h1>
      <span>{title}</span>
    </div>
    <span class="grow"></span>
    <div class="captions"><CaptionButtons /></div>
  </header>

  <div class="tools">
    <label class="search">
      <Icon name="search" size={15} />
      <input
        placeholder="Search files"
        bind:value={query}
        oninput={() => call("DetailData.file-search", query)}
      />
    </label>
    <button class="chip" class:on={short} onclick={toggleShort}>Short names</button>
    <span class="grow"></span>
    <span class="head">{view["DetailData.file-matches"] || view["DetailData.file-head"] || ""}</span>
  </div>

  <div class="cols"><span>Name</span><span>Size</span><span>Progress</span><span>Priority</span></div>

  <div class="tree">
    {#each lines as l, i (i)}
      <div class="line" class:skip={l.priority === 2} class:folder={l.folder}>
        <span class="name" style:padding-left="{l.depth * 24}px">
          {#if l.folder}
            <button class="chev" class:open={l.expanded} aria-label={l.expanded ? "Collapse" : "Expand"}
              onclick={() => call("DetailData.file-expand", i)}><Icon name="chevron-right" size={14} /></button>
          {:else}<span class="chev"></span>{/if}
          <button class="box" class:on={l.checked === 1} class:some={l.checked === 2}
            aria-label="Download this" onclick={() => call("DetailData.file-toggle", i)}>
            {#if l.checked === 1}<Icon name="check" size={12} weight={2.6} />{:else if l.checked === 2}<Icon name="dash" size={12} weight={2.6} />{/if}
          </button>
          <span class="text">{short && l.tail ? "…" + l.tail : l.shown}</span>
        </span>
        <span class="size">{l.size}</span>
        <span class="prog">
          <span class="bar"><i class:done={l.complete} style:width="{Math.min(1, l.progress) * 100}%"></i></span>
          <span class="pct">{l.percent}</span>
        </span>
        <span class="pri">
          {#if l.priority < 3}
            <button class:high={l.priority === 0}
              onclick={(e) => (menu = { line: i, anchor: e.currentTarget as HTMLElement })}>
              {priorities[l.priority]} <Icon name="chevron-down" size={12} />
            </button>
          {/if}
        </span>
      </div>
    {/each}
  </div>
</section>

{#if menu}
  <Menu
    anchor={menu.anchor}
    items={priorities.map((label, p) => ({ label, strong: lines[menu!.line]?.priority === p }))}
    onpick={(p) => {
      call("DetailData.file-priority", menu!.line, p);
      menu = undefined;
    }}
    onclose={() => (menu = undefined)}
  />
{/if}

<style>
  .page { display: flex; flex: 1; flex-direction: column; min-width: 0; }
  .top {
    position: relative;
    display: flex;
    flex: none;
    align-items: center;
    gap: 12px;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 14px;
    border-bottom: 1px solid var(--line);
    background: var(--glass);
  }
  .captions { position: absolute; top: 0; right: 0; }
  .title { display: flex; flex-direction: column; min-width: 0; line-height: 1.25; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }

  .tools { display: flex; flex: none; align-items: center; gap: 8px; padding: 12px 26px 8px; }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 240px;
    height: 30px;
    padding: 0 10px;
    border-radius: 8px;
    background: var(--field);
    color: var(--ink-faint);
  }
  .search input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); }
  .chip {
    height: 30px;
    padding: 0 11px;
    border: 0;
    border-radius: 7px;
    background: var(--field);
    color: var(--ink-dim);
    font-size: 12.5px;
  }
  .chip.on { background: var(--row-selected); color: var(--accent); font-weight: 500; }
  .head { color: var(--ink-faint); font-size: 12.5px; }

  .cols, .line {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 70px 150px 78px;
    gap: 18px;
    align-items: center;
    padding: 0 26px;
  }
  .cols { flex: none; height: 32px; border-bottom: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; }
  .cols span:not(:first-child), .line > span:not(:first-child) { text-align: right; }
  .tree { flex: 1; overflow-y: auto; }
  .line { min-height: 44px; padding-top: 8px; padding-bottom: 8px; border-bottom: 1px solid var(--line-soft); }
  .line:hover { background: var(--surface-soft); }
  .name { display: flex; align-items: flex-start; gap: 8px; line-height: 1.4; }
  .text { overflow-wrap: anywhere; font-weight: 400; user-select: text; }
  .folder .text { font-weight: 500; }
  .skip .text { color: var(--ink-faint); }
  .chev {
    display: grid;
    flex: none;
    place-items: center;
    width: 16px;
    height: 18px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    transition: transform var(--fast);
  }
  .chev.open { transform: rotate(90deg); color: var(--ink); }
  .box {
    display: grid;
    flex: none;
    place-items: center;
    width: 16px;
    height: 16px;
    margin-top: 1px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    box-shadow: inset 0 0 0 1.5px var(--box-line);
    background: none;
    color: var(--on-accent);
  }
  .box.on, .box.some { background: var(--accent); box-shadow: none; }
  .size { color: var(--ink-faint); font-size: 12.5px; }
  .prog { display: flex; align-items: center; gap: 8px; }
  .bar { position: relative; flex: 1; height: 4px; overflow: hidden; border-radius: 2px; background: var(--bar-track); }
  .bar i { position: absolute; inset: 0 auto 0 0; border-radius: 2px; background: var(--bar-down); }
  .bar i.done { background: var(--bar-done); }
  .pct { width: 32px; color: var(--ink-dim); font-size: 12.5px; text-align: right; }
  .pri button {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 2px 0;
    border: 0;
    background: none;
    color: var(--ink-dim);
    font-size: 12.5px;
  }
  .pri button.high { color: var(--warn); }
</style>
