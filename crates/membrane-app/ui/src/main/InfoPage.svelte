<!-- The Info page: replaces the list for one torrent, under the same glass top bar as Files
     and Peers, with its content in a centred column of up to 880 px. The percentage and
     speeds, the pieces bar (every piece you have in green at its place, arriving ones blue),
     then the speed of the last 10 minutes beside the Piece map card, then Details.
     The Piece map card is the whole torrent on a fixed 42 × 16 grid, so it looks the same for
     any torrent; it fills live, and a click opens the Piece map page with every piece. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, VersionTag, dragWindow } from "../lib/controls";
  import Completion from "./Completion.svelte";
  import PieceGrid from "./PieceGrid.svelte";

  let { title, onback, onpieces }: { title: string; onback: () => void; onpieces: () => void } =
    $props();

  type Dot = { state: number; fill: number };
  type Info = {
    percent: string;
    done: string;
    down: string;
    up: string;
    "down-idle": boolean;
    "up-idle": boolean;
    left: string;
    size: string;
    uploaded: string;
    ratio: string;
    peers: string;
    availability: string;
    pieces: string;
    added: string;
    completed: string;
    save: string;
    private: string;
    hash: string;
    /** The v2 info hash (SHA-256, 64 hex) of a v2 or hybrid torrent, else empty. */
    "hash-v2": string;
    /** "v1", "v2" or "hybrid". */
    version: string;
    "map-note": string;
  };

  /** Squares on the Piece map card: 42 across, 16 down. */
  const COLS = 42;
  const CELLS = COLS * 16;

  const dots = $derived((view["DetailData.dots"] ?? []) as Dot[]);
  const info = $derived((view["DetailData.info"] ?? {}) as Partial<Info>);
  // detail_view.rs pieces(): 1 done, 2 just done, 3 arriving, 4 partly there, 0 missing.
  const have = (d: Dot) => d.state === 1 || d.state === 2;

  /** The pieces bar as runs: neighbouring cells of one kind merge into one stripe. */
  const runs = $derived.by(() => {
    const out: { x: number; w: number; kind: "have" | "arriving" | "part"; fill: number }[] = [];
    dots.forEach((d, i) => {
      const kind = d.state === 3 ? "arriving" : have(d) ? "have" : d.fill > 0 ? "part" : null;
      if (!kind) return;
      const last = out[out.length - 1];
      if (last && last.kind === kind && kind !== "part" && last.x + last.w === i) last.w++;
      else out.push({ x: i, w: 1, kind, fill: d.fill });
    });
    return out;
  });

  /** How far back the speed chart goes; detail_view.rs SPEED_SPANS. */
  const spans = [
    { secs: 60, label: "1 min", note: "last minute" },
    { secs: 300, label: "5 min", note: "last 5 minutes" },
    { secs: 900, label: "15 min", note: "last 15 minutes" },
  ];
  const span = $derived((view["DetailData.speed-span"] ?? 60) as number);

  let chartWidth = $state(0);
  const chartHeight = 132;
  $effect(() => {
    if (chartWidth > 0) {
      set("DetailData.chart-width", Math.round(chartWidth));
      set("DetailData.chart-height", chartHeight);
    }
  });

  onMount(() => {
    set("DetailData.pieces-capacity", CELLS);
  });

  /** Which Copy link just copied, so it reads "Copied" for a moment. */
  let copied = $state("");
  async function copy(what: string, text: string | undefined) {
    if (!text) return;
    await navigator.clipboard.writeText(text);
    copied = what;
    setTimeout(() => (copied = copied === what ? "" : copied), 1500);
  }
  /** The magnet link with both hashes ("both"), or only one ("v1", "v2"). */
  async function copyMagnet(which: string) {
    copy(`magnet-${which}`, (await call("DetailData.magnet-link", which)) as string);
  }
  const short = (h: string | undefined) => (h ? `${h.slice(0, 4)}…${h.slice(-4)}` : "–");
  const version = $derived(info.version ?? "v1");
  const versionText = $derived(
    version === "hybrid" ? "Hybrid · v1 and v2" : version === "v2" ? "v2 only" : "v1",
  );
</script>

<section class="page">
  <div class="scroll">
    <div class="col">
      <div class="hero">
        <span class="big">{info.percent ?? ""}</span>
        <span class="of">{info.done ?? ""}</span>
        <span class="now">
          {#if !info["down-idle"]}<b>↓ {info.down}</b> <span class="faint">·</span>{/if}
          <span class="faint">{info.left ?? ""}</span>
          {#if !info["up-idle"]}<span class="faint">·</span> <span class="up">↑ {info.up}</span>{/if}
        </span>
      </div>

      <svg class="pbar" viewBox="0 0 {Math.max(1, dots.length)} 10" preserveAspectRatio="none" aria-hidden="true">
        {#each runs as r (r.x)}
          <rect
            x={r.x}
            width={r.w}
            height="10"
            class={r.kind}
            style:opacity={r.kind === "part" ? 0.25 + 0.6 * r.fill : 1}
          />
        {/each}
      </svg>
      <div class="legend">
        <span><i class="have"></i>Have</span>
        <span><i class="arriving"></i>Downloading now</span>
        <span><i></i>Missing</span>
        <span class="grow"></span>
        <span>{view["DetailData.pieces-summary"] ?? ""} pieces</span>
      </div>

      <div class="split">
        <div>
          <h3>
            Speed<span>{spans.find((s) => s.secs === span)?.note ?? ""}</span>
            <span class="r spans" role="radiogroup" aria-label="Speed history">
              {#each spans as s (s.secs)}
                <button role="radio" aria-checked={s.secs === span} class:on={s.secs === span}
                  onclick={() => call("DetailData.speed-span-picked", s.secs)}>{s.label}</button>
              {/each}
            </span>
          </h3>
          <div class="chart" bind:clientWidth={chartWidth}>
            <svg viewBox="0 0 {Math.max(1, Math.round(chartWidth))} {chartHeight}" aria-hidden="true">
              <path class="area" d={view["DetailData.down-area"] ?? ""} />
              <path class="limit" d={view["DetailData.down-limit-line"] ?? ""} />
              <path class="limit uplimit" d={view["DetailData.up-limit-line"] ?? ""} />
              <path class="dl" d={view["DetailData.down-line"] ?? ""} />
              <path class="ul" d={view["DetailData.up-line"] ?? ""} />
            </svg>
          </div>
        </div>
        <div>
          <h3>Piece map<span>{info["map-note"] ?? ""}</span></h3>
          <button class="map" onclick={onpieces} aria-label="Open the piece map">
            <PieceGrid {dots} cols={COLS} />
            <span class="go">All pieces <Icon name="arrow-right-long" size={13} /></span>
          </button>
        </div>
      </div>

      <h3 class="details">Details</h3>
      <dl class="kv">
        <div><dt>Size</dt><dd>{info.size ?? "–"}</dd></div>
        <div><dt>Uploaded</dt><dd>{info.uploaded ?? "–"}</dd></div>
        <div><dt>Ratio</dt><dd>{info.ratio ?? "–"}</dd></div>
        <div><dt>Peers</dt><dd>{info.peers ?? "–"}</dd></div>
        <div><dt>Availability</dt><dd>{info.availability ?? "–"}</dd></div>
        <div><dt>Pieces</dt><dd>{info.pieces ?? "–"}</dd></div>
        <div><dt>Added</dt><dd>{info.added ?? "–"}</dd></div>
        <div><dt>Completed</dt><dd>{info.completed ?? "–"}</dd></div>
        <div>
          <dt>Save to</dt>
          <dd><span class="path" title={info.save}>{info.save ?? ""}</span><button class="lnk" onclick={() => call("open-folder-selected")}>Open</button></dd>
        </div>
        <div><dt>Private</dt><dd>{info.private ?? "–"}</dd></div>
        <div><dt>BitTorrent version</dt><dd>{versionText}</dd></div>
        {#if version !== "v2"}
          <div>
            <dt>Info hash{version === "hybrid" ? " v1" : ""}</dt>
            <dd><span class="mono" title={info.hash}>{short(info.hash)}</span><button class="lnk" onclick={() => copy("v1", info.hash)}>{copied === "v1" ? "Copied" : "Copy"}</button></dd>
          </div>
        {/if}
        {#if version !== "v1"}
          <div>
            <dt>Info hash v2</dt>
            <dd><span class="mono" title={info["hash-v2"]}>{short(info["hash-v2"])}</span><button class="lnk" onclick={() => copy("v2", info["hash-v2"])}>{copied === "v2" ? "Copied" : "Copy"}</button></dd>
          </div>
        {/if}
        <div>
          <dt>Magnet link</dt>
          <dd>
            {#if version === "hybrid"}
              <button class="lnk first" title="Works with every client" onclick={() => copyMagnet("both")}>{copied === "magnet-both" ? "Copied" : "Copy"}</button>
              <span class="faint sep">·</span>
              <button class="lnk quiet" title="For clients that only know v1" onclick={() => copyMagnet("v1")}>{copied === "magnet-v1" ? "Copied" : "v1 only"}</button>
              <span class="faint sep">·</span>
              <button class="lnk quiet" title="Only the v2 hash" onclick={() => copyMagnet("v2")}>{copied === "magnet-v2" ? "Copied" : "v2 only"}</button>
            {:else}
              <button class="lnk first" onclick={() => copyMagnet("both")}>{copied === "magnet-both" ? "Copied" : "Copy"}</button>
            {/if}
          </dd>
        </div>
      </dl>
    </div>
  </div>

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Info{#if info.version}<VersionTag version={info.version} />{/if}</h1>
      <span>{title}</span>
    </div>
    <Completion />
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: var(--bar-height) 0 24px;
  }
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
  h1 { display: flex; align-items: center; gap: 8px; margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }

  .col { max-width: 880px; margin: 0 auto; padding: 26px 32px 16px; }
  .hero { display: flex; align-items: baseline; gap: 14px; margin-bottom: 12px; white-space: nowrap; }
  .big { font-size: 40px; font-weight: 300; line-height: 1; letter-spacing: -0.5px; }
  .of { color: var(--ink-dim); font-size: 14px; }
  .now { margin-left: auto; font-size: 14px; }
  .now b { font-weight: 500; }
  .faint { color: var(--ink-faint); }
  .up { color: var(--up); }
  .down { color: var(--bar-down); }

  .pbar { display: block; width: 100%; height: 8px; border-radius: 4px; background: var(--bar-track); }
  .pbar rect { fill: var(--bar-done); }
  .pbar rect.arriving { fill: var(--bar-down); }
  .legend { display: flex; gap: 16px; margin-top: 9px; color: var(--ink-faint); font-size: 12px; }
  .legend i { display: inline-block; width: 9px; height: 9px; margin-right: 6px; border-radius: 2px; background: var(--bar-track); vertical-align: -1px; }
  .legend i.have { background: var(--bar-done); }
  .legend i.arriving { background: var(--bar-down); }

  h3 { display: flex; align-items: baseline; gap: 10px; margin: 0 0 12px; font-size: 13.5px; font-weight: 500; }
  h3 span { color: var(--ink-faint); font-size: 12.5px; font-weight: 400; }
  h3 .r { display: flex; align-self: center; gap: 16px; margin-left: auto; }
  .spans { gap: 2px; }
  .spans button {
    height: 22px;
    padding: 0 8px;
    border: 0;
    border-radius: 11px;
    background: none;
    color: var(--ink-faint);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }
  .spans button:hover { color: var(--ink); }
  .spans button.on { background: var(--field); color: var(--ink); font-weight: 500; }

  .split { display: grid; grid-template-columns: 1.4fr 1fr; gap: 36px; margin-top: 34px; }
  .chart { height: 132px; }
  .chart svg { display: block; width: 100%; height: 100%; overflow: visible; }
  .area { fill: var(--bar-down); opacity: 0.1; }
  .dl, .ul, .limit { fill: none; stroke-linejoin: round; }
  .dl { stroke: var(--bar-down); stroke-width: 1.8; }
  .ul { stroke: var(--up); stroke-width: 1.5; }
  .limit { stroke: var(--bar-down); stroke-width: 1; opacity: 0.5; }
  .uplimit { stroke: var(--up); }

  .map {
    position: relative;
    display: block;
    width: 100%;
    padding: 8px;
    border: 0;
    border-radius: 10px;
    background: none;
    box-shadow: inset 0 0 0 1px var(--line);
    cursor: pointer;
  }
  .map:hover, .map:focus-visible { box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow); outline: none; }
  .go {
    position: absolute;
    right: 8px;
    bottom: 8px;
    display: flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px 0 11px;
    border-radius: 13px;
    background: var(--pill);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    color: var(--ink);
    font-size: 12px;
    font-weight: 500;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .map:hover .go, .map:focus-visible .go { opacity: 1; }

  .details { margin-top: 34px; }
  .kv { display: grid; grid-template-columns: 1fr 1fr; column-gap: 48px; margin: 0; }
  .kv div { display: flex; justify-content: space-between; gap: 16px; min-width: 0; padding: 10px 0; border-bottom: 1px solid var(--line-soft); font-size: 13px; }
  .kv dt { flex: none; color: var(--ink-dim); }
  .kv dd { display: flex; min-width: 0; margin: 0; text-align: right; white-space: nowrap; }
  .path { overflow: hidden; text-overflow: ellipsis; user-select: text; }
  .mono { color: var(--ink-dim); font-family: "Roboto Mono", ui-monospace, monospace; font-size: 12px; user-select: text; }
  .lnk { flex: none; margin-left: 8px; padding: 0; border: 0; background: none; color: var(--accent); font: inherit; cursor: pointer; }
  .lnk:hover { text-decoration: underline; }
  .lnk.first { margin-left: 0; }
  .lnk.quiet { margin-left: 0; color: var(--ink-dim); }
  .sep { margin: 0 6px; }

</style>
