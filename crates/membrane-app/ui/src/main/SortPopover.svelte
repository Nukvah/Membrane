<!-- The Sort menu: ten keys with their icons, a tick on the current one, then the direction
     in words that fit the key. Activity has no direction, so it says what its order is. -->
<script lang="ts" module>
  import type { IconName } from "../lib/icons";

  // Index shared with list.rs SortKey. `dir`: the key's own order, then the other way.
  export const SORTS: { label: string; icon: IconName; hint?: string; dir?: [string, string] }[] = [
    { label: "Activity", icon: "bolt", hint: "what's moving first" },
    { label: "Name", icon: "file", dir: ["A to Z", "Z to A"] },
    { label: "Date added", icon: "calendar", dir: ["Newest first", "Oldest first"] },
    { label: "Size", icon: "expand", dir: ["Biggest first", "Smallest first"] },
    { label: "Progress", icon: "check", dir: ["Most done first", "Least done first"] },
    { label: "Time left", icon: "clock", hint: "then when done", dir: ["Soonest first", "Latest first"] },
    { label: "Download speed", icon: "arrow-down-long", dir: ["Fastest first", "Slowest first"] },
    { label: "Upload speed", icon: "arrow-up-long", dir: ["Fastest first", "Slowest first"] },
    { label: "Ratio", icon: "chart", dir: ["Highest first", "Lowest first"] },
    { label: "Peers", icon: "people", dir: ["Most first", "Fewest first"] },
  ];
</script>

<script lang="ts">
  import { Icon } from "../lib/controls";
  import ListPopover from "./ListPopover.svelte";

  let {
    anchor,
    key,
    rev,
    viewName,
    onpick,
    onrev,
    onclose,
  }: {
    anchor: HTMLElement;
    key: number;
    rev: boolean;
    viewName: string;
    onpick: (k: number) => void;
    onrev: (rev: boolean) => void;
    onclose: () => void;
  } = $props();

  const cur = $derived(SORTS[key] ?? SORTS[0]);
</script>

<ListPopover {anchor} width={300} {onclose}>
  <div class="ph"><Icon name="sort" size={16} />Sort<small>for {viewName}</small></div>
  {#each SORTS as s, i}
    <button class="opt" class:on={i === key} onclick={() => onpick(i)}>
      <Icon name={s.icon} size={16} />
      <span class="lb">{s.label}</span>
      {#if s.hint && (i !== key || i === 5)}<span class="h">{s.hint}</span>{/if}
      {#if i === key}<span class="ck"><Icon name="check" size={16} /></span>{/if}
    </button>
  {/each}
  <hr />
  {#if cur.dir}
    <div class="dir">
      {#each cur.dir as d, i}
        <button class:on={(i === 1) === rev} onclick={() => onrev(i === 1)}>
          <Icon name={i ? "arrow-up-long" : "arrow-down-long"} size={14} />{d}
        </button>
      {/each}
    </div>
  {:else}
    <div class="note">
      <Icon name="bolt" size={14} />
      <span>Downloading first, soonest done on top; then stuck, queued and paused; then Finished, uploading ones first.</span>
    </div>
  {/if}
  <div class="note">
    <Icon name="info" size={14} />
    <span>Each view keeps its own sort: Seeding starts by upload speed, Downloading by time left.</span>
  </div>
</ListPopover>

<style>
  .dir { display: flex; gap: 2px; margin: 4px 8px; padding: 3px; border-radius: 9px; background: var(--field); }
  .dir button {
    display: flex; flex: 1; align-items: center; justify-content: center; gap: 6px; height: 28px;
    border: 0; border-radius: 7px; background: none; color: var(--ink-dim); font-weight: 400;
  }
  .dir button.on {
    background: var(--pill); color: var(--ink); font-weight: 500;
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000001a;
  }
</style>
