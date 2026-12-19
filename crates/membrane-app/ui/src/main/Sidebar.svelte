<!-- The sidebar: status filters with counts, favourite folders (hearts), Create torrent and Statistics,
     the totals and Settings. Errors shows only while a torrent has one. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { Icon, dragWindow } from "../lib/controls";
  import SpeedPopover from "./SpeedPopover.svelte";
  import SpacePopover from "./SpacePopover.svelte";
  import UpdateCard from "./UpdateCard.svelte";
  import SpeedGraph from "./SpeedGraph.svelte";
  import SpeedGraphPopover from "./SpeedGraphPopover.svelte";
  // The app's logo, dark on the light theme and light on the dark one.
  import logoDark from "../assets/logo-dark-ink.png";
  import logoLight from "../assets/logo-light-ink.png";

  let { onopen, onlist }: { onopen: (id: number) => void; onlist: () => void } = $props();

  // The quick popovers at the foot: speed limits (Download and Upload) and disk space.
  let pop: "speed" | "space" | "graph" | null = $state(null);
  let graphBottom = $state(0);
  function openGraph(e: MouseEvent) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    graphBottom = Math.max(8, window.innerHeight - r.bottom);
    toggle("graph");
  }
  function toggle(p: "speed" | "space" | "graph") {
    pop = pop === p ? null : p;
  }
  function outside(e: PointerEvent) {
    if (pop && !(e.target as Element).closest?.("[data-pop]")) pop = null;
  }

  // The window owns which view shows (1 settings, 2 create torrent, 3 statistics); the app is told after.
  function show(v: number) {
    set("view", v);
    call("view-changed", v);
  }
  // Settings' About page (SettingsPage numbers it 4).
  function about() {
    set("SettingsData.page", 4);
    show(1);
  }
  import type { IconName } from "../lib/icons";

  type Side = { label: string; count: number; key: number };

  // Index shared with list.rs FILTERS.
  const statusIcons: IconName[] = ["list", "arrow-down-long", "arrow-up-long", "pause", "check", "alert"];

  const statuses = $derived(
    ((view["side-statuses"] ?? []) as Side[]).filter((s) => s.key !== 5 || s.count > 0),
  );
  const folders = $derived((view["side-folders"] ?? []) as Side[]);
  const filter = $derived(view["filter"] ?? 0);
  const current = $derived((view["view"] ?? 0) as number);
  const list = $derived(current === 0);
  // Counts follow the list's filters and search; then views show where else they match.
  const counted = $derived(
    !!(view["search"] ?? "").trim() || ((view["list-filters"]?.chips ?? []) as unknown[]).length > 0,
  );

  // A status or folder always shows the list, also from Settings, Statistics or a torrent's page.
  function pick(key: number) {
    view["filter"] = key;
    call("filter-changed", key);
    if ((view["view"] ?? 0) !== 0) show(0);
    onlist();
  }
</script>

<aside class="side">
  <div class="brand" use:dragWindow>
    <!-- The logo and name open Settings › About. -->
    <button class="home" title="About Membrane" onclick={about}>
      <img class="logo on-light" src={logoDark} alt="" />
      <img class="logo on-dark" src={logoLight} alt="" />
      Membrane
    </button>
  </div>

  <nav class:counted>
    {#each statuses as s (s.key)}
      <button class:on={list && filter === s.key} class:zero={!s.count} class:has={!!s.count} onclick={() => pick(s.key)}>
        <Icon name={statusIcons[s.key] ?? "list"} />
        <span class="label">{s.label}</span>
        <span class="n">{s.count}</span>
      </button>
    {/each}
  </nav>

  {#if folders.length}
    <h6>Folders</h6>
    <nav class:counted>
      {#each folders as f (f.key)}
        <button class:on={list && filter === f.key} class:zero={!f.count} class:has={!!f.count} onclick={() => pick(f.key)}>
          <span class="fav"><Icon name="heart" /></span>
          <span class="label">{f.label}</span>
          <span class="n">{f.count}</span>
        </button>
      {/each}
    </nav>
  {/if}

  <div class="rule"></div>
  <nav>
    <button class:on={current === 2} onclick={() => call("create-torrent")}><Icon name="file-plus" /><span class="label">Create torrent</span></button>
    <button class:on={current === 3} onclick={() => show(3)}><Icon name="chart" /><span class="label">Statistics</span></button>
  </nav>

  <div class="grow"></div>

  <div data-pop><SpeedGraph open={pop === "graph"} onclick={openGraph} /></div>

  <UpdateCard />

  <dl class="totals">
    <button class="hits" class:open={pop === "speed"} data-pop aria-expanded={pop === "speed"} onclick={() => toggle("speed")}>
      <span class="hit">
        <dt>Download{#if view["SettingsData.down-on"]}<Icon name="bolt" size={11} />{/if}</dt>
        <dd class="down">{view["total-down"] ?? ""}</dd>
      </span>
      <span class="hit">
        <dt>Upload{#if view["SettingsData.up-on"]}<Icon name="bolt" size={11} />{/if}</dt>
        <dd class="up">{view["total-up"] ?? ""}</dd>
      </span>
    </button>
    <button class="hits one" class:open={pop === "space"} data-pop aria-expanded={pop === "space"} onclick={() => toggle("space")}>
      <span class="hit"><dt>Free space</dt><dd class:low={view["space-low"]}>{view["free-space"] ?? ""}</dd></span>
    </button>
    <dt>This month</dt>
    <dd>{view["month-used"] ?? ""}{#if view["month-cap"]}{" "}<small>of {view["month-cap"]}</small>{/if}</dd>
  </dl>
  <nav>
    <button class:on={current === 1} onclick={() => show(1)}><Icon name="gear" /><span class="label">Settings</span></button>
  </nav>
</aside>

<svelte:window onpointerdown={outside} onkeydown={(e) => e.key === "Escape" && (pop = null)} />

{#if pop === "graph"}
  <div data-pop>
    <SpeedGraphPopover
      bottom={graphBottom}
      onopen={(id) => {
        pop = null;
        onopen(id);
      }}
      onstats={() => {
        pop = null;
        show(3);
      }}
      onlimits={() => (pop = "speed")}
    /></div>
{:else if pop === "speed"}
  <div data-pop><SpeedPopover onclose={() => (pop = null)} /></div>
{:else if pop === "space"}
  <div data-pop>
    <SpacePopover
      onclose={() => (pop = null)}
      onopen={(id) => {
        pop = null;
        onopen(id);
      }}
    />
  </div>
{/if}

<style>
  .side {
    display: flex;
    flex: none;
    flex-direction: column;
    width: 212px;
    padding: 14px 10px 12px;
    border-right: 1px solid var(--line);
    background: var(--side);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 4px 10px 18px;
    font-size: 15px;
    font-weight: 600;
  }
  .home {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    cursor: default;
  }
  .logo { flex: none; width: 23px; height: 20px; }
  :global([data-theme="dark"]) .on-light, :global([data-theme="light"]) .on-dark { display: none; }
  nav button {
    display: flex;
    align-items: center;
    gap: 11px;
    width: 100%;
    padding: 7px 10px;
    border: 0;
    border-radius: 7px;
    background: none;
    color: var(--ink);
    font-weight: 400;
    text-align: left;
    cursor: default;
  }
  nav button :global(svg) { color: var(--icon); }
  /* Favourite folders: filled hearts, as in Add torrent and Settings. */
  .fav { display: inline-flex; }
  nav button .fav :global(svg) { color: #E11D48; fill: #FDE2E7; }
  :global([data-theme="dark"]) nav button .fav :global(svg) { color: #FB7185; fill: #4C1D2A; }
  /* While filters are on, views with matches count in blue, the rest fade. Not `.hit`: that
     is the totals' grid row class below, and on a nav button it broke the row into two lines. */
  nav.counted button.zero .label, nav.counted button.zero :global(svg) { opacity: 0.45; }
  nav.counted button.has:not(.on) .n { color: var(--accent); font-weight: 500; }
  nav button:hover { background: var(--side-hover); }
  nav button.on { background: var(--side-on); font-weight: 500; }
  .label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .n { color: var(--ink-faint); font-size: 12px; }
  h6 { margin: 18px 10px 6px; color: var(--ink-faint); font: 400 12px var(--font); }
  .rule { height: 1px; margin: 10px 8px; background: var(--line); }
  .grow { flex: 1; }
  .totals {
    display: grid;
    grid-template-columns: 1fr auto;
    row-gap: 7px;
    margin: 0;
    padding: 12px 10px 6px;
    border-top: 1px solid var(--line);
    font-size: 12.5px;
  }
  dt { color: var(--ink-dim); }
  dd { margin: 0; text-align: right; font-weight: 400; }
  dd small { color: var(--ink-faint); font-size: 12px; }
  .hits {
    display: flex;
    flex-direction: column;
    grid-column: 1 / 3;
    gap: 7px;
    margin: -5px -8px;
    padding: 5px 8px;
    border: 0;
    border-radius: 7px;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
  }
  .hits.one { margin: -3px -8px; padding: 3px 8px; }
  .hits:hover, .hits.open { background: var(--side-on); }
  .hit { display: grid; grid-template-columns: 1fr auto; align-items: center; }
  .hit dt { display: flex; align-items: center; gap: 4px; }
  .hit dt :global(svg) { color: var(--ink-faint); }
  .low { color: var(--warn); }
  .down { color: var(--down); }
  .up { color: var(--up); }
</style>
