<!-- The big speed graph, opened from the sidebar's small one. All torrents: 1 min, 5 min,
     15 min or 1 hour of cells (download up, upload down, each on its own scale), now, peak and
     average, and the torrents using the speed now (click opens one). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call, set } from "../view.svelte";
  import { Icon, FileIcon } from "../lib/controls";
  import { cellColumns } from "./speedCells";

  let { bottom, onopen, onstats, onlimits }: {
    bottom: number;
    onopen: (id: number) => void;
    onstats: () => void;
    onlimits: () => void;
  } = $props();

  type Busy = { id: number; name: string; file: string; folder: boolean; down: string; up: string };
  type Big = {
    span: number; down: number[]; up: number[]; "down-top": string; "up-top": string;
    "down-now": string; "down-peak": string; "down-avg": string;
    "up-now": string; "up-peak": string; "up-avg": string; busiest: Busy[];
  };

  const spans = [
    { secs: 60, label: "1 min" },
    { secs: 300, label: "5 min" },
    { secs: 900, label: "15 min" },
    { secs: 3600, label: "1 hour" },
  ];

  // Cells: 4 px with 1 px between, a column per 1/80 of the span.
  const C = 4, G = 1, COLS = 80, UP_ROWS = 20, DOWN_ROWS = 8, GAP = 4;
  const W = COLS * (C + G) - G;
  const H = (UP_ROWS + DOWN_ROWS) * (C + G) + GAP;

  onMount(() => {
    set("speed-big-cols", COLS);
    call("speed-big-opened", true);
    return () => call("speed-big-opened", false);
  });

  const big = $derived((view["speed-big"] ?? {}) as Partial<Big>);
  const span = $derived(big.span || 60);
  const down = $derived(cellColumns(big.down ?? [], COLS, UP_ROWS));
  const up = $derived(cellColumns(big.up ?? [], COLS, DOWN_ROWS));
  const busiest = $derived(big.busiest ?? []);
  const stats = $derived([
    { c: "d", icon: "arrow-down-long" as const, label: "Download", now: big["down-now"], peak: big["down-peak"], avg: big["down-avg"] },
    { c: "u", icon: "arrow-up-long" as const, label: "Upload", now: big["up-now"], peak: big["up-peak"], avg: big["up-avg"] },
  ]);
</script>

<div class="pop" style:bottom="{bottom}px" role="dialog" aria-label="Speed of all torrents">
  <div class="ph">
    <Icon name="chart" size={16} />Speed<small>all torrents</small>
    <span class="spans" role="radiogroup" aria-label="How far back">
      {#each spans as s (s.secs)}
        <button role="radio" aria-checked={s.secs === span} class:on={s.secs === span}
          onclick={() => call("speed-big-span", s.secs)}>{s.label}</button>
      {/each}
    </span>
  </div>

  <div class="chart">
    <svg width={W} height={H} aria-hidden="true">
      {#each down as n, i (i)}
        {#each { length: UP_ROWS } as _, r (r)}
          <rect class={r < n ? "d" : "off"} x={i * (C + G)} y={(UP_ROWS - 1 - r) * (C + G)} width={C} height={C} rx="0.8" />
        {/each}
      {/each}
      {#each up as n, i (i)}
        {#each { length: DOWN_ROWS } as _, r (r)}
          <rect class={r < n ? "u" : "off"} x={i * (C + G)} y={UP_ROWS * (C + G) + GAP + r * (C + G)} width={C} height={C} rx="0.8" />
        {/each}
      {/each}
    </svg>
    <span class="scale">
      <span class="d">{big["down-top"] ?? ""}</span>
      <span class="u" style:top="{UP_ROWS * (C + G) + GAP - 2}px">{big["up-top"] ?? ""}</span>
    </span>
  </div>

  <div class="stats">
    {#each stats as s (s.c)}
      <div class="st">
        <span class="lead {s.c}"><Icon name={s.icon} size={15} /></span>
        <div>
          <b class={s.c}>{s.now ?? ""}</b>
          <small>{s.label}</small>
        </div>
        <dl>
          <dt>Peak</dt><dd>{s.peak ?? ""}</dd>
          <dt>Average</dt><dd>{s.avg ?? ""}</dd>
        </dl>
      </div>
    {/each}
  </div>

  <h6>Busiest now</h6>
  {#each busiest as t (t.id)}
    <button class="row" onclick={() => onopen(t.id)}>
      <FileIcon name={t.file} folder={t.folder} size={16} />
      <span class="nm">{t.name}</span>
      {#if t.down}<span class="d">↓ {t.down}</span>{/if}
      {#if t.up}<span class="u">↑ {t.up}</span>{/if}
    </button>
  {:else}
    <p class="none">Nothing is moving right now.</p>
  {/each}

  <div class="pf">
    <button class="lnk" onclick={onlimits}><Icon name="bolt" size={14} />Speed limits</button>
    <span class="grow"></span>
    <button class="lnk" onclick={onstats}><Icon name="chart" size={14} />Statistics</button>
  </div>
</div>

<style>
  .pop {
    position: fixed;
    left: 216px;
    z-index: 20;
    width: 488px;
    padding: 14px 16px 10px;
    border-radius: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 2px 6px #0000001a, 0 16px 40px #00000033;
  }
  .ph { display: flex; align-items: center; gap: 8px; font-size: 14px; font-weight: 500; }
  .ph > :global(svg) { color: var(--ink-faint); }
  .ph small { color: var(--ink-faint); font-size: 12px; font-weight: 400; }
  .spans { display: flex; gap: 2px; margin-left: auto; }
  .spans button {
    height: 22px;
    padding: 0 8px;
    border: 0;
    border-radius: 11px;
    background: none;
    color: var(--ink-dim);
    font: 400 12px var(--font);
  }
  .spans button:hover { color: var(--ink); }
  .spans button.on { background: var(--field); color: var(--ink); font-weight: 500; }
  .chart { position: relative; display: flex; margin: 16px 0 14px; }
  svg { display: block; flex: none; }
  .scale { position: relative; flex: 1; color: var(--ink-faint); font-size: 10.5px; }
  .scale span { position: absolute; top: -2px; right: 0; color: var(--ink-faint); }
  .off { fill: color-mix(in srgb, var(--ink) 9%, transparent); }
  rect.d { fill: var(--bar-down); }
  rect.u { fill: var(--up); }
  .stats { display: grid; grid-template-columns: 1fr 1fr; gap: 28px; padding: 12px 0; border-top: 1px solid var(--line-soft); }
  .st { display: flex; align-items: center; gap: 10px; }
  .st > div { flex: 1; }
  .st b { display: block; font-size: 15px; font-weight: 500; white-space: nowrap; }
  .st small { color: var(--ink-faint); font-size: 12px; }
  .st dl { display: grid; grid-template-columns: auto auto; column-gap: 8px; row-gap: 1px; margin: 0; font-size: 11.5px; }
  .st dt { color: var(--ink-faint); }
  .st dd { margin: 0; text-align: right; white-space: nowrap; }
  .lead { display: grid; flex: none; place-items: center; width: 28px; height: 28px; border-radius: 8px; background: var(--field); }
  .d { color: var(--bar-down); }
  .u { color: var(--up); }
  h6 { margin: 2px 0 4px; padding-top: 10px; border-top: 1px solid var(--line-soft); color: var(--ink-faint); font: 400 12px var(--font); }
  .row {
    display: flex;
    align-items: center;
    gap: 9px;
    width: calc(100% + 12px);
    margin: 0 -6px;
    padding: 5px 6px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--ink);
    font: 400 12.5px var(--font);
    text-align: left;
  }
  .row:hover { background: var(--side-hover); }
  .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row .d, .row .u { flex: none; font-size: 12px; }
  .none { margin: 4px 0 6px; color: var(--ink-faint); font-size: 12.5px; }
  .pf { display: flex; align-items: center; gap: 8px; margin-top: 6px; padding-top: 10px; border-top: 1px solid var(--line-soft); }
  .grow { flex: 1; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:hover { text-decoration: underline; }
</style>
