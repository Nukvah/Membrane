<!-- The search field's menu: search names, or filter by save folder (with a heart that
     makes it a favourite, shown in the sidebar), tracker (a lock for private ones) and when
     it was added. Counts are how many torrents in this view each would leave. -->
<script lang="ts" module>
  export type FilterItem = {
    kind: "name" | "folder" | "tracker";
    value: string;
    label: string;
    detail?: string;
    count: number;
    on?: boolean;
    /** A favourite folder; a private tracker. */
    flag?: boolean;
  };
</script>

<script lang="ts">
  import { Icon } from "../lib/controls";
  import ListPopover from "./ListPopover.svelte";
  import Marked from "./Marked.svelte";

  let {
    anchor,
    q,
    items,
    kb,
    added,
    viewName,
    onpick,
    onadded,
    onfavorite,
    onclose,
  }: {
    anchor: HTMLElement;
    q: string;
    items: FilterItem[];
    kb: number;
    added: number;
    viewName: string;
    onpick: (it: FilterItem) => void;
    onadded: (i: number) => void;
    onfavorite: (folder: string) => void;
    onclose: () => void;
  } = $props();

  const names = $derived(items.filter((i) => i.kind === "name"));
  const folders = $derived(items.filter((i) => i.kind === "folder"));
  const trackers = $derived(items.filter((i) => i.kind === "tracker"));
  const idx = (it: FilterItem) => items.indexOf(it);
</script>

<ListPopover {anchor} width={340} {onclose}>
  <div class="ph"><Icon name="search" size={16} />{q ? "Search" : "Filter"}<small>in {viewName}</small></div>
  {#each names as it}
    <button class="opt" class:kb={q && kb === idx(it)} onclick={() => onpick(it)}>
      <Icon name="search" size={16} />
      <span class="lb">Names with “{it.label}”</span>
      <span class="h">{it.count}</span>
      <span class="kbd">Enter</span>
    </button>
  {/each}
  {#if folders.length}
    <div class="sub">
      <Icon name="folder" size={14} />Save folder
      <small><span class="fav"><Icon name="heart" size={12} /></span>shows it in the sidebar</small>
    </div>
    {#each folders as it}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <div class="opt" role="option" tabindex="-1" aria-selected={it.on} class:on={it.on} class:kb={q && kb === idx(it)} onclick={() => onpick(it)}>
        <Icon name="folder" size={16} />
        <span class="lb"><Marked text={it.label} {q} /><small><Marked text={it.detail ?? ""} {q} /></small></span>
        <span class="h">{it.count}</span>
        <button
          class="heart"
          class:fav={it.flag}
          title={it.flag ? "Remove from favourites" : "Add to favourites"}
          onclick={(e) => {
            e.stopPropagation();
            onfavorite(it.value);
          }}><Icon name="heart" size={15} /></button>
      </div>
    {/each}
  {/if}
  {#if trackers.length}
    <div class="sub"><Icon name="globe" size={14} />Tracker</div>
    {#each trackers as it}
      <button class="opt" class:on={it.on} class:kb={q && kb === idx(it)} onclick={() => onpick(it)}>
        <Icon name={it.flag ? "lock" : "globe"} size={16} />
        <span class="lb"><Marked text={it.label} {q} />{#if it.flag}<small>private</small>{/if}</span>
        <span class="h">{it.count}</span>
      </button>
    {/each}
  {/if}
  {#if !q}
    <div class="sub"><Icon name="calendar" size={14} />Added</div>
    <div class="when">
      {#each ["Today", "This week", "This month"] as l, i}
        <button class:on={added === i} onclick={() => onadded(i)}><Icon name="calendar" size={14} />{l}</button>
      {/each}
    </div>
  {/if}
  <div class="note">
    <Icon name="info" size={14} />
    <span>Type to search names, folders and trackers. Picked filters show as chips over the list; Backspace removes the last one.</span>
  </div>
</ListPopover>

<style>
  .kbd { padding: 1px 6px; border-radius: 5px; color: var(--ink-faint); font-size: 11px; box-shadow: inset 0 0 0 1px var(--line); }
  .heart {
    display: grid; place-items: center; width: 26px; height: 26px;
    border: 0; border-radius: 7px; background: none; color: var(--ink-faint);
  }
  .heart:hover { background: var(--surface); }
  .fav, .heart.fav { color: #E11D48; }
  .fav :global(svg), .heart.fav :global(svg) { fill: #FDE2E7; }
  :global([data-theme="dark"]) .fav, :global([data-theme="dark"]) .heart.fav { color: #FB7185; }
  :global([data-theme="dark"]) .fav :global(svg), :global([data-theme="dark"]) .heart.fav :global(svg) { fill: #4C1D2A; }
  .fav { display: inline-flex; }
  .when { display: flex; gap: 6px; padding: 2px 8px 4px; }
  .when button {
    display: flex; align-items: center; gap: 6px; height: 28px; padding: 0 11px 0 9px;
    border: 0; border-radius: 14px; background: var(--field); color: var(--ink-dim); font-weight: 400;
  }
  .when button.on { background: var(--row-icon-selected); color: var(--accent); font-weight: 500; }
</style>
