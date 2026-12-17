<!-- The sidebar: status filters with counts, favourite folders (hearts), Create torrent and Statistics,
     the totals and Settings. Errors shows only while a torrent has one. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { Icon, dragWindow } from "../lib/controls";

  // The window owns which view shows (1 settings, 3 statistics); the app is told after.
  function show(v: number) {
    set("view", v);
    call("view-changed", v);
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
  // Counts follow the list's filters and search; then views show where else they match.
  const counted = $derived(
    !!(view["search"] ?? "").trim() || ((view["list-filters"]?.chips ?? []) as unknown[]).length > 0,
  );

  function pick(key: number) {
    view["filter"] = key;
    call("filter-changed", key);
  }
</script>

<aside class="side">
  <div class="brand" use:dragWindow>
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d="M3 19V6.5l5 6 4-6 4 6 5-6V19" />
    </svg>
    Membrane
  </div>

  <nav class:counted>
    {#each statuses as s (s.key)}
      <button class:on={filter === s.key} class:zero={!s.count} class:hit={!!s.count} onclick={() => pick(s.key)}>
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
        <button class:on={filter === f.key} class:zero={!f.count} class:hit={!!f.count} onclick={() => pick(f.key)}>
          <span class="fav"><Icon name="heart" /></span>
          <span class="label">{f.label}</span>
          <span class="n">{f.count}</span>
        </button>
      {/each}
    </nav>
  {/if}

  <div class="rule"></div>
  <nav>
    <button onclick={() => call("create-torrent")}><Icon name="file-plus" /><span class="label">Create torrent</span></button>
    <button onclick={() => show(3)}><Icon name="chart" /><span class="label">Statistics</span></button>
  </nav>

  <div class="grow"></div>

  <dl class="totals">
    <dt>Download</dt><dd class="down">{view["total-down"] ?? ""}</dd>
    <dt>Upload</dt><dd class="up">{view["total-up"] ?? ""}</dd>
    <dt>Free space</dt><dd>{view["free-space"] ?? ""}</dd>
    <dt>This month</dt>
    <dd>{view["month-used"] ?? ""}{#if view["month-cap"]}{" "}<small>of {view["month-cap"]}</small>{/if}</dd>
  </dl>
  <nav>
    <button onclick={() => show(1)}><Icon name="gear" /><span class="label">Settings</span></button>
  </nav>
</aside>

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
  .brand svg {
    width: 22px;
    height: 22px;
    fill: none;
    stroke: currentColor;
    stroke-width: 2.6;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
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
  nav button :global(svg) { color: var(--ink-dim); }
  /* Favourite folders: filled hearts, as in Add torrent and Settings. */
  .fav { display: inline-flex; }
  nav button .fav :global(svg) { color: #E11D48; fill: #FDE2E7; }
  :global([data-theme="dark"]) nav button .fav :global(svg) { color: #FB7185; fill: #4C1D2A; }
  /* While filters are on, views with matches count in blue, the rest fade. */
  nav.counted button.zero .label, nav.counted button.zero :global(svg) { opacity: 0.45; }
  nav.counted button.hit:not(.on) .n { color: var(--accent); font-weight: 500; }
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
  .down { color: var(--down); }
  .up { color: var(--up); }
</style>
