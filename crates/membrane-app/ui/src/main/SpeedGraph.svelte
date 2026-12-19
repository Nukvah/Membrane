<!-- The small speed graph in the sidebar, all torrents together: the last minute as a grid of
     cells like the piece map, download lit upward in blue, upload downward in green, each on its
     own scale. Clicking it opens the big one (SpeedGraphPopover). -->
<script lang="ts">
  import { view } from "../view.svelte";
  import { Icon } from "../lib/controls";
  import { cellColumns } from "./speedCells";

  let { open = false, onclick }: { open?: boolean; onclick: (e: MouseEvent) => void } = $props();

  const W = 172, C = 3, G = 1, UP_ROWS = 8, DOWN_ROWS = 4;
  const cols = Math.floor((W + G) / (C + G));
  const graph = $derived((view["speed-graph"] ?? { down: [], up: [] }) as { down: number[]; up: number[] });
  const down = $derived(cellColumns(graph.down, cols, UP_ROWS));
  const up = $derived(cellColumns(graph.up, cols, DOWN_ROWS));
  const height = (UP_ROWS + DOWN_ROWS) * (C + G) + 2;
</script>

<button class="graph" class:open {onclick} aria-label="Speed of all torrents: open the big graph">
  <span class="head">
    <span>Speed</span>
    <small>last minute</small>
    <Icon name="expand" size={13} />
  </span>
  <svg width={cols * (C + G) - G} {height} aria-hidden="true">
    {#each down as n, i (i)}
      {#each { length: UP_ROWS } as _, r (r)}
        <rect class={r < n ? "d" : "off"} x={i * (C + G)} y={(UP_ROWS - 1 - r) * (C + G)} width={C} height={C} rx="0.6" />
      {/each}
    {/each}
    {#each up as n, i (i)}
      {#each { length: DOWN_ROWS } as _, r (r)}
        <rect class={r < n ? "u" : "off"} x={i * (C + G)} y={UP_ROWS * (C + G) + 2 + r * (C + G)} width={C} height={C} rx="0.6" />
      {/each}
    {/each}
  </svg>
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
  .graph:hover { background: var(--side-hover); }
  .graph.open { background: var(--side-on); }
  .head { display: flex; align-items: baseline; gap: 6px; color: var(--ink-faint); font-size: 12px; }
  .head small { flex: 1; font-size: 11.5px; opacity: 0.8; }
  .head :global(svg) { align-self: center; color: var(--ink-faint); opacity: 0; transition: opacity 0.12s; }
  .graph:hover .head :global(svg), .graph.open .head :global(svg) { opacity: 1; }
  svg { display: block; }
  .off { fill: color-mix(in srgb, var(--ink) 9%, transparent); }
  .d { fill: var(--bar-down); }
  .u { fill: var(--up); }
</style>
