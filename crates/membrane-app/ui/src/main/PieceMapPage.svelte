<!-- The Piece map page: every piece of the torrent as a 10 px square, in order, under a
     heading for its file (name, size, piece count, percentage); a piece that spans two files
     shows under both. Have green, arriving now blue (breathing), rare orange (missing, and
     only one connected peer has it), missing grey, skipped hatched. Hover a square for its
     number, state, file and how many connected peers have it.

     A torrent can have tens of thousands of pieces and files, so the map is drawn on one
     canvas, and only the part on screen. The app says where everything goes and sends only
     the files and pieces around that part (piece_map.rs). -->
<script lang="ts">
  import { onMount } from "svelte";
  import { call, view } from "../view.svelte";
  import { CaptionButtons, PillButton, dragWindow } from "../lib/controls";
  import Completion from "./Completion.svelte";

  let { title, onback }: { title: string; onback: () => void } = $props();

  type PieceFile = {
    name: string;
    size: string;
    first: number;
    count: number;
    skipped: boolean;
    percent: number;
    y: number;
  };
  type PieceMap = {
    files: PieceFile[];
    /** The piece `states` and `peers` start at. */
    first: number;
    states: string;
    peers: string;
    /** Squares in a row, 0 until the app answered. */
    "per-row": number;
    /** Of the whole map, in px. */
    height: number;
  };

  // PITCH and HEAD as in piece_map.rs.
  const SQUARE = 10;
  const PITCH = 12;
  const HEAD = 36;
  const PAD = 24;

  // detail_view.rs piece_strings: '1' have, '2' arriving, '3' rare, '0' missing, '4' skipped;
  // peers as '0' + count, 'z' for 74 or more.
  const map = $derived(view["DetailData.piece-map"] as PieceMap | undefined);
  const files = $derived(map?.files ?? []);
  const perRow = $derived(map?.["per-row"] || 1);
  const stateOf = (piece: number) => map?.states[piece - map.first] ?? "0";
  const live = $derived(((view["DetailData.info"] ?? {})["peers-live"] ?? 0) as number);

  let scroller: HTMLDivElement | undefined = $state();
  let area: HTMLDivElement | undefined = $state();
  let canvas: HTMLCanvasElement | undefined = $state();
  let width = $state(0);
  let viewH = $state(0);
  let scrollTop = $state(0);
  /** The square under the mouse: x in the canvas, y in the map, cx and cy its corner in the window,
   *  and the page's box in the window (the tooltip stays in it, off the torrent bar). */
  let hover:
    | { piece: number; name: string; x: number; y: number; cx: number; cy: number; box: DOMRect }
    | undefined = $state();
  /** The tooltip's size, measured once it shows, so it can be kept inside the window. */
  let tipW = $state(0);
  let tipH = $state(0);

  /** Where the area starts in the scroll box's content, in px. */
  function areaTop(): number {
    if (!area || !scroller) return 0;
    return area.getBoundingClientRect().top - scroller.getBoundingClientRect().top + scroller.scrollTop;
  }

  // Ask for the part on screen and a screen's height more on both sides, in steps of half a
  // screen, so scrolling doesn't ask at every pixel.
  let asked = "";
  $effect(() => {
    if (!width || !viewH) return;
    const fits = Math.max(1, Math.floor((width - 2 * PAD + (PITCH - SQUARE)) / PITCH));
    const step = Math.max(1, Math.ceil(viewH / 2));
    const from = Math.max(0, Math.floor((scrollTop - areaTop()) / step) - 2) * step;
    const span = 7 * step;
    const key = `${from} ${span} ${fits}`;
    if (key !== asked) {
      asked = key;
      call("DetailData.pieces-window", from, span, fits);
    }
  });
  onMount(() => () => call("DetailData.pieces-window", 0, 0, 0));

  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

  function colours() {
    const cs = getComputedStyle(canvas!);
    const v = (n: string) => cs.getPropertyValue(n).trim();
    return {
      have: v("--bar-done"),
      arriving: v("--bar-down"),
      rare: v("--warn"),
      missing: v("--bar-track"),
      ink: v("--ink"),
      faint: v("--ink-faint"),
      font: cs.fontFamily,
    };
  }

  /** Draws what is on screen; true while a square on screen is arriving (it breathes). */
  function draw(t: number): boolean {
    if (!canvas || !area || !width) return false;
    const dpr = window.devicePixelRatio || 1;
    const h = viewH;
    if (canvas.width !== Math.round(width * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const cx = canvas.getContext("2d")!;
    cx.setTransform(dpr, 0, 0, dpr, 0, 0);
    cx.clearRect(0, 0, width, h);
    const C = colours();
    // Squares start on a whole device pixel and are a whole number of them wide, so at a
    // display scale like 125 % they all come out the same size.
    const snap = (v: number) => Math.round(v * dpr) / dpr;
    const side = Math.round(SQUARE * dpr) / dpr;
    // Map px on screen: from here to here + h.
    const from = scrollTop - areaTop();
    let breathing = false;
    for (const f of files) {
      const y = f.y - from;
      if (y > h) break;
      if (y + HEAD > 0) {
        cx.textBaseline = "alphabetic";
        cx.font = `400 13px ${C.font}`;
        cx.fillStyle = f.skipped ? C.faint : C.ink;
        cx.textAlign = "left";
        const name = f.name;
        const right = f.skipped ? "Skipped" : `${f.percent}%`;
        cx.font = `400 12.5px ${C.font}`;
        const rw = cx.measureText(right).width;
        const meta = `${f.size} · ${f.count.toLocaleString("en")} ${f.count === 1 ? "piece" : "pieces"}`;
        const mw = cx.measureText(meta).width;
        cx.font = `400 13px ${C.font}`;
        const room = width - 2 * PAD - rw - mw - 32;
        cx.fillText(fit(cx, name, room), PAD, y + HEAD - 12);
        const nw = Math.min(cx.measureText(name).width, room);
        cx.font = `400 12.5px ${C.font}`;
        cx.fillStyle = C.faint;
        cx.fillText(meta, PAD + nw + 10, y + HEAD - 12);
        cx.textAlign = "right";
        cx.fillText(right, width - PAD, y + HEAD - 12);
      }
      const squares = y + HEAD;
      const above = Math.max(0, Math.floor(-squares / PITCH));
      const below = Math.ceil((h - squares) / PITCH);
      const end = Math.min(f.count, below * perRow);
      for (let n = above * perRow; n < end; n++) {
        const k = f.first + n;
        const x = snap(PAD + (n % perRow) * PITCH);
        const top = snap(squares + Math.floor(n / perRow) * PITCH);
        const s = stateOf(k);
        cx.globalAlpha = 1;
        if (s === "4") {
          hatch(cx, x, top, side, C.missing);
          continue;
        }
        if (s === "2") {
          breathing = true;
          if (!reduce.matches) cx.globalAlpha = 0.72 + 0.28 * Math.cos(t / 255 + (k % 7) * 0.9);
        }
        cx.fillStyle = s === "1" ? C.have : s === "2" ? C.arriving : s === "3" ? C.rare : C.missing;
        cx.beginPath();
        cx.roundRect(x, top, side, side, 2);
        cx.fill();
      }
    }
    cx.globalAlpha = 1;
    if (hover) {
      cx.strokeStyle = C.ink;
      cx.lineWidth = 1.5;
      cx.beginPath();
      cx.roundRect(hover.x - 1.5, hover.y - from - 1.5, SQUARE + 3, SQUARE + 3, 3);
      cx.stroke();
    }
    return breathing;
  }

  function fit(cx: CanvasRenderingContext2D, text: string, room: number): string {
    if (cx.measureText(text).width <= room) return text;
    let lo = 0;
    let hi = text.length;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (cx.measureText(text.slice(0, mid) + "…").width <= room) lo = mid;
      else hi = mid - 1;
    }
    return text.slice(0, lo) + "…";
  }

  function hatch(cx: CanvasRenderingContext2D, x: number, y: number, side: number, colour: string) {
    cx.save();
    cx.beginPath();
    cx.roundRect(x, y, side, side, 2);
    cx.clip();
    cx.strokeStyle = colour;
    cx.lineWidth = 1.4;
    for (let d = -SQUARE; d < SQUARE * 2; d += 4) {
      cx.beginPath();
      cx.moveTo(x + d, y + SQUARE);
      cx.lineTo(x + d + SQUARE, y);
      cx.stroke();
    }
    cx.restore();
  }

  // Redraw when anything shown changes; keep going while something breathes.
  let frame = 0;
  function redraw() {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(function tick(t) {
      if (draw(t) && !reduce.matches) frame = requestAnimationFrame(tick);
    });
  }
  $effect(() => {
    void [map, scrollTop, viewH, width, hover];
    redraw();
  });
  onMount(() => {
    // Colours change with the theme.
    const mo = new MutationObserver(redraw);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => {
      mo.disconnect();
      cancelAnimationFrame(frame);
    };
  });

  function move(e: PointerEvent) {
    if (!area || !canvas) return;
    const r = canvas.getBoundingClientRect();
    const x = e.clientX - r.left;
    const from = scrollTop - areaTop();
    const y = e.clientY - r.top + from;
    const f = files.filter((f) => f.y <= y).at(-1);
    const col = Math.floor((x - PAD) / PITCH);
    const down = f ? y - f.y - HEAD : -1;
    const row = Math.floor(down / PITCH);
    const n = row * perRow + col;
    const outside = col < 0 || col >= perRow || x - PAD - col * PITCH >= SQUARE;
    if (!f || down < 0 || down - row * PITCH >= SQUARE || outside || n >= f.count) {
      hover = undefined;
      return;
    }
    const hx = PAD + col * PITCH;
    const hy = f.y + HEAD + row * PITCH;
    const box = scroller!.getBoundingClientRect();
    hover = { piece: f.first + n, name: f.name, x: hx, y: hy, cx: r.left + hx, cy: r.top + hy - from, box };
  }
  // Another window width puts the squares elsewhere.
  $effect(() => {
    void perRow;
    hover = undefined;
  });

  // Where the tooltip goes: under the square, its left edge a little before it; moved left at
  // the page's right edge and above the square at its bottom, so it never leaves the page
  // (or makes it scroll).
  const EDGE = 8;
  const tipAt = $derived.by(() => {
    if (!hover) return { left: 0, top: 0 };
    const b = hover.box;
    const left = Math.max(EDGE, Math.min(hover.cx - 20, b.right - tipW - EDGE));
    let top = hover.cy + SQUARE + 8;
    if (top + tipH > b.bottom - EDGE) top = hover.cy - tipH - 8;
    return { left, top: Math.max(b.top + EDGE, top) };
  });

  const tip = $derived.by(() => {
    if (!hover) return undefined;
    const s = stateOf(hover.piece);
    const what = { "1": "done", "2": "arriving now", "3": "rare", "0": "missing", "4": "skipped" }[s];
    const code = (map?.peers ?? "").charCodeAt(hover.piece - (map?.first ?? 0)) - 48;
    const n = Number.isNaN(code) ? 0 : code;
    const have = live > 0 ? ` · ${n >= 74 ? "74+" : n} of ${live} ${live === 1 ? "peer has" : "peers have"} it` : "";
    return {
      head: `Piece ${(hover.piece + 1).toLocaleString("en")}`,
      what,
      line: `${hover.name}${have}`,
    };
  });
</script>

<section class="page">
  <div class="scroll" bind:this={scroller} bind:clientHeight={viewH} onscroll={() => {
    scrollTop = scroller!.scrollTop;
    hover = undefined;
  }}>
    <div class="stick">
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <canvas
        bind:this={canvas}
        style:height="{viewH}px"
        onpointermove={move}
        onpointerleave={() => (hover = undefined)}
      ></canvas>
    </div>
    <div class="sum">
      <b>{view["DetailData.piece-head"] ?? ""}</b>
      <span class="note">{view["DetailData.piece-note"] ?? ""}</span>
      <span class="grow"></span>
      <span class="legend">
        <span><i class="have"></i>Have</span>
        <span><i class="arriving"></i>Arriving now</span>
        <span><i class="rare"></i>Rare, on 1 peer</span>
        <span><i></i>Missing</span>
        <span><i class="skip"></i>Skipped</span>
      </span>
    </div>
    <div class="area" bind:this={area} bind:clientWidth={width} style:height="{map?.height ?? 0}px"></div>
    {#if map?.["per-row"] && !map.height}
      <p class="empty">The pieces show once the file list is known</p>
    {/if}
    {#if hover && tip}
      <div class="tip" bind:clientWidth={tipW} bind:clientHeight={tipH}
        style:left="{tipAt.left}px" style:max-width="{hover.box.width - 2 * EDGE}px" style:top="{tipAt.top}px" style:visibility={tipW ? "visible" : "hidden"}>
        <b>{tip.head}</b> · {tip.what}
        <div>{tip.line}</div>
      </div>
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Piece map</h1>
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
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }

  .sum { display: flex; align-items: center; gap: 14px; min-height: 52px; padding: 12px 24px 0; }
  .sum b { flex: none; font-size: 13.5px; font-weight: 500; }
  .note { min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }
  .legend { display: flex; flex: none; gap: 14px; color: var(--ink-faint); font-size: 12px; }
  .legend i { display: inline-block; width: 9px; height: 9px; margin-right: 6px; border-radius: 2px; background: var(--bar-track); vertical-align: -1px; }
  .legend i.have { background: var(--bar-done); }
  .legend i.arriving { background: var(--bar-down); }
  .legend i.rare { background: var(--warn); }
  .legend i.skip { background: repeating-linear-gradient(135deg, var(--bar-track) 0 2px, transparent 2px 4px); }

  /* The canvas covers the scroll box and stays there (it starts under the glass bar, at the
     box's top); the area below the summary gives the page its height. */
  .stick { position: sticky; top: calc(-1 * var(--bar-height)); z-index: 1; height: 0; margin-top: calc(-1 * var(--bar-height)); }
  /* Back under the bar, after the canvas pulled the flow up. */
  .sum { position: relative; z-index: 2; margin-top: var(--bar-height); }
  canvas { position: absolute; top: 0; left: 0; display: block; width: 100%; }
  .area { position: relative; }
  .empty { margin: 80px 0; color: var(--ink-faint); text-align: center; }

  /* Placed in the window, so it is never cut off by the page or adds to its scroll. */
  .tip {
    position: fixed;
    z-index: 30;
    box-sizing: border-box;
    padding: 8px 11px;
    border-radius: 9px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    font-size: 12px;
    white-space: nowrap;
    pointer-events: none;
  }
  .tip b { font-weight: 500; }
  .tip div { margin-top: 2px; overflow: hidden; color: var(--ink-faint); text-overflow: ellipsis; }
</style>
