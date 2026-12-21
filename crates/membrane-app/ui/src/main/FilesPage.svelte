<!-- The Files page: replaces the list for one torrent, a dense tree under the same glass
     bars as the list. A summary line, then columns Name, Size, Done, Priority; 36 px rows
     with chevron, checkbox, the system icon for the file type, name, size, percentage and
     priority. Progress is a 2 px line along the bottom of a row; a skipped file has none.
     The bottom bar shows for a selection: its name and size, Open and Show in folder.

     A torrent can hold tens of thousands of files, so only the rows on screen (and a few
     around them) are asked for and drawn; the list keeps its full height. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call } from "../view.svelte";
  import { CaptionButtons, FileIcon, Icon, Menu, PillButton, dragWindow } from "../lib/controls";
  import Completion from "./Completion.svelte";
  import FileMenu, { type FileMenuInfo } from "./menus/FileMenu.svelte";

  let { title, onback }: { title: string; onback: () => void } = $props();

  type Line = {
    depth: number;
    name: string;
    folder: boolean;
    expanded: boolean;
    checked: number;
    size: string;
    percent: string;
    progress: number;
    priority: number;
    complete: boolean;
    selected: boolean;
    icon: string;
    "has-icon": boolean;
    /** BEP 38: the torrent this file was taken from when it was added (checked before use). */
    from?: string;
  };

  // detail_view.rs tree_item: 0 high, 1 normal, 2 skip, 3 mixed (a folder), 4 max.
  const priorities = ["High", "Normal", "Skip", "Mixed", "Max"];
  // The Priority dropdown, strongest first, with what each sends.
  const dropdown = [
    { label: "Max", icon: "bolt", p: 4 },
    { label: "High", icon: "arrow-up-long", p: 0 },
    { label: "Normal", icon: "dash", p: 1 },
    { label: "Skip", icon: "close", p: 2 },
  ] as const;
  // Sort keys as tree.rs FileSort numbers them.
  const columns: { label: string; key: number }[] = [
    { label: "Name", key: 0 },
    { label: "Size", key: 1 },
    { label: "Done", key: 2 },
    { label: "Priority", key: 3 },
  ];

  const lines = $derived((view["DetailData.files"] ?? []) as Line[]);
  // Where `lines` start among all of them, and how many there are (detail_view.rs files_window).
  const from = $derived((view["DetailData.files-from"] ?? 0) as number);
  const total = $derived((view["DetailData.files-total"] ?? lines.length) as number);
  const picked = $derived((view["DetailData.files-picked"] ?? 0) as number);
  const chosen = $derived(picked === 1 ? lines.find((l) => l.selected) : undefined);
  const sortKey = $derived((view["DetailData.file-sort"] ?? 0) as number);
  const desc = $derived(!!view["DetailData.file-desc"]);
  let query = $state(view["DetailData.file-query"] ?? "");

  /** Rows are 36 px; this many more above and below the screen are kept ready. */
  const ROW = 36;
  const MORE = 40;
  let scroller: HTMLDivElement | undefined = $state();
  let rows: HTMLDivElement | undefined = $state();
  let scrollTop = $state(0);
  let viewH = $state(0);
  let asked = "";
  $effect(() => {
    void total;
    const top = rows?.offsetTop ?? 0;
    const first = Math.max(0, Math.floor((scrollTop - top) / ROW) - MORE);
    const span = Math.ceil(viewH / ROW) + 2 * MORE;
    const key = `${first} ${span}`;
    if (key !== asked) {
      asked = key;
      call("DetailData.files-window", first, span);
    }
  });
  onMount(() => () => {
    // A search still waiting for a pause in typing would filter the page's next visit.
    clearTimeout(typing);
    // The next visit starts from the top again.
    call("DetailData.files-window", 0, 100);
  });

  // A search per key would redo a big tree on every letter: wait for a pause in typing.
  let typing = 0;
  function searchSoon() {
    clearTimeout(typing);
    typing = setTimeout(() => {
      if (scroller) scroller.scrollTop = 0;
      call("DetailData.file-search", query);
    }, 140);
  }
  let menu: { line: number; anchor: HTMLElement } | undefined = $state();

  // The right-click menu: the line joins the selection (or becomes it), then the menu
  // opens at the pointer with what the app says of the picked lines.
  let ctx: { at: { x: number; y: number }; line: number; info: FileMenuInfo } | undefined = $state();
  async function openCtx(i: number, e: MouseEvent) {
    e.preventDefault();
    const at = { x: e.clientX + 2, y: e.clientY + 2 };
    const info = (await call("DetailData.file-menu-info", i)) as FileMenuInfo | null;
    if (info && info.lines) ctx = { at, line: i, info };
  }
  const ctxLine = $derived(ctx ? lines[ctx.line - from] : undefined);
  async function copyPaths() {
    const text = (await call("DetailData.file-paths")) as string;
    if (text) await navigator.clipboard?.writeText(text);
  }
  // Enter opens the one picked file, F2 renames it, Ctrl+C copies the paths. Not while typing.
  function keys(e: KeyboardEvent) {
    if (!picked || ctx || menu || e.altKey) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, button, [contenteditable]")) return;
    if (view["prompt-open"]) return;
    const single = !!view["DetailData.file-single"];
    if (e.key === "Enter" && single) {
      e.preventDefault();
      call("DetailData.files-open");
    } else if (e.key === "F2" && single) {
      e.preventDefault();
      call("DetailData.files-rename");
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && !window.getSelection()?.toString()) {
      e.preventDefault();
      copyPaths();
    }
  }

  function sortBy(key: number) {
    if (key === sortKey) call("DetailData.file-sort-order", !desc);
    else call("DetailData.file-sort-pick", key);
  }

  /** Blue while it downloads, green once done; nothing for a skipped file. */
  function lineClass(l: Line) {
    if (l.priority === 2) return "skip";
    if (l.complete) return "done";
    return l.progress > 0 ? "going" : "";
  }
</script>

<section class="page">
  <div class="scroll" class:picked={picked > 0} bind:this={scroller} bind:clientHeight={viewH}
    onscroll={() => (scrollTop = scroller!.scrollTop)}>
    <div class="sum">
      <b>{view["DetailData.file-head"] ?? ""}</b>
      <span class="note">{view["DetailData.file-matches"] || view["DetailData.file-note"] || ""}</span>
    </div>

    <div class="head grid">
      {#each columns as c (c.key)}
        <button class:on={c.key === sortKey && c.key !== 0} onclick={() => sortBy(c.key)}>
          {c.label}
          {#if c.key === sortKey && c.key !== 0}<Icon name={desc ? "chevron-down" : "chevron-up"} size={11} />{/if}
        </button>
      {/each}
    </div>

    <div class="rows" bind:this={rows} style:height="{total * ROW}px">
    <div class="shown" style:top="{from * ROW}px">
    {#each lines as l, k (from + k)}
      {@const i = from + k}
      {@const cls = lineClass(l)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div
        class="row grid {cls}"
        class:folder={l.folder}
        class:sel={l.selected}
        class:ctx={ctx?.line === i && ctx.info.lines === 1}
        class:maxing={l.priority === 4}
        role="row"
        tabindex="-1"
        onclick={(e) => call("DetailData.file-pressed", i, e.ctrlKey || e.metaKey, e.shiftKey)}
        ondblclick={() => (l.folder ? call("DetailData.file-expand", i) : call("DetailData.file-open", i))}
        oncontextmenu={(e) => openCtx(i, e)}
      >
        <span class="name" style:padding-left="{l.depth * 22}px">
          {#if l.folder}
            <button class="chev" class:open={l.expanded} aria-label={l.expanded ? "Collapse" : "Expand"}
              onclick={(e) => { e.stopPropagation(); call("DetailData.file-expand", i); }}>
              <Icon name="chevron-right" size={14} />
            </button>
          {:else}<span class="chev"></span>{/if}
          <button class="box" class:on={l.checked === 1} class:some={l.checked === 2} aria-label="Download this"
            onclick={(e) => { e.stopPropagation(); call("DetailData.file-toggle", i); }}>
            {#if l.checked === 1}<Icon name="check" size={12} weight={2.6} />{:else if l.checked === 2}<Icon name="dash" size={12} weight={2.6} />{/if}
          </button>
          <span class="ficon"><FileIcon name={l.name} folder={l.folder} size={18} /></span>
          <span class="text" title={l.name}>{l.name}</span>
          {#if l.from}<span class="from" title="Taken from {l.from} when this torrent was added, and checked piece by piece"><Icon name="copy" size={11} />from {l.from}</span>{/if}
        </span>
        <span class="size">{l.size}</span>
        <span class="pct">{l.priority === 2 ? "–" : l.percent}</span>
        <span class="pri">
          <button class:high={l.priority === 0} class:max={l.priority === 4}
            onclick={(e) => { e.stopPropagation(); menu = { line: i, anchor: e.currentTarget as HTMLElement }; }}>
            {#if l.priority === 4}<Icon name="bolt" size={12} weight={2} />{/if}{priorities[l.priority] ?? ""}<Icon name="chevron-down" size={12} />
          </button>
        </span>
        {#if cls !== "skip"}
          <span class="line" style:left="{24 + l.depth * 22 + 50}px"><i style:width="{Math.min(1, l.progress) * 100}%"></i></span>
        {/if}
      </div>
    {/each}
    </div>
    </div>
    {#if !total}<p class="empty">{query ? "No file names match" : "The file list comes with the torrent's details"}</p>{/if}
  </div>

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Files</h1>
      <span>{title}</span>
    </div>
    <Completion />
    <span class="grow"></span>
    <label class="search">
      <Icon name="search" size={15} />
      <input placeholder="Search files" bind:value={query} oninput={searchSoon} />
    </label>
    <div class="captions"><CaptionButtons /></div>
  </header>

  {#if picked > 0}
    <footer class="glass bottom">
      <span class="who">
        {#if chosen}<span class="nm">{chosen.name}</span> <span class="sz">{chosen.size}</span>
        {:else}<span class="nm">{picked} selected</span>{/if}
      </span>
      {#if view["DetailData.file-single"]}
        <PillButton icon="open" label="Open" onclick={() => call("DetailData.files-open")} />
      {/if}
      <PillButton round icon="folder" label="Show in folder" onclick={() => call("DetailData.files-reveal")} />
    </footer>
  {/if}
</section>

{#if ctx}
  <FileMenu at={ctx.at} info={ctx.info} line={ctx.line}
    one={ctx.info.lines === 1 && ctxLine ? ctxLine : undefined}
    onclose={() => (ctx = undefined)} />
{/if}

<svelte:window onkeydown={keys} />

{#if menu}
  <Menu
    anchor={menu.anchor}
    items={dropdown.map((d) => ({ label: d.label, icon: d.icon, strong: lines[menu!.line - from]?.priority === d.p }))}
    onpick={(k) => {
      call("DetailData.file-priority", menu!.line, dropdown[k].p);
      menu = undefined;
    }}
    onclose={() => (menu = undefined)}
  />
{/if}

<style>
  /* The tree scrolls under the glass bars, as the torrent list does. */
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: var(--bar-height) 0 24px; }
  .scroll.picked { padding-bottom: 72px; }
  .scroll::-webkit-scrollbar-track { margin-top: var(--bar-height); }
  .scroll.picked::-webkit-scrollbar-track { margin-bottom: 57px; }
  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .top {
    top: 0;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 14px;
    border-bottom: 1px solid var(--line);
  }
  .captions { position: absolute; top: 0; right: 0; }
  .title { display: flex; flex-direction: column; min-width: 0; line-height: 1.3; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }
  .search {
    display: flex;
    flex: 0 1 230px;
    align-items: center;
    gap: 8px;
    min-width: 120px;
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

  .bottom { bottom: 0; height: 56px; padding: 0 12px 0 24px; border-top: 1px solid var(--line); }
  .who { display: flex; flex: 1; gap: 8px; min-width: 0; font-size: 13px; }
  .who .nm { overflow: hidden; font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
  .who .sz { flex: none; color: var(--ink-faint); }

  .sum { display: flex; align-items: baseline; gap: 14px; padding: 22px 24px 12px; }
  .sum b { flex: none; font-size: 13.5px; font-weight: 500; }
  .note { min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 90px 52px 92px;
    align-items: center;
    padding: 0 24px;
  }
  .head { height: 32px; border-bottom: 1px solid var(--line); }
  .head button {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 3px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    font-size: 12px;
    white-space: nowrap;
  }
  .head button:first-child { justify-content: flex-start; }
  .head button:hover { color: var(--ink-dim); }
  .head button.on { color: var(--ink); font-weight: 500; }

  .rows { position: relative; }
  .shown { position: absolute; left: 0; right: 0; }
  .row { position: relative; height: 36px; font-size: 13px; cursor: default; }
  .row:hover { background: var(--surface-soft); }
  .row.sel { background: var(--row-selected); }
  .row.ctx { box-shadow: inset 3px 0 0 var(--accent); }
  .name { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .from { display: inline-flex; flex: 0 1 auto; align-items: center; gap: 4px; min-width: 0; overflow: hidden; padding: 1px 7px; border-radius: 99px; box-shadow: inset 0 0 0 1px var(--line); color: var(--ink-faint); font-size: 11px; line-height: 16px; text-overflow: ellipsis; white-space: nowrap; }
  .from :global(svg) { flex: none; }
  .text { min-width: 0; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .folder .text { font-weight: 500; }
  .skip .text, .skip .size { color: var(--ink-faint); }
  .chev {
    display: grid;
    flex: none;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    transition: transform var(--fast);
  }
  .chev.open { transform: rotate(90deg); }
  .box {
    display: grid;
    flex: none;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    box-shadow: inset 0 0 0 1.5px var(--box-line);
    background: none;
    color: var(--on-accent);
  }
  .box.on, .box.some { background: var(--accent); box-shadow: none; }
  .ficon { display: grid; flex: none; place-items: center; width: 18px; height: 18px; color: var(--ink-faint); object-fit: contain; }
  .size, .pct { color: var(--ink-faint); font-size: 12.5px; text-align: right; }
  .going .pct { color: var(--ink); font-weight: 500; }
  .pri { display: flex; justify-content: flex-end; }
  .pri button {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 24px;
    margin-right: -6px;
    padding: 0 6px 0 9px;
    border: 0;
    border-radius: 12px;
    background: none;
    color: var(--ink-faint);
    font-size: 12.5px;
  }
  .pri button :global(svg) { opacity: 0.7; }
  .pri button:hover { background: var(--field); color: var(--ink); }
  .pri button.high { color: var(--pri-high); font-weight: 500; }
  .pri button.max { color: var(--pri-max); font-weight: 500; }
  .pri button.max :global(svg:first-child) { opacity: 1; }
  .line { position: absolute; right: 24px; bottom: 0; height: 2px; background: var(--bar-track); }
  .line i { position: absolute; inset: 0 auto 0 0; background: var(--bar-paused); }
  .going .line i { background: var(--bar-down); }
  .going.maxing .line i { background: var(--pri-max); }
  .done .line i { background: var(--bar-done); }
  .empty { margin: 80px 0; color: var(--ink-faint); text-align: center; }
</style>
