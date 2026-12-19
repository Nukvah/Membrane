<!-- The Peers page: replaces the list for one torrent, with the same dense 36 px rows and
     glass top bar as Files. A summary line with country chips to filter, then one row per
     peer: country, address and transport, client, how we found it, how much it has, speeds
     and totals. Peers moving data come first, idle ones under a quiet label. The 2 px line
     under a row is how much that peer has: green for a seed. Click a column name to sort.
     The swarm map sits in a dock under the list (SwarmMap); hovering a row lights its star,
     and a row and its star are picked together. -->
<script lang="ts">
  import { view, call } from "../view.svelte";
  import { CaptionButtons, Icon, Menu, PillButton, dragWindow } from "../lib/controls";
  import Completion from "./Completion.svelte";
  import SwarmMap from "./SwarmMap.svelte";

  let { title, onback }: { title: string; onback: () => void } = $props();

  /** The swarm map over the whole page, and the peer picked in the table or on the map. */
  let full = $state(false);
  let picked: string | null = $state(null);
  /** The row whose star the mouse is on, and the star of the row under the mouse. */
  let lit: string | null = $state(null);
  let hot: string | null = $state(null);
  const folded = $derived(!!view["DetailData.swarm-folded"]);
  let scroller: HTMLDivElement | undefined = $state();

  // A star clicked on the map brings its row into view.
  $effect(() => {
    const a = picked;
    if (!a || full || !scroller) return;
    const row = [...scroller.querySelectorAll<HTMLElement>(".row")].find((r) => r.dataset.address === a);
    row?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  });

  type Peer = {
    flag: string;
    country: string;
    address: string;
    transport: string;
    client: string;
    source: string;
    incoming: boolean;
    progress: number;
    has: string;
    seed: boolean;
    down: string;
    up: string;
    "down-total": string;
    "up-total": string;
    "down-idle": boolean;
    "up-idle": boolean;
    idle: boolean;
    /** A web seed (BEP 19/17): an HTTP server, shown with a globe in place of a flag. */
    web?: boolean;
  };
  type Chip = { code: string; flag: string; count: number };

  // Sort keys as detail_view.rs numbers them (PEER_DOWN…PEER_TOTALS).
  const columns: { label: string; key: number; right?: boolean }[] = [
    { label: "Country", key: 4 },
    { label: "Address", key: 5 },
    { label: "Client", key: 3 },
    { label: "Found via", key: 6 },
    { label: "Has", key: 2, right: true },
    { label: "Download", key: 0, right: true },
    { label: "Upload", key: 1, right: true },
    { label: "Got · Sent", key: 7, right: true },
  ];

  const peers = $derived((view["DetailData.peers"] ?? []) as Peer[]);
  const moving = $derived(peers.filter((p) => !p.idle));
  const idle = $derived(peers.filter((p) => p.idle));
  const chips = $derived((view["DetailData.countries"] ?? []) as Chip[]);
  const more = $derived((view["DetailData.more-countries"] ?? []) as Chip[]);
  const filter = $derived((view["DetailData.country-filter"] ?? -1) as number);
  const sortKey = $derived((view["DetailData.peer-sort"] ?? 0) as number);
  const desc = $derived(!!view["DetailData.peer-desc"]);

  let moreButton: HTMLButtonElement | undefined = $state();
  let moreOpen = $state(false);

  function sortBy(key: number) {
    if (key === sortKey) call("DetailData.peer-sort-order", !desc);
    else call("DetailData.peer-sort-pick", key);
  }

  /** Picking the chosen country again clears the filter. */
  function pick(i: number) {
    call("DetailData.country-picked", i);
  }
</script>

<section class="page" class:folded>
  <div class="scroll" bind:this={scroller}>
    <div class="sum">
      <b>{view["DetailData.peer-head"] ?? ""}</b>
      <span class="note">{view["DetailData.peer-note"] ?? ""}</span>
      <span class="grow"></span>
      {#if chips.length}
        <div class="chips">
          <button class="chip" class:on={filter < 0} onclick={() => filter >= 0 && pick(filter)}>All</button>
          {#each chips as c, i (c.code)}
            <button class="chip" class:on={filter === i} onclick={() => pick(i)}>
              {#if c.flag}<img class="flag" src={c.flag} alt="" />{/if}{c.code} <span class="n">{c.count}</span>
            </button>
          {/each}
          {#if more.length}
            <button class="chip" bind:this={moreButton} onclick={() => (moreOpen = !moreOpen)}>
              +{view["DetailData.more-count"] ?? ""} more
            </button>
          {/if}
        </div>
      {/if}
    </div>

    <div class="head grid">
      {#each columns as c (c.key)}
        <button class:r={c.right} class:on={c.key === sortKey} onclick={() => sortBy(c.key)}>
          {c.label}
          {#if c.key === sortKey}<Icon name={desc ? "chevron-down" : "chevron-up"} size={11} />{/if}
        </button>
      {/each}
    </div>

    {#each moving as p}{@render row(p)}{/each}
    {#if idle.length}<div class="label">Idle</div>{/if}
    {#each idle as p}{@render row(p)}{/each}
    {#if !peers.length}
      <p class="empty">{view["DetailData.live"] ? "No peers connected yet" : "Peers show up while the torrent runs"}</p>
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Peers</h1>
      <span>{title}</span>
    </div>
    <Completion />
    <div class="captions"><CaptionButtons /></div>
  </header>

  <SwarmMap {title} bind:full bind:selected={picked} {hot} onhover={(a) => (lit = a)} />
</section>

{#snippet row(p: Peer)}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div
    class="row grid"
    class:lit={lit === p.address}
    class:picked={picked === p.address}
    data-address={p.address}
    onmouseenter={() => (hot = p.address)}
    onmouseleave={() => hot === p.address && (hot = null)}
    onclick={() => (picked = picked === p.address ? null : p.address)}
  >
    {#if p.web}
      <span class="cc web"><Icon name="globe" size={15} />Web</span>
    {:else}
      <span class="cc">{#if p.flag}<img class="flag" src={p.flag} alt="" />{:else}<i class="flag none"></i>{/if}{p.country || "–"}</span>
    {/if}
    <span class="addr">{p.address}<small>{p.transport}</small></span>
    <span class="client" class:web={p.web}>{p.client}</span>
    <span class="src" class:in={p.incoming}>
      {#if p.incoming}<Icon name="arrow-in" size={13} />{/if}{p.source}
    </span>
    <span class="r has" class:seed={p.seed}>{p.has}</span>
    <span class="r spd" class:down={!p["down-idle"]}>{p["down-idle"] ? "–" : "↓ " + p.down}</span>
    <span class="r spd" class:up={!p["up-idle"]}>{p["up-idle"] ? "–" : "↑ " + p.up}</span>
    <span class="r tot">{p["down-total"]} · {p["up-total"]}</span>
    <span class="line" class:seed={p.seed}><i style:width="{Math.min(1, p.progress) * 100}%"></i></span>
  </div>
{/snippet}

{#if moreOpen && moreButton}
  <Menu
    anchor={moreButton}
    items={more.map((c, i) => ({ label: `${c.code}  ${c.count}`, strong: filter === chips.length + i }))}
    onpick={(i) => {
      moreOpen = false;
      pick(chips.length + i);
    }}
    onclose={() => (moreOpen = false)}
  />
{/if}

<style>
  .cc.web { color: var(--ink-dim); }
  .cc.web :global(svg) { flex: none; color: var(--accent); }
  .client.web { color: var(--ink-faint); font-style: normal; }
  /* The rows scroll under the glass top bar, as in the torrent list. */
  .page {
    --swarm-dock: 232px;
    --swarm-strip: 40px;
    position: relative;
    flex: 1;
    min-width: 0;
    overflow: hidden;
  }
  /* The list ends where the dock starts. */
  .scroll {
    position: absolute;
    inset: 0 0 var(--swarm-dock);
    overflow-y: auto;
    padding: var(--bar-height) 0 16px;
  }
  .folded .scroll { bottom: var(--swarm-strip); }
  .scroll::-webkit-scrollbar-track { margin-top: var(--bar-height); }
  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .top {
    top: 0;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 14px;
    border-bottom: 1px solid var(--line);
  }
  .captions { position: absolute; top: 0; right: 0; }
  .title { display: flex; flex-direction: column; min-width: 0; line-height: 1.3; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }

  .sum { display: flex; align-items: center; gap: 14px; min-height: 64px; padding: 12px 24px 8px; }
  .sum b { flex: none; font-size: 13.5px; font-weight: 500; }
  .note { min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }
  .chips { display: flex; flex: none; gap: 6px; }
  .chip {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 10px;
    border: 0;
    border-radius: 13px;
    background: var(--field);
    color: var(--ink-dim);
    font-size: 12px;
    white-space: nowrap;
  }
  .chip:hover { color: var(--ink); }
  .chip.on { background: var(--ink); color: var(--surface); font-weight: 500; }
  .chip .flag { width: 15px; height: 11px; }

  .grid {
    display: grid;
    grid-template-columns: 62px minmax(0, 1.25fr) minmax(0, 0.9fr) 104px 64px 92px 92px 132px;
    align-items: center;
    padding: 0 24px;
  }
  .head { height: 32px; border-bottom: 1px solid var(--line); }
  .head button {
    display: flex;
    align-items: center;
    gap: 3px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    font-size: 12px;
    white-space: nowrap;
  }
  .head button:hover { color: var(--ink-dim); }
  .head button.r { justify-content: flex-end; }
  .head button.on { color: var(--ink); font-weight: 500; }
  .r { text-align: right; }

  .row { position: relative; height: 36px; font-size: 13px; }
  .row:hover, .row.lit { background: var(--surface-soft); }
  .row.picked { background: var(--row-selected); }
  .cc { display: flex; align-items: center; gap: 8px; color: var(--ink-faint); font-size: 12px; }
  .flag {
    display: block;
    flex: none;
    width: 18px;
    height: 13px;
    border-radius: 2.5px;
    object-fit: cover;
    box-shadow: 0 0 0 1px #0000001A;
  }
  .flag.none { background: var(--field); box-shadow: none; }
  .addr, .client { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding-right: 12px; user-select: text; }
  .addr small { margin-left: 6px; color: var(--ink-faint); font-size: 12px; }
  .client { color: var(--ink-dim); }
  .src { display: flex; align-items: center; gap: 4px; color: var(--ink-dim); font-size: 12.5px; white-space: nowrap; }
  .src.in { color: var(--ink); }
  .has { color: var(--ink-faint); }
  .has.seed { color: var(--up); }
  .spd { color: var(--ink-faint); white-space: nowrap; }
  .spd.down { color: var(--ink); font-weight: 500; }
  .spd.up { color: var(--up); }
  .tot { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }
  .line { position: absolute; right: 24px; bottom: 0; left: 24px; height: 2px; background: var(--bar-track); }
  .line i { position: absolute; inset: 0 auto 0 0; background: var(--bar-paused); }
  .line.seed i { background: var(--bar-done); }

  .label {
    display: flex;
    align-items: flex-end;
    height: 40px;
    padding: 0 24px 6px;
    border-bottom: 1px solid var(--line-soft);
    color: var(--ink-faint);
    font-size: 12px;
  }
  .empty { margin: 80px 0; color: var(--ink-faint); text-align: center; }
</style>
