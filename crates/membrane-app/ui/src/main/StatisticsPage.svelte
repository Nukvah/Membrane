<!-- The Statistics page (docs/design/source/statistics-page): replaces the main area like
     Info, content in a centred 880 px column under the glass top bar. The month's total
     against the data cap, its days and the months as stacked bars (download under upload, the
     way the cap counts), all-time totals and the torrents that shared the most. The numbers
     and words come from stats.rs; this only lays them out. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, dragWindow } from "../lib/controls";

  let { onopen }: { onopen: (id: number) => void } = $props();

  type Bar = {
    down: number;
    up: number;
    "has-data": boolean;
    current: boolean;
    label: string;
    "tip-title": string;
    "tip-down": string;
    "tip-up": string;
    "tip-note": string;
  };
  type Top = { id: number; name: string; size: string; uploaded: string; share: number; ratio: string };

  const S = (k: string) => view["StatsData." + k];
  const days = $derived((S("days") ?? []) as Bar[]);
  const months = $derived((S("months") ?? []) as Bar[]);
  const dayTicks = $derived((S("day-ticks") ?? []) as string[]);
  const monthTicks = $derived((S("month-ticks") ?? []) as string[]);
  const top = $derived((S("top") ?? []) as Top[]);
  const capOn = $derived(!!S("cap-on"));
  const current = $derived(S("current") ?? true);
  const range = $derived((S("range") ?? 0) as number);
  const topBy = $derived((S("top-by") ?? 0) as number);
  const monthCap = $derived((S("month-cap") ?? -1) as number);
  const notCounted = $derived((S("not-counted") ?? 0) as number);

  function rangeTo(r: number) {
    set("StatsData.range", r);
    call("StatsData.changed");
  }
  function sortBy(by: number) {
    set("StatsData.top-by", by);
    call("StatsData.changed");
  }

  // The hover card: which chart, which bar, and where (inside the page column).
  let tip: { bar: Bar; x: number; y: number } | null = $state(null);
  let column: HTMLElement | undefined = $state();
  function hover(e: MouseEvent, bar: Bar) {
    if (!bar["has-data"] || !column) return;
    const col = e.currentTarget as HTMLElement;
    const stack = col.querySelector(".stk") as HTMLElement | null;
    const c = column.getBoundingClientRect();
    const r = col.getBoundingClientRect();
    const y = (stack?.getBoundingClientRect().top ?? r.bottom) - c.top - 10;
    const x = Math.max(95, Math.min(c.width - 95, r.left + r.width / 2 - c.left));
    tip = { bar, x, y };
  }
</script>

<section class="page">
  <div class="scroll">
    <div class="col" bind:this={column}>
      <div class="hero">
        <span class="big">{S("total") ?? ""}</span>
        <span class="of">{S("total-note") ?? ""}</span>
        <span class="now">
          <b class="d">↓ {S("down") ?? ""}</b> <span>·</span> <b class="u">↑ {S("up") ?? ""}</b>
          <span>· ratio {S("ratio") ?? ""}</span>
        </span>
      </div>
      {#if capOn}
        <div class="cap">
          <i class="dn" style:width="{(S('cap-down') ?? 0) * 100}%"></i>
          <i class="upp" style:width="{(S('cap-up') ?? 0) * 100}%"></i>
          <i class="pace" style:width="{(S('cap-pace') ?? 0) * 100}%"></i>
        </div>
        <div class="note">
          <span><i class="sw dn"></i>Downloaded</span>
          {#if S("cap-counts-up")}<span><i class="sw upp"></i>Uploaded</span>{/if}
          {#if S("pace")}<span><i class="sw pace"></i>{S("pace")}</span>{/if}
          <span class="r">{S("cap-note")} · <button class="lnk" onclick={() => call("StatsData.cap-settings")}><Icon name="gear" size={13} />Data cap settings</button></span>
        </div>
      {:else}
        <div class="note">
          <span>{S("pace") ?? ""}</span>
          <span class="r">{S("cap-note")} · <button class="lnk" onclick={() => call("StatsData.cap-settings")}><Icon name="gear" size={13} />Set one in Settings</button></span>
        </div>
      {/if}

      <section class="sec">
        <h3>
          <Icon name="chart" size={15} />Day by day
          <span>{S("busiest") && S("busiest") !== "–" ? `busiest ${S("busiest-sub")}, ${S("busiest")}` : (S("busiest-sub") ?? "")}</span>
          <span class="r">{@render legend()}</span>
        </h3>
        {@render chart(days, dayTicks, 14, "days")}
      </section>

      <section class="sec">
        <h3>
          <Icon name="calendar" size={15} />By month
          {#if S("has-past")}
            <span>downloaded and uploaded together, the way the cap counts · click a month to look at it</span>
            <span class="r tabs">
              <button class:on={range === 0} onclick={() => rangeTo(0)}>12 months</button>
              <button class:on={range === 1} onclick={() => rangeTo(1)}>All</button>
            </span>
          {/if}
        </h3>
        {#if S("has-past")}
          {@render chart(months, monthTicks, range === 1 && months.length > 12 ? 14 : 26, "months")}
        {:else}
          <div class="empty">
            <Icon name="chart" size={20} />
            {S("past-note") ?? ""}
            <small>{S("since-note") ?? ""}</small>
          </div>
        {/if}
      </section>

      <section class="sec">
        <h3><Icon name="clock" size={15} />All time<span>everything Membrane has counted on this computer</span></h3>
        <dl class="kv">
          <div><dt>Downloaded</dt><dd>{S("all-down") ?? ""}</dd></div>
          <div><dt>Uploaded</dt><dd>{S("all-up") ?? ""}</dd></div>
          <div><dt>Ratio</dt><dd>{S("all-ratio") ?? ""}</dd></div>
          <div><dt>Torrents added</dt><dd>{S("all-added") ?? ""}</dd></div>
          <div><dt>Finished downloading</dt><dd>{S("all-finished") ?? ""}</dd></div>
          <div><dt>Counting since</dt><dd>{S("all-since") ?? ""}</dd></div>
        </dl>
      </section>

      <section class="sec">
        <h3><Icon name="upload" size={15} />Shared the most<span>torrents in your list, all time · click one to open its Info</span></h3>
        {#if top.length}
          <div class="tbl head">
            <span>Name</span><span class="r">Size</span>
            <button class:on={topBy === 0} onclick={() => sortBy(0)}>Uploaded{#if topBy === 0}<Icon name="chevron-down" size={11} />{/if}</button>
            <button class:on={topBy === 1} onclick={() => sortBy(1)}>Ratio{#if topBy === 1}<Icon name="chevron-down" size={11} />{/if}</button>
            <span></span>
          </div>
          {#each top as t (t.id)}
            <button class="tbl row" onclick={() => onopen(t.id)}>
              <span class="nm">{t.name}</span>
              <span class="v">{t.size}</span>
              <span class="v" class:k={topBy === 0}>{t.uploaded}</span>
              <span class="v" class:k={topBy === 1}>{t.ratio}</span>
              <span class="go"><Icon name="arrow-right-long" size={14} /></span>
              <span class="ln"><i style:width="{Math.min(1, t.share) * 100}%"></i></span>
            </button>
          {/each}
        {:else}
          <p class="none">Nothing uploaded yet.</p>
        {/if}
      </section>

      {#if tip}
        <div class="tip" style:left="{tip.x}px" style:top="{tip.y}px">
          <div class="h">{tip.bar["tip-title"]}<em>{tip.bar["tip-note"]}</em></div>
          <div class="l"><span><i class="sw dn"></i>Downloaded</span><b>{tip.bar["tip-down"]}</b></div>
          <div class="l"><span><i class="sw upp"></i>Uploaded</span><b>{tip.bar["tip-up"]}</b></div>
        </div>
      {/if}
    </div>
  </div>

  <header class="glass top" use:dragWindow>
    <h1>Statistics</h1>
    {#if S("all-since")}<span class="since">since {S("all-since")}</span>{/if}
    <span class="grow"></span>
    {#if !current && months.length}
      <PillButton icon="undo" label="This month" onclick={() => call("StatsData.pick-month", months.length - 1)} />
    {/if}
    <div class="mnav">
      <button aria-label="Month before" disabled={!S("can-prev")} onclick={() => call("StatsData.step", -1)}><Icon name="chevron-left" size={15} /></button>
      <span><Icon name="calendar" size={15} />{S("month-title") ?? ""}</span>
      <button aria-label="Month after" disabled={!S("can-next")} onclick={() => call("StatsData.step", 1)}><Icon name="chevron-right" size={15} /></button>
    </div>
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

{#snippet legend()}
  <span><i class="sw dn"></i>Downloaded</span><span><i class="sw upp"></i>Uploaded</span>
{/snippet}

{#snippet chart(bars: Bar[], ticks: string[], width: number, kind: "days" | "months")}
  <div class="chart" class:tall={kind === "months"}>
    <div class="grid">
      {#each ticks as t, i}
        <div class:base={i === 0} style:bottom="{(i / Math.max(1, ticks.length - 1)) * 100}%"><span>{t}</span></div>
      {/each}
    </div>
    {#if kind === "months" && notCounted > 0}
      <div class="uncounted" style:width="{(notCounted / bars.length) * 100}%"><span>Not counted yet</span></div>
    {/if}
    {#if kind === "months" && monthCap >= 0}
      <div class="capline" style:bottom="{monthCap * 100}%"><span>{S("month-cap-label")}</span></div>
    {/if}
    <div class="cols">
      {#each bars as b, i}
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="c"
          class:future={!b["has-data"]}
          class:today={kind === "days" && b.current}
          class:pick={kind === "months" && b["has-data"]}
          role="presentation"
          onmouseenter={(e) => hover(e, b)}
          onmouseleave={() => (tip = null)}
          onclick={() => kind === "months" && b["has-data"] && call("StatsData.pick-month", i)}
        >
          {#if b["has-data"] && b.down + b.up > 0}
            <span class="stk" style:width="{width}px" style:height="{Math.min(1, b.down + b.up) * 100}%">
              <i class="upp" style:flex-grow={b.up / (b.down + b.up)}></i><i class="dn" style:flex-grow={b.down / (b.down + b.up)}></i>
            </span>
          {/if}
        </div>
      {/each}
    </div>
  </div>
  <div class="xl" class:months={kind === "months"}>
    {#each bars as b}<span class:on={b.current}>{b.label}</span>{/each}
  </div>
{/snippet}

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding-top: var(--bar-height); }
  .scroll::-webkit-scrollbar-track { margin-top: var(--bar-height); }
  .glass {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 10px;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 22px;
    border-bottom: 1px solid var(--line);
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .captions { position: absolute; top: 0; right: 0; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .since { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }
  .grow { flex: 1; }
  .mnav {
    display: flex;
    flex: none;
    align-items: center;
    height: 34px;
    padding: 0 3px;
    border-radius: 17px;
    background: var(--pill);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .mnav button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 14px;
    background: none;
    color: var(--ink-dim);
  }
  .mnav button:hover:not(:disabled) { background: var(--field); color: var(--ink); }
  .mnav button:disabled { opacity: 0.3; }
  .mnav span {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    min-width: 138px;
    font-weight: 500;
    white-space: nowrap;
  }
  .mnav span :global(svg) { color: var(--ink-faint); }

  .col { position: relative; max-width: 880px; margin: 0 auto; padding: 26px 32px 48px; }
  .hero { display: flex; align-items: baseline; gap: 14px; margin-bottom: 12px; }
  .big { font-size: 40px; font-weight: 300; line-height: 1; letter-spacing: -0.5px; }
  .of { color: var(--ink-dim); font-size: 14px; }
  .now { margin-left: auto; font-size: 14px; white-space: nowrap; }
  .now b { font-weight: 500; }
  .now span { color: var(--ink-faint); }
  .d { color: var(--bar-down); }
  .u { color: var(--up); }
  .cap { display: flex; height: 8px; overflow: hidden; border-radius: 4px; background: var(--bar-track); }
  .cap i { flex: none; height: 100%; }
  .dn { background: var(--bar-down); }
  .upp { background: var(--bar-done); }
  .pace { background: repeating-linear-gradient(-45deg, color-mix(in srgb, var(--ink-faint) 38%, transparent) 0 2px, transparent 2px 5px); }
  .note { display: flex; align-items: center; gap: 16px; margin-top: 9px; color: var(--ink-faint); font-size: 12px; }
  .note .r { margin-left: auto; white-space: nowrap; }
  .sw { display: inline-block; width: 9px; height: 9px; margin-right: 6px; border-radius: 2px; vertical-align: -1px; }
  .sw.pace { background: repeating-linear-gradient(-45deg, var(--ink-faint) 0 1.5px, transparent 1.5px 3.5px); }
  .lnk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: inherit;
    vertical-align: -2px;
  }
  .lnk:hover { text-decoration: underline; }

  .sec { margin-top: 36px; }
  h3 { display: flex; align-items: center; gap: 10px; margin: 0 0 12px; font-size: 13.5px; font-weight: 500; }
  h3 > :global(svg) { margin-right: -2px; color: var(--ink-faint); }
  h3 span { color: var(--ink-faint); font-size: 12.5px; font-weight: 400; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  h3 .r { display: flex; flex: none; gap: 14px; align-items: center; margin-left: auto; overflow: visible; }
  .tabs { gap: 2px; }
  .tabs button {
    height: 26px;
    padding: 0 11px;
    border: 0;
    border-radius: 13px;
    background: none;
    color: var(--ink-faint);
    font-size: 12.5px;
  }
  .tabs button.on { background: var(--field); color: var(--ink); font-weight: 500; }

  .chart { position: relative; height: 150px; margin-left: 52px; }
  .chart.tall { height: 170px; }
  .grid { position: absolute; inset: 0; pointer-events: none; }
  .grid div { position: absolute; left: 0; right: 0; border-top: 1px solid var(--line-soft); }
  .grid div.base { border-top-color: var(--line); }
  .grid span { position: absolute; top: -7px; right: calc(100% + 10px); color: var(--ink-faint); font-size: 11.5px; white-space: nowrap; }
  .cols { position: absolute; inset: 0; z-index: 1; display: flex; }
  .c { position: relative; flex: 1; display: flex; align-items: flex-end; justify-content: center; }
  .c.pick { cursor: pointer; }
  .c::before { content: ""; position: absolute; inset: -6px 1px -26px; z-index: -1; border-radius: 7px; background: var(--field); opacity: 0; }
  .c:not(.future):hover::before { opacity: 1; }
  .c.future::after {
    content: "";
    position: absolute;
    bottom: -1px;
    left: 50%;
    width: 3px;
    height: 3px;
    margin-left: -1.5px;
    border-radius: 2px;
    background: var(--bar-track);
  }
  .stk { display: flex; flex-direction: column; gap: 1px; min-height: 2px; overflow: hidden; border-radius: 3px 3px 0 0; }
  .stk i { flex-basis: 0; min-height: 0; }
  .today .stk { position: relative; }
  .today .stk::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(180deg, transparent, var(--shine), transparent) no-repeat;
    background-size: 100% 50%;
    animation: rise 2.2s linear infinite;
  }
  @keyframes rise { from { background-position: 0 160%; } to { background-position: 0 -60%; } }
  @media (prefers-reduced-motion: reduce) { .today .stk::after { display: none; } }
  .xl { display: flex; margin: 8px 0 0 52px; color: var(--ink-faint); font-size: 11.5px; }
  .xl span { flex: 1; min-width: 0; text-align: center; white-space: nowrap; }
  .xl span.on { color: var(--ink); font-weight: 500; }
  .xl.months span.on { text-decoration: underline; text-decoration-thickness: 2px; text-underline-offset: 5px; }
  .capline { position: absolute; left: 0; right: 0; z-index: 2; border-top: 1px dashed color-mix(in srgb, var(--ink-faint) 70%, transparent); pointer-events: none; }
  .capline span { position: absolute; top: -17px; right: 0; padding-left: 6px; background: var(--surface); color: var(--ink-faint); font-size: 11.5px; }
  .uncounted {
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    display: grid;
    place-items: center;
    border-radius: 6px;
    background: repeating-linear-gradient(-45deg, var(--line-soft) 0 1px, transparent 1px 7px);
    color: var(--ink-faint);
    font-size: 12px;
  }
  .uncounted span { padding: 3px 9px; border-radius: 9px; background: var(--surface); }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    height: 150px;
    border-radius: 10px;
    background: var(--field);
    color: var(--ink-dim);
  }
  .empty :global(svg) { margin-bottom: 6px; color: var(--ink-faint); }
  .empty small { color: var(--ink-faint); font-size: 12px; }

  .kv { display: grid; grid-template-columns: 1fr 1fr; column-gap: 48px; margin: 0; }
  .kv div { display: flex; justify-content: space-between; gap: 16px; padding: 10px 0; border-bottom: 1px solid var(--line-soft); font-size: 13px; }
  .kv dt { color: var(--ink-dim); }
  .kv dd { margin: 0; text-align: right; }

  .tbl { display: grid; grid-template-columns: minmax(0, 1fr) 90px 100px 80px 22px; align-items: center; }
  .tbl.head { height: 30px; border-bottom: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; }
  .tbl.head .r { text-align: right; }
  .tbl.head button {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 3px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    font-size: 12px;
  }
  .tbl.head button:hover { color: var(--ink-dim); }
  .tbl.head button.on { color: var(--ink); font-weight: 500; }
  .tbl.row {
    position: relative;
    width: calc(100% + 20px);
    height: 36px;
    margin: 0 -10px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--ink);
    font-size: 13px;
    text-align: left;
  }
  .tbl.row:hover { background: var(--surface-soft); }
  .nm { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .v { color: var(--ink-faint); font-size: 12.5px; text-align: right; }
  .v.k { color: var(--ink); font-weight: 500; }
  .go { justify-self: end; color: var(--ink-faint); opacity: 0; }
  .tbl.row:hover .go { opacity: 1; }
  .ln { position: absolute; right: 10px; bottom: 0; left: 10px; height: 2px; background: var(--line-soft); }
  .ln i { position: absolute; inset: 0 auto 0 0; background: var(--bar-done); }
  .none { margin: 0; color: var(--ink-faint); }

  .tip {
    position: absolute;
    z-index: 4;
    min-width: 170px;
    padding: 9px 12px 10px;
    border-radius: 10px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    font-size: 12.5px;
    white-space: nowrap;
    pointer-events: none;
    transform: translate(-50%, -100%);
  }
  .tip .h { display: flex; gap: 10px; margin-bottom: 6px; color: var(--ink-dim); }
  .tip em { margin-left: auto; color: var(--ink-faint); font-style: normal; }
  .tip .l { display: flex; justify-content: space-between; gap: 18px; margin-top: 3px; }
  .tip b { font-weight: 500; }
  .tip .sw { width: 8px; height: 8px; margin-right: 7px; vertical-align: 0; }
</style>
