<!-- One torrent: name, then on the right what it is doing, its size and percentage; under it
     a full-width bar, so every bar starts and ends at the same x. Downloading and seeding bars
     shimmer; queued ones are faint stripes drifting right. The value the list is sorted by ends
     the line, in ink with the key's icon, and leaves the place it would show otherwise. -->
<script lang="ts" module>
  export type Torrent = {
    id: number;
    name: string;
    size: string;
    progress: number;
    percent: string;
    status: number;
    line: string;
    /** The sorted-by value ("18 of 42 peers"); empty for Activity and Name. */
    context: string;
    /** The label it sits under for this sort; empty for none. */
    group: string;
    ratio: string;
    tone: number;
    /** The system's icon for the torrent's one file, or a folder; a data: URL. */
    icon: string;
    "has-icon": boolean;
    folder: boolean;
    selected: boolean;
  };
</script>

<script lang="ts">
  import { Icon } from "../lib/controls";
  import { SORTS } from "./SortPopover.svelte";

  let {
    t,
    sortKey = 0,
    menu = false,
    onpress,
    onopen,
    onmenu,
  }: {
    t: Torrent;
    sortKey?: number;
    /** Its right-click menu is open: a thin accent edge. */
    menu?: boolean;
    onpress: (e: MouseEvent) => void;
    onopen: () => void;
    onmenu?: (e: MouseEvent) => void;
  } = $props();

  // main.rs row_tone: 0 downloading, 1 seeding, 2 paused, 3 queued or checking,
  // 4 stalled, 5 error, 6 finished and stopped.
  const kind = $derived(
    ["down", "done", "paused", "queued", "stuck", "stuck", "done"][t.tone] ?? "paused",
  );
  // "8.4 MB/s · 3m left": the speed leads, in medium weight. Seeding with upload going
  // ("Seeding · ↑ 1.1 MB/s") shows the upload in green instead of the word.
  const parts = $derived(t.line.split(" · "));
  const seedUp = $derived(t.status === 2 && parts[1]?.startsWith("↑") ? parts[1] : "");
  // Sort keys (SortPopover SORTS): 3 size, 4 progress, 5 time left, 6 down, 7 up, 8 ratio.
  const ctx = $derived(t.context ? sortKey : -1);
  const lead = $derived(
    t.tone === 0 ? (ctx === 6 ? "" : `↓ ${parts[0]}`) : ctx === 7 ? "" : seedUp,
  );
  const rest = $derived(
    t.tone === 0 ? (ctx === 5 ? "" : parts.slice(1).join(" · ")) : seedUp ? "" : t.line,
  );
  const ratio = $derived(t.status === 2 && ctx !== 8 ? `ratio ${t.ratio}` : "");
  const size = $derived(ctx === 3 || ctx === 4 ? "" : t.size);
  const bits = $derived([rest, ratio, size].filter(Boolean));
  // Offsets the shimmer per row, so the bars don't pulse together.
  const delay = $derived(`${((t.id * 0.37) % 2.2).toFixed(2)}s`);
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  class="row {kind}"
  class:selected={t.selected}
  class:seeding={t.tone === 1}
  class:complete={t.tone === 6}
  class:menu
  role="option"
  aria-selected={t.selected}
  tabindex="-1"
  onclick={onpress}
  ondblclick={onopen}
  oncontextmenu={(e) => {
    e.preventDefault();
    onmenu?.(e);
  }}
>
  {#if t["has-icon"] && t.icon}<img class="ficon" src={t.icon} alt="" />
  {:else}<span class="ficon"><Icon name={t.folder ? "folder" : "file"} size={16} /></span>{/if}
  <div class="body">
  <div class="top">
    <span class="name">{t.name}</span>
    <span class="what">
      {#if lead}<b class:up={!!seedUp}>{lead}</b>{/if}
      {#each bits as x, i}{lead || i ? " · " : ""}<span
          class:line={x === rest}>{x}</span>{/each}
      {#if t.context}{lead || bits.length ? " · " : ""}<span class="ctx"
          ><Icon name={SORTS[sortKey]?.icon ?? "sort"} size={13} weight={2} />{t.context}</span
        >{/if}
    </span>
    {#if t.tone === 6}
      <span class="pct check" title="Completed"><Icon name="check" size={17} weight={2.4} /></span>
    {:else}
      <span class="pct" class:key={sortKey === 4}>{t.percent}</span>
    {/if}
  </div>
  {#if t.tone !== 6}<div class="bar"><i style:width="{Math.min(1, t.progress) * 100}%" style:--d={delay}></i></div>{/if}
  </div>
</div>

<style>
  .row { position: relative; padding: 12px 24px 13px; border-bottom: 1px solid var(--line-soft); cursor: default; }
  /* MOCK: html[data-ri] picks the variant. small = 16 px before the name, bar full width;
     big = 32 px spanning both lines, name and bar start after it. */
  .ficon { display: none; flex: none; place-items: center; color: var(--ink-faint); object-fit: contain; }
  :global(html[data-ri="small"]) .ficon { display: grid; position: absolute; top: 13px; left: 24px; width: 18px; height: 18px; }
  :global(html[data-ri="small"]) .top { padding-left: 28px; }
  :global(html[data-ri="big"]) .row { display: flex; align-items: center; gap: 14px; }
  :global(html[data-ri="big"]) .ficon { display: grid; width: 32px; height: 32px; }
  :global(html[data-ri="big"]) .ficon :global(svg) { width: 28px; height: 28px; }
  .body { flex: 1; min-width: 0; }
  .row:hover { background: var(--row-hover, var(--surface-soft)); }
  .row.selected { background: var(--row-selected); }
  .row.menu { box-shadow: inset 3px 0 0 var(--accent); }
  .top { display: flex; align-items: baseline; gap: 14px; margin-bottom: 8px; }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: 13.5px;
    font-weight: 400;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .what { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }
  .what b { color: var(--ink); font-weight: 500; }
  .what b.up { color: var(--up); font-weight: 400; }
  .ctx { display: inline-flex; align-items: center; gap: 5px; color: var(--ink); font-weight: 400; vertical-align: bottom; }
  .ctx :global(svg) { color: var(--icon); }
  .pct { width: 38px; color: var(--ink-faint); font-size: 13px; text-align: right; }
  .down .pct, .pct.key { color: var(--ink); font-weight: 500; }
  .stuck .pct, .stuck .line { color: var(--bar-stuck); }
  .done .what { color: var(--ink-faint); }
  /* Completed (finished, not seeding): no bar, a green check where the percentage was. The
     row keeps the height of the others, its one line centred. */
  .complete { padding-top: 19px; padding-bottom: 20px; }
  .complete .top { margin-bottom: 0; }
  :global(html[data-ri="small"]) .complete .ficon { top: 20px; }
  :global(html[data-ri="big"]) .complete { box-sizing: border-box; min-height: 57.5px; padding-top: 12px; padding-bottom: 13px; }
  .pct.check { display: inline-flex; justify-content: flex-end; align-self: center; color: var(--bar-done); }

  .bar { position: relative; height: 6px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .bar i { position: absolute; inset: 0 auto 0 0; overflow: hidden; border-radius: 3px; }
  .down i { background: var(--bar-down); }
  .done i { background: var(--bar-done); }
  .stuck i { background: var(--bar-stuck); }
  .paused i { background: var(--bar-paused); }
  /* Queued (and checking): an empty track of faint diagonal stripes drifting slowly right. */
  .queued .bar {
    background: linear-gradient(-45deg, var(--bar-paused) 25%, transparent 25% 50%, var(--bar-paused) 50% 75%, transparent 75%) 0 0 / 8px 8px;
    opacity: 0.5;
    animation: drift 1.4s linear infinite;
  }
  .queued i { display: none; }
  @keyframes drift { to { background-position: 8px 0; } }

  /* Shimmer: a soft light sweeps along the fill of a bar that is downloading or seeding; a
     finished torrent that no longer seeds (Completed) stays still. */
  .down i::before, .seeding i::before {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: -200px;
    width: 200px;
    background: linear-gradient(90deg, transparent, var(--shine) 50%, transparent);
    animation: shimmer 2.2s cubic-bezier(0.4, 0, 0.2, 1) infinite;
    animation-delay: var(--d);
  }
  @keyframes shimmer { to { left: 100%; } }
  @media (prefers-reduced-motion: reduce) {
    .down i::before, .seeding i::before { display: none; }
    .queued .bar { animation: none; }
  }
</style>
