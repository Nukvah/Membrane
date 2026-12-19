<!-- DESIGN MOCK: the small speed graph in the sidebar, for all torrents together: the last
     minute, download blue and upload green. Clicking it opens the big one (SpeedGraphPopover). -->
<script lang="ts">
  import { Icon } from "../lib/controls";
  import { look, fakeHistory, nice, linePath, areaPath, buckets } from "./speedgraph";

  let { open = false, onclick }: { open?: boolean; onclick: () => void } = $props();

  const W = 172;
  const lk = look();
  const h = fakeHistory(60);
  const max = nice(Math.max(...h.down, ...h.up));

  // Blocks: eight steps like ▁▂▃▄▅▆▇█, one column per 2 seconds.
  const BW = 4, BG = 2, BH = 16;
  const bcols = Math.floor((W - 18 + BG) / (BW + BG));
  const level = (b: number, top: number) => Math.max(0, Math.min(8, Math.round((b / top) * 8)));
  const bDown = buckets(h.down, bcols).map((b) => level(b, nice(Math.max(...h.down))));
  const bUp = buckets(h.up, bcols).map((b) => level(b, nice(Math.max(...h.up))));

  // Cells: a grid like the piece map, download lit upward, upload downward.
  const C = 4, CG = 1, UPR = 6, DNR = 3;
  const ccols = Math.floor((W + CG) / (C + CG));
  const cDown = buckets(h.down, ccols).map((b) => Math.round((b / max) * UPR));
  const upMax = nice(Math.max(...h.up));
  const cUp = buckets(h.up, ccols).map((b) => Math.round((b / upMax) * DNR));
  const cellsH = (UPR + DNR) * (C + CG) + 2;
</script>

<button class="graph" class:open {onclick} aria-label="Speed of all torrents, open the big graph">
  <span class="head">
    <span>Speed</span>
    <small>last minute</small>
    <Icon name="expand" size={13} />
  </span>

  {#if lk === "line"}
    <svg width={W} height="44" viewBox="0 0 {W} 44" aria-hidden="true">
      <path class="base" d="M0,43.5H{W}" />
      <path class="area" d={areaPath(h.down, W, 44, max)} />
      <path class="dl" d={linePath(h.down, W, 44, max)} />
      <path class="ul" d={linePath(h.up, W, 44, max)} />
    </svg>
  {:else if lk === "blocks"}
    {#each [{ v: bDown, c: "d", i: "arrow-down-long" }, { v: bUp, c: "u", i: "arrow-up-long" }] as row (row.c)}
      <span class="brow {row.c}">
        <Icon name={row.i as "arrow-down-long"} size={12} />
        <svg width={bcols * (BW + BG) - BG} height={BH} aria-hidden="true">
          {#each row.v as l, i (i)}
            {#if l === 0}
              <rect class="zero" x={i * (BW + BG)} y={BH - 1} width={BW} height="1" />
            {:else}
              <rect x={i * (BW + BG)} y={BH - l * 2} width={BW} height={l * 2} rx="0.5" />
            {/if}
          {/each}
        </svg>
      </span>
    {/each}
  {:else}
    <svg width={W} height={cellsH} aria-hidden="true">
      {#each cDown as n, i (i)}
        {#each Array(UPR) as _, r (r)}
          <rect class={r < n ? "on d" : "off"} x={i * (C + CG)} y={(UPR - 1 - r) * (C + CG)} width={C} height={C} rx="0.8" />
        {/each}
      {/each}
      {#each cUp as n, i (i)}
        {#each Array(DNR) as _, r (r)}
          <rect class={r < n ? "on u" : "off"} x={i * (C + CG)} y={UPR * (C + CG) + 2 + r * (C + CG)} width={C} height={C} rx="0.8" />
        {/each}
      {/each}
    </svg>
  {/if}
</button>

<style>
  .graph {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 6px 0 8px;
    padding: 8px 10px 10px;
    border: 0;
    border-radius: 8px;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
  }
  .graph:hover, .graph.open { background: var(--side-hover); }
  .graph.open { background: var(--side-on); }
  .head { display: flex; align-items: baseline; gap: 6px; color: var(--ink-faint); font-size: 12px; }
  .head small { flex: 1; font-size: 11.5px; opacity: 0.8; }
  .head :global(svg) { align-self: center; color: var(--ink-faint); opacity: 0; transition: opacity 0.12s; }
  .graph:hover .head :global(svg), .graph.open .head :global(svg) { opacity: 1; }
  svg { display: block; overflow: visible; }
  .base { stroke: var(--line); stroke-width: 1; }
  .area { fill: var(--bar-down); opacity: 0.12; }
  .dl, .ul { fill: none; stroke-linejoin: round; stroke-linecap: round; }
  .dl { stroke: var(--bar-down); stroke-width: 1.6; }
  .ul { stroke: var(--up); stroke-width: 1.4; }
  .brow { display: flex; align-items: flex-end; gap: 6px; }
  .brow :global(svg:first-child) { margin-bottom: 2px; }
  .brow.d { color: var(--bar-down); }
  .brow.u { color: var(--up); }
  .brow rect { fill: currentColor; }
  .brow rect.zero { opacity: 0.35; }
  rect.off { fill: color-mix(in srgb, var(--ink) 9%, transparent); }
  rect.on.d { fill: var(--bar-down); }
  rect.on.u { fill: var(--up); }
</style>
