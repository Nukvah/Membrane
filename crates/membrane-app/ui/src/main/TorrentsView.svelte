<!-- The main area: a glass top bar (title, Sort, Search or filter, Add), the torrent list
     scrolling under it, and a glass bottom bar for the selected torrent with pills that open
     its Files, Peers, Trackers and Info pages. Picked filters show as chips at the top of the
     list; the sort decides the quiet labels between rows and the value each row ends with. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, dragWindow } from "../lib/controls";
  import TorrentRow, { type Torrent } from "./TorrentRow.svelte";
  import SortPopover, { SORTS } from "./SortPopover.svelte";
  import FilterPopover, { type FilterItem } from "./FilterPopover.svelte";
  import type { IconName } from "../lib/icons";
  import TorrentMenu, { type TorrentMenuInfo } from "./menus/TorrentMenu.svelte";
  import TorrentBar from "./TorrentBar.svelte";

  let { onpage }: { onpage: (page: "files" | "peers" | "trackers" | "info") => void } = $props();

  type Chip = { kind: string; label: string; private: boolean };
  type Option = { value: string; label: string; detail: string; count: number; on: boolean; flag: boolean };
  type Filters = { chips: Chip[]; folders: Option[]; trackers: Option[]; added: number; "view-count": number };

  const torrents = $derived((view["torrents"] ?? []) as Torrent[]);
  const selected = $derived(torrents.filter((t) => t.selected));
  const one = $derived(selected.length === 1 ? selected[0] : undefined);
  const filters = $derived(
    (view["list-filters"] ?? { chips: [], folders: [], trackers: [], added: -1, "view-count": 0 }) as Filters,
  );
  const sortKey = $derived((view["sort-column"] ?? 0) as number);
  const rev = $derived(!!view["sort-desc"]);
  const sort = $derived(SORTS[sortKey] ?? SORTS[0]);
  const title = $derived((view["list-title"] ?? "") as string);

  let sortButton: HTMLButtonElement | undefined = $state();
  let searchBox: HTMLLabelElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();
  let sortOpen = $state(false);
  let filterOpen = $state(false);
  // The app keeps the text: a window opened again from the tray still shows what narrows its list.
  const search = $derived((view["search"] ?? "") as string);
  let kb = $state(0);

  const q = $derived(search.trim());
  const narrowed = $derived(filters.chips.length > 0 || q !== "");

  // What the filter menu offers: the typed text as a name filter, then folders and trackers
  // it matches (all of them while nothing is typed).
  const items = $derived.by(() => {
    const lq = q.toLowerCase();
    const has = (...s: string[]) => !lq || s.some((x) => x.toLowerCase().includes(lq));
    const out: FilterItem[] = [];
    if (q) out.push({ kind: "name", value: q, label: q, count: torrents.length });
    for (const f of filters.folders)
      if (has(f.label, f.detail)) out.push({ kind: "folder", ...f });
    for (const t of filters.trackers) if (has(t.label)) out.push({ kind: "tracker", ...t });
    return out;
  });

  // Labels: an icon by sort and label, and how many rows sit under each.
  function groupIcon(g: string): IconName {
    if (g === "Finished" || g === "Done") return "check";
    if (sortKey === 2) return "calendar";
    return "pause";
  }
  const groupCounts = $derived.by(() => {
    const c: Record<string, number> = {};
    for (const t of torrents) if (t.group) c[t.group] = (c[t.group] ?? 0) + 1;
    return c;
  });

  const chipIcon = (c: Chip): IconName =>
    c.kind === "folder" ? "folder" : c.kind === "tracker" ? (c.private ? "lock" : "globe") : c.kind === "added" ? "calendar" : "search";

  function press(t: Torrent, e: MouseEvent) {
    call("row-pressed", t.id, e.ctrlKey || e.metaKey, e.shiftKey);
  }

  // The right-click menu: the row joins the selection (or becomes it), then the menu opens
  // at the pointer with what the app says of the selection.
  let menu: { at: { x: number; y: number }; info: TorrentMenuInfo; id: number } | undefined = $state();
  async function openMenu(t: Torrent, e: MouseEvent) {
    const at = { x: e.clientX + 2, y: e.clientY + 2 };
    const info = (await call("torrent-menu", t.id)) as TorrentMenuInfo | null;
    if (info && info.count) menu = { at, info, id: t.id };
  }
  /** The keyboard's way in: the menu key or Shift+F10, at the first selected row. */
  function menuFromKeys() {
    const t = selected[0];
    const row = document.querySelector(".list .row.selected") as HTMLElement | null;
    if (!t || !row) return;
    const r = row.getBoundingClientRect();
    openMenu(t, { clientX: r.left + 120, clientY: r.top + r.height / 2 } as MouseEvent);
  }
  async function copyMagnets() {
    const text = (await call("magnet-links")) as string;
    if (text) await navigator.clipboard?.writeText(text);
  }
  // Del removes (asking first), Shift+Del with the delete-files box ticked; F2 renames,
  // Ctrl+C copies magnet links. Not while typing.
  function listKeys(e: KeyboardEvent) {
    if (!selected.length || menu || e.altKey) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, [contenteditable]")) return;
    if (view["remove-open"] || view["prompt-open"] || view["options-open"]) return;
    const k = e.key;
    if (k === "Delete") {
      e.preventDefault();
      call(e.shiftKey ? "remove-selected-with-files" : "remove-selected");
    } else if (k === "F2" && one) {
      e.preventDefault();
      call("rename-selected");
    } else if ((e.ctrlKey || e.metaKey) && k.toLowerCase() === "c" && !window.getSelection()?.toString()) {
      e.preventDefault();
      copyMagnets();
    } else if (k === "ContextMenu" || (k === "F10" && e.shiftKey)) {
      e.preventDefault();
      menuFromKeys();
    }
  }
  // Space pauses the selected torrents, or resumes them when none is running. Not while typing
  // or on a focused button, where Space is that control's own key.
  function spaceKey(e: KeyboardEvent) {
    if (e.key !== " " || e.repeat || e.ctrlKey || e.metaKey || e.altKey || !selected.length) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, button, [contenteditable]")) return;
    e.preventDefault();
    if (view["can-pause"]) call("pause-selected");
    else if (view["can-resume"]) call("resume-selected");
  }
  function setSearch(text: string) {
    set("search", text);
    kb = 0;
    call("search-edited", text);
  }
  /** Takes away the chips and the typed text. */
  function clearFilters() {
    setSearch("");
    call("list-filter", "clear", "");
  }
  function pick(it: FilterItem) {
    call("list-filter", "chip", `${it.kind}:${it.value}`);
    if (q) setSearch("");
    if (it.kind === "name") filterOpen = false;
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      const it = items[kb];
      if (it) pick(it);
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = Math.max(1, items.length);
      kb = (kb + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    } else if (e.key === "Backspace" && !search && filters.chips.length) {
      call("list-filter", "remove", String(filters.chips.length - 1));
    } else if (e.key === "Escape") {
      if (search) setSearch("");
      else {
        filterOpen = false;
        input?.blur();
      }
    }
  }
  function onWindowKey(e: KeyboardEvent) {
    if (view["remove-open"] || view["prompt-open"] || view["options-open"]) return;
    listKeys(e);
    spaceKey(e);
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      filterOpen = true;
      input?.focus();
    }
  }
</script>

<svelte:window onkeydown={onWindowKey} />

<section class="area">
  <header class="glass top" use:dragWindow>
    <h1>{title}</h1>
    <span class="count">
      {#if narrowed}<b>{view["torrent-count"] ?? 0}</b> of {filters["view-count"]}{:else}{view["torrent-count"] ?? 0}{/if}
    </span>
    <span class="grow"></span>
    <PillButton icon="sort" label="Sort" bind:el={sortButton} onclick={() => (sortOpen = !sortOpen)}>
      <span class="dim">Sort by</span>
      {sort.label}
      {#if sort.dir}<span class="dir"><Icon name={rev ? "arrow-up-long" : "arrow-down-long"} size={14} /></span>{/if}
    </PillButton>
    <label class="search" class:open={filterOpen} bind:this={searchBox}>
      <Icon name="search" size={15} />
      <input
        bind:this={input}
        placeholder="Search or filter"
        value={search}
        onfocus={() => (filterOpen = true)}
        onclick={() => (filterOpen = true)}
        oninput={(e) => {
          filterOpen = true;
          setSearch(e.currentTarget.value);
        }}
        onkeydown={key}
      />
      {#if search}
        <button class="x" title="Clear" onclick={(e) => { e.preventDefault(); setSearch(""); }}>
          <Icon name="close" size={13} />
        </button>
      {:else}
        <span class="kbd">Ctrl F</span>
      {/if}
    </label>
    <PillButton icon="plus" label="Add" accent onclick={() => call("open-add", false)} />
    <div class="captions"><CaptionButtons /></div>
  </header>

  <div class="list" role="listbox" aria-label="Torrents">
    {#if narrowed}
      <div class="strip">
        <span class="shown"><b>{torrents.length}</b> of {filters["view-count"]} shown</span>
        {#each filters.chips as c, i}
          <span class="chip">
            <Icon name={chipIcon(c)} size={14} />{c.label}
            <button title="Remove" onclick={() => call("list-filter", "remove", String(i))}><Icon name="close" size={12} weight={2} /></button>
          </span>
        {/each}
        {#if filters.chips.length}
          <button class="lnk" onclick={clearFilters}><Icon name="close" size={14} />Clear all</button>
          <span class="hint"><Icon name="info" size={14} />Filters stay as you switch views, until you clear them</span>
        {/if}
      </div>
    {/if}
    {#each torrents as t, i (t.id)}
      {#if t.group && t.group !== torrents[i - 1]?.group}
        <div class="label"><Icon name={groupIcon(t.group)} size={13} />{t.group}<small>{groupCounts[t.group]}</small></div>
      {/if}
      <TorrentRow {t} {sortKey} menu={!!menu && menu.info.count === 1 && menu.id === t.id}
        onpress={(e) => press(t, e)} onopen={() => call("row-opened", t.id)} onmenu={(e) => openMenu(t, e)} />
    {/each}
    {#if !torrents.length}
      {#if narrowed}
        <div class="empty">
          <div class="ic"><Icon name="search" size={22} /></div>
          <h2>Nothing in {title} matches</h2>
          <p>The counts in the sidebar show where else something matches.</p>
          <div class="acts">
            {#if view["filter"] !== 0}
              <PillButton icon="list" label="Show in All torrents" onclick={() => { view["filter"] = 0; call("filter-changed", 0); }} />
            {/if}
            <PillButton icon="close" label="Clear filters" onclick={clearFilters} />
          </div>
        </div>
      {:else if !view["list-note"] && view["filter"] === 0}
        <!-- No torrents at all: how to add one, and where they go. -->
        <div class="first">
          <div class="ic"><Icon name="download" size={23} /></div>
          <h2>No torrents yet</h2>
          <p>Add a .torrent file or paste a magnet link. Your browser hands magnet links to Membrane too.</p>
          <div class="acts">
            <PillButton icon="plus" label="Add torrent" accent onclick={() => call("open-add", false)} />
            <PillButton icon="arrow-in" label="Import from another app" onclick={() => call("open-import")} />
          </div>
          {#if view["WelcomeData.folder"]}
            <div class="where"><Icon name="heart" size={14} filled />New torrents go to {view["WelcomeData.folder"]}</div>
          {/if}
        </div>
        <p class="drophint"><Icon name="file" size={14} />Or drop a .torrent file anywhere on the window</p>
      {:else}
        <p class="note">{view["list-note"] || "No torrents here"}</p>
      {/if}
    {/if}
  </div>

  <TorrentBar over {onpage} />
</section>

{#if menu}
  <TorrentMenu at={menu.at} info={menu.info} {onpage} onclose={() => (menu = undefined)} />
{/if}

{#if sortOpen && sortButton}
  <SortPopover
    anchor={sortButton}
    key={sortKey}
    {rev}
    viewName={title}
    onpick={(k) => {
      sortOpen = false;
      call("sort-pick", k);
    }}
    onrev={(r) => call("sort-order", r)}
    onclose={() => (sortOpen = false)}
  />
{/if}

{#if filterOpen && searchBox}
  <FilterPopover
    anchor={searchBox}
    {q}
    {items}
    {kb}
    added={filters.added}
    viewName={title}
    onpick={pick}
    onadded={(i) => call("list-filter", "chip", `added:${i}`)}
    onfavorite={(f) => call("list-filter", "favorite", f)}
    onclose={() => (filterOpen = false)}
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
  .count { color: var(--ink-faint); white-space: nowrap; }
  .count b { color: var(--ink); font-weight: 500; }
  .grow { flex: 1; }
  .dim { color: var(--ink-dim); font-weight: 400; }
  .dir { display: inline-flex; margin-left: -2px; }
  .dir :global(svg) { color: var(--ink-faint); }
  .search {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
    width: 236px;
    height: 34px;
    padding: 0 8px 0 11px;
    border-radius: 999px;
    background: var(--pill);
    color: var(--ink-faint);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    cursor: text;
  }
  .search.open { box-shadow: inset 0 0 0 1px var(--accent), var(--pill-shadow); }
  .search input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); font-weight: 400; }
  .search input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .search .x { display: grid; place-items: center; width: 22px; height: 22px; border: 0; border-radius: 11px; background: none; color: var(--ink-faint); }
  .search .x:hover { background: var(--field); color: var(--ink); }
  .kbd { padding: 1px 6px; border-radius: 5px; color: var(--ink-faint); font-size: 11px; box-shadow: inset 0 0 0 1px var(--line); }

  .strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 14px 24px 12px;
    border-bottom: 1px solid var(--line);
  }
  .shown { margin-right: 4px; color: var(--ink-dim); }
  .shown b { color: var(--ink); font-weight: 500; }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 6px 0 10px;
    border-radius: 14px;
    background: var(--row-icon-selected);
    font-weight: 400;
    white-space: nowrap;
  }
  .chip > :global(svg) { color: var(--accent); }
  .chip button { display: grid; place-items: center; width: 18px; height: 18px; border: 0; border-radius: 9px; background: none; color: var(--ink-dim); }
  .chip button:hover { background: #0000000f; color: var(--ink); }
  :global([data-theme="dark"]) .chip button:hover { background: #ffffff14; }
  .lnk { display: inline-flex; align-items: center; gap: 6px; margin-left: 4px; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .hint { display: flex; align-items: center; gap: 6px; margin-left: auto; color: var(--ink-faint); font-size: 12.5px; }


  .label {
    display: flex;
    align-items: flex-end;
    gap: 7px;
    height: 38px;
    padding: 0 24px 8px;
    border-bottom: 1px solid var(--line-soft);
    color: var(--ink-faint);
    font-size: 12px;
  }
  .label small { margin-left: auto; font-size: 12px; }
  .note { margin: 80px 0; color: var(--ink-faint); text-align: center; }
  .empty { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 90px 24px 40px; text-align: center; }
  .empty h2 { margin: 0; font-size: 15px; font-weight: 500; }
  .empty p { margin: 0; max-width: 400px; color: var(--ink-faint); line-height: 1.5; }
  .empty .ic { display: grid; place-items: center; width: 46px; height: 46px; margin-bottom: 4px; border-radius: 12px; background: var(--field); color: var(--ink-faint); }
  .empty .acts { display: flex; gap: 8px; margin-top: 8px; }
  .first {
    display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 520px; margin: 110px auto 0; padding: 34px 28px 28px;
    border: 1.5px dashed color-mix(in srgb, var(--ink-faint) 40%, transparent); border-radius: 16px; text-align: center;
  }
  .first .ic { display: grid; place-items: center; width: 48px; height: 48px; margin-bottom: 2px; border-radius: 13px; background: var(--row-icon-selected); color: var(--accent); }
  .first h2 { margin: 0; font-size: 16px; font-weight: 500; }
  .first p { max-width: 400px; margin: 0; color: var(--ink-dim); line-height: 1.5; }
  .first .acts { display: flex; gap: 10px; margin-top: 10px; }
  .first .where { display: flex; align-items: center; gap: 7px; margin-top: 10px; color: var(--ink-faint); font-size: 12.5px; }
  .first .where :global(svg) { color: var(--fav); }
  .drophint { display: flex; align-items: center; justify-content: center; gap: 6px; margin: 14px 0 0; color: var(--ink-faint); font-size: 12.5px; }
</style>
