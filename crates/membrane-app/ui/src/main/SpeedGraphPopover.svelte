<!-- DESIGN MOCK: the big speed graph, opened from the sidebar's small one. All torrents:
     1 min / 5 min / 15 min / 1 hour, now, peak and average, and who is using the speed now. -->
<script lang="ts">
  import { Icon, FileIcon } from "../lib/controls";
  import { look, fakeHistory, nice, linePath, areaPath, buckets, speed } from "./speedgraph";

  let { bottom, onstats, onlimits }: { bottom: number; onstats: () => void; onlimits: () => void } = $props();

  const spans = [
    { n: 60, label: "1 min" },
    { n: 300, label: "5 min" },
    { n: 900, label: "15 min" },
    { n: 3600, label: "1 hour" },
  ];
  let span = $state(0);
  const lk = look();

  const FW = 456, W = 400, H = 150;
  const hist = $derived(fakeHistory(spans[span].n > 300 ? 300 : spans[span].n, 7 + span));
  const max = $derived(nice(Math.max(...hist.down, ...hist.up) * 1.05));
  const upMax = $derived(nice(Math.max(...hist.up) * 1.05));
  const avg = (v: number[]) => v.reduce((a, b) => a + b, 0) / v.length;
  const stats = $derived([
    { c: "d", icon: "arrow-down-long", label: "Download", now: hist.down.at(-1)!, peak: Math.max(...hist.down), avg: avg(hist.down) },
    { c: "u", icon: "arrow-up-long", label: "Upload", now: hist.up.at(-1)!, peak: Math.max(...hist.up), avg: avg(hist.up) },
  ]);

  // Blocks: sixteen steps per column; cells: the piece-map grid.
  const BW = 6, BG = 2;
  const bcols = Math.floor((W + BG) / (BW + BG));
  const C = 6, CG = 2, UPR = 14, DNR = 5;
  const ccols = Math.floor((W + CG) / (C + CG));

  const busiest = [
    { name: "Starfall Atlas (Complete Edition)", folder: true, down: "5.1 MB/s", up: "" },
    { name: "Lantern Linux 26.10 amd64.iso", folder: false, down: "1.7 MB/s", up: "240 KB/s" },
    { name: "Moonforge Soundtrack FLAC", folder: true, down: "", up: "1.1 MB/s" },
  ];
</script>

<div class="pop" style:bottom="{bottom}px" role="dialog" aria-label="Speed of all torrents">
  <div class="ph">
    <Icon name="chart" size={16} />Speed<small>all torrents</small>
    <span class="spans" role="radiogroup" aria-label="How far back">
      {#each spans as s, i (s.n)}
        <button role="radio" aria-checked={i === span} class:on={i === span} onclick={() => (span = i)}>{s.label}</button>
      {/each}
    </span>
  </div>

  <div class="chart">
    {#if lk === "line"}
      <svg width={FW} height={H} aria-hidden="true">
        {#each [0, 0.5, 1] as g (g)}
          <path class="grid" d="M0,{(H - g * (H - 1) - 0.5).toFixed(1)}H{W}" />
          <text x={FW} y={H - g * (H - 1) + 3} text-anchor="end">{g ? speed(max * g) : "0"}</text>
        {/each}
        <path class="base" d="M0,{H - 0.5}H{W}" />
        <path class="area" d={areaPath(hist.down, W, H, max)} />
        <path class="dl" d={linePath(hist.down, W, H, max)} />
        <path class="ul" d={linePath(hist.up, W, H, max)} />
      </svg>
    {:else if lk === "blocks"}
      {@const bd = buckets(hist.down, bcols)}
      {@const bu = buckets(hist.up, bcols)}
      <svg width={FW} height={H} aria-hidden="true">
        {#each [0.5, 1] as g (g)}
          <text x={FW} y={104 - g * 104 + 4} text-anchor="end">{speed(max * g)}</text>
        {/each}
        <text x={FW} y={H - 34} text-anchor="end">{speed(upMax)}</text>
        {#each bd as b, i (i)}
          {@const l = Math.max(1, Math.round((b / max) * 26))}
          <rect class="d" x={i * (BW + BG)} y={104 - l * 4} width={BW} height={l * 4 - 1} rx="0.8" />
        {/each}
        {#each bu as b, i (i)}
          {@const l = Math.max(1, Math.round((b / upMax) * 10))}
          <rect class="u" x={i * (BW + BG)} y={H - l * 4 + 1} width={BW} height={l * 4 - 1} rx="0.8" />
        {/each}
      </svg>
    {:else}
      {@const cd = buckets(hist.down, ccols)}
      {@const cu = buckets(hist.up, ccols)}
      <svg width={FW} height={(UPR + DNR) * (C + CG) + 4} aria-hidden="true">
        <text x={FW} y="8" text-anchor="end">{speed(max)}</text>
        <text x={FW} y={UPR * (C + CG) + 12} text-anchor="end">{speed(upMax)}</text>
        {#each cd as b, i (i)}
          {@const n = Math.round((b / max) * UPR)}
          {#each Array(UPR) as _, r (r)}
            <rect class={r < n ? "on d" : "off"} x={i * (C + CG)} y={(UPR - 1 - r) * (C + CG)} width={C} height={C} rx="1.2" />
          {/each}
        {/each}
        {#each cu as b, i (i)}
          {@const n = Math.round((b / upMax) * DNR)}
          {#each Array(DNR) as _, r (r)}
            <rect class={r < n ? "on u" : "off"} x={i * (C + CG)} y={UPR * (C + CG) + 4 + r * (C + CG)} width={C} height={C} rx="1.2" />
          {/each}
        {/each}
      </svg>
    {/if}
  </div>

  <div class="stats">
    {#each stats as s (s.c)}
      <div class="st">
        <span class="lead {s.c}"><Icon name={s.icon as "arrow-down-long"} size={15} /></span>
        <div>
          <b class={s.c}>{speed(s.now)}</b>
          <small>{s.label}</small>
        </div>
        <dl>
          <dt>Peak</dt><dd>{speed(s.peak)}</dd>
          <dt>Average</dt><dd>{speed(s.avg)}</dd>
        </dl>
      </div>
    {/each}
  </div>

  <h6>Busiest now</h6>
  {#each busiest as t (t.name)}
    <div class="row">
      <FileIcon name={t.name} folder={t.folder} size={16} />
      <span class="nm">{t.name}</span>
      {#if t.down}<span class="d">↓ {t.down}</span>{/if}
      {#if t.up}<span class="u">↑ {t.up}</span>{/if}
    </div>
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
  .chart { margin: 16px 0 14px; }
  svg { display: block; overflow: visible; }
  text { fill: var(--ink-faint); font: 400 10.5px var(--font); }
  .grid { stroke: var(--line); stroke-dasharray: 2 3; }
  .base { stroke: var(--line); }
  .area { fill: var(--bar-down); opacity: 0.12; }
  .dl, .ul { fill: none; stroke-linejoin: round; stroke-linecap: round; }
  .dl { stroke: var(--bar-down); stroke-width: 1.8; }
  .ul { stroke: var(--up); stroke-width: 1.5; }
  rect.d, rect.on.d { fill: var(--bar-down); }
  rect.u, rect.on.u { fill: var(--up); }
  rect.off { fill: color-mix(in srgb, var(--ink) 9%, transparent); }
  .stats { display: grid; grid-template-columns: 1fr 1fr; gap: 28px; padding: 12px 0; border-top: 1px solid var(--line-soft); }
  .st { display: flex; align-items: center; gap: 10px; }
  .st > div { flex: 1; }
  .st b { display: block; font-size: 15px; font-weight: 500; white-space: nowrap; }
  .st small { color: var(--ink-faint); font-size: 12px; }
  .st dl { display: grid; grid-template-columns: auto auto; column-gap: 8px; row-gap: 1px; margin: 0; font-size: 11.5px; }
  .st dt { color: var(--ink-faint); }
  .st dd { margin: 0; text-align: right; }
  .lead { display: grid; flex: none; place-items: center; width: 28px; height: 28px; border-radius: 8px; background: var(--field); }
  .d { color: var(--bar-down); }
  .u { color: var(--up); }
  h6 { margin: 2px 0 4px; padding-top: 10px; border-top: 1px solid var(--line-soft); color: var(--ink-faint); font: 400 12px var(--font); }
  .row { display: flex; align-items: center; gap: 9px; padding: 5px 0; font-size: 12.5px; }
  .nm { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .row .d, .row .u { flex: none; font-size: 12px; }
  .pf { display: flex; align-items: center; gap: 8px; margin-top: 6px; padding-top: 10px; border-top: 1px solid var(--line-soft); }
  .grow { flex: 1; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:hover { text-decoration: underline; }
</style>
