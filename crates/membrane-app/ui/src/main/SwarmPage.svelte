<!-- The Swarm page: the live swarm of one torrent as a 3D star map, drawn on a canvas over
     the plain window background (approved design: docs/design/source/swarm-page).

     You are the sun in the middle; each connected peer is a star. Distance is how fast the
     peer answers a request (log scale, rings at 10, 50, 150 and 500 ms; peers not timed yet
     sit just outside the last ring). Size is how much data it moves; seeds are green, other
     peers white with a green ring for how much they have; idle peers are dimmer. Peers of
     one country share a sector, joined by faint constellation lines. Blue light flows in
     along a line for download, green flows out for upload.

     The camera never moves by itself: dragging turns the map, the wheel zooms. Hover shows a
     card, a click selects a peer for the bottom bar. Under reduced motion nothing flows. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view } from "../view.svelte";
  import { isDark } from "../lib/theme.svelte";
  import { CaptionButtons, PillButton, dragWindow } from "../lib/controls";

  let { title, onback, onpeers }: { title: string; onback: () => void; onpeers: () => void } = $props();

  type Peer = {
    flag: string;
    country: string;
    address: string;
    transport: string;
    client: string;
    source: string;
    progress: number;
    has: string;
    seed: boolean;
    down: string;
    up: string;
    "down-idle": boolean;
    "up-idle": boolean;
    "down-rate": number;
    "up-rate": number;
    "response-ms": number;
    response: string;
  };

  /** What the map remembers of a peer between frames, by address. */
  type Star = {
    peer: Peer;
    /** Angle around the sun and height above the plane, fixed for the peer. */
    th: number;
    el: number;
    /** Distance from the sun, eased toward the peer's response time. */
    r: number;
    /** Fades in when it connects, out when it leaves. */
    a: number;
    gone: boolean;
    /** The flare of a new peer, 1 down to 0. */
    flare: number;
    /** Where along its line each light is, 0 to 1. */
    lights: number[];
    ph: number;
    // Drawn this frame: screen place and size, for hovering and clicking.
    x: number;
    y: number;
    z: number;
    size: number;
  };

  const peers = $derived((view["DetailData.peers"] ?? []) as Peer[]);
  const live = $derived(!!view["DetailData.live"]);

  let canvas: HTMLCanvasElement | undefined = $state();
  let hover: Star | null = $state(null);
  let selected: string | null = $state(null);
  let fromAbove = $state(false);
  let paused = $state(false);
  let dragging = $state(false);

  const stars = new Map<string, Star>();
  let first = true;

  /** A number from 0 to 1 that stays the same for a text. */
  function hash(s: string, salt = 0): number {
    let h = 2166136261 ^ salt;
    for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
    return ((h >>> 0) % 100000) / 100000;
  }

  // Distance from the sun: log scale, so near peers spread out.
  const RINGS = [10, 50, 150, 500];
  const rOf = (ms: number) => 70 + (300 * Math.log(1 + Math.min(ms, 500) / 10)) / Math.log(51);
  const UNTIMED = rOf(500) + 34;
  const radius = (p: Peer) => (p["response-ms"] < 0 ? UNTIMED : rOf(p["response-ms"]));

  // The peer list changes about once a second: stars come, stay or fade out.
  $effect(() => {
    const seen = new Set<string>();
    for (const p of peers) {
      seen.add(p.address);
      const s = stars.get(p.address);
      if (s) {
        s.peer = p;
        s.gone = false;
        continue;
      }
      // A country's peers share a sector; the address spreads them inside it.
      const sector = hash(p.country || "?", 7) * Math.PI * 2;
      stars.set(p.address, {
        peer: p,
        th: sector + (hash(p.address, 1) - 0.5) * 0.55,
        el: (hash(p.address, 2) - 0.5) * 1.1,
        r: radius(p),
        a: first ? 1 : 0,
        gone: false,
        flare: first ? 0 : 1,
        lights: Array.from({ length: 6 }, (_, i) => hash(p.address, 10 + i)),
        ph: hash(p.address, 3) * 6.28,
        x: 0,
        y: 0,
        z: 0,
        size: 0,
      });
    }
    for (const [k, s] of stars) if (!seen.has(k)) s.gone = true;
    if (peers.length) first = false;
  });

  const sel = $derived(selected ? (peers.find((p) => p.address === selected) ?? null) : null);
  // A selected peer that left is no longer selected.
  $effect(() => {
    if (selected && !peers.some((p) => p.address === selected)) selected = null;
  });

  // ---- The camera ----

  let yaw = 0.6;
  let pitch = 0.5;
  let zoom = 1.12;
  let W = $state(0);
  let H = $state(0);

  function proj(x: number, y: number, z: number) {
    const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
    const x1 = x * cy - z * sy, z1 = x * sy + z * cy;
    const y2 = y * cp - z1 * sp, z2 = y * sp + z1 * cp;
    const f = (900 / (900 + z2)) * zoom;
    return { x: W / 2 + x1 * f, y: H / 2 + 14 - y2 * f, f, z: z2 };
  }

  function place(th: number, el: number, r: number): [number, number, number] {
    return [Math.cos(th) * Math.cos(el) * r, Math.sin(el) * r * 0.75, Math.sin(th) * Math.cos(el) * r];
  }

  function palette(dark: boolean) {
    return dark
      ? { bg: "#111113", ring: "#FFFFFF", ink: "#ECECEF", faint: "#8C8C95", down: "#60A5FA", up: "#4CC27E", seed: "#4CC27E", sun: "#5B8CF0", sunCore: "#E8EEFF", star: "#F2F2F5", glow: "66" }
      : { bg: "#FFFFFF", ring: "#18181B", ink: "#18181B", faint: "#7C7E86", down: "#2563EB", up: "#16A34A", seed: "#22A35A", sun: "#2459D6", sunCore: "#2459D6", star: "#3A3B42", glow: "40" };
  }

  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

  // ---- Drawing ----

  function draw(cx: CanvasRenderingContext2D, t: number, dt: number) {
    const C = palette(isDark());
    const still = reduce.matches || paused;
    const font = getComputedStyle(canvas!).fontFamily;
    cx.fillStyle = C.bg;
    cx.fillRect(0, 0, W, H);

    if (fromAbove) pitch += (1.45 - pitch) * Math.min(1, dt * 6);

    // Rings in the plane: response time, labelled on their right.
    cx.lineWidth = 1;
    cx.font = `400 11px ${font}`;
    for (const ms of RINGS) {
      const r = rOf(ms);
      cx.beginPath();
      for (let i = 0; i <= 120; i++) {
        const a = (i / 120) * Math.PI * 2;
        const q = proj(Math.cos(a) * r, 0, Math.sin(a) * r);
        if (i) cx.lineTo(q.x, q.y);
        else cx.moveTo(q.x, q.y);
      }
      cx.strokeStyle = C.ring;
      cx.globalAlpha = 0.1;
      cx.setLineDash([2, 5]);
      cx.stroke();
      cx.setLineDash([]);
      const q = proj(r * Math.cos(-yaw), 0, r * Math.sin(-yaw));
      cx.globalAlpha = 0.9;
      cx.fillStyle = C.faint;
      cx.textAlign = "left";
      cx.fillText(`${ms} ms`, q.x + 6, q.y + 4);
    }
    cx.globalAlpha = 1;

    const sun = proj(0, 0, 0);
    const list: Star[] = [];
    for (const [k, s] of stars) {
      s.a = s.gone ? Math.max(0, s.a - dt * 0.7) : Math.min(1, s.a + dt * 0.9);
      if (s.gone && s.a <= 0) {
        stars.delete(k);
        continue;
      }
      if (s.flare > 0) s.flare = Math.max(0, s.flare - dt * 0.8);
      s.r += (radius(s.peer) - s.r) * Math.min(1, dt * 2);
      if (!still) s.ph += dt;
      const q = proj(...place(s.th, s.el, s.r));
      s.x = q.x;
      s.y = q.y;
      s.z = q.z;
      s.size = q.f;
      list.push(s);
    }

    // Constellations: faint lines between peers of one country.
    const by = new Map<string, Star[]>();
    for (const s of list) {
      if (!s.peer.country) continue;
      const g = by.get(s.peer.country) ?? [];
      g.push(s);
      by.set(s.peer.country, g);
    }
    cx.strokeStyle = C.ring;
    for (const g of by.values()) {
      for (let i = 1; i < g.length; i++) {
        cx.globalAlpha = 0.12 * Math.min(g[i].a, g[i - 1].a);
        cx.beginPath();
        cx.moveTo(g[i - 1].x, g[i - 1].y);
        cx.lineTo(g[i].x, g[i].y);
        cx.stroke();
      }
    }

    // Streams: light flows in for download, out for upload.
    for (const s of list) {
      const p = s.peer;
      const flows: [number, string, boolean][] = [
        [p["down-idle"] ? 0 : p["down-rate"], C.down, true],
        [p["up-idle"] ? 0 : p["up-rate"], C.up, false],
      ];
      for (const [v, col, inward] of flows) {
        if (!v) continue;
        const w = Math.min(1, v / 3_000_000);
        cx.strokeStyle = col;
        cx.globalAlpha = (0.1 + 0.25 * w) * s.a;
        cx.lineWidth = 0.6 + w * 1.2;
        cx.beginPath();
        cx.moveTo(sun.x, sun.y);
        cx.lineTo(s.x, s.y);
        cx.stroke();
        cx.fillStyle = col;
        const n = 2 + Math.round(w * 4);
        for (let i = 0; i < n; i++) {
          let u = (s.lights[i] + (still ? 0 : t * (0.18 + w * 0.5))) % 1;
          if (inward) u = 1 - u;
          cx.globalAlpha = s.a * (0.5 + 0.5 * Math.sin(u * Math.PI));
          cx.beginPath();
          cx.arc(s.x + (sun.x - s.x) * u, s.y + (sun.y - s.y) * u, 1.3 + w * 1.1, 0, Math.PI * 2);
          cx.fill();
        }
      }
    }
    cx.lineWidth = 1;
    cx.globalAlpha = 1;

    // The sun: you.
    const g = cx.createRadialGradient(sun.x, sun.y, 0, sun.x, sun.y, 46 * sun.f);
    g.addColorStop(0, C.sun + "AA");
    g.addColorStop(0.25, C.sun + "40");
    g.addColorStop(1, C.sun + "00");
    cx.fillStyle = g;
    cx.beginPath();
    cx.arc(sun.x, sun.y, 46 * sun.f, 0, Math.PI * 2);
    cx.fill();
    cx.fillStyle = C.sunCore;
    cx.beginPath();
    cx.arc(sun.x, sun.y, 7 * sun.f, 0, Math.PI * 2);
    cx.fill();
    cx.fillStyle = C.ink;
    cx.font = `500 12px ${font}`;
    cx.textAlign = "center";
    cx.fillText("You", sun.x, sun.y + 26 * sun.f);

    // Stars, far ones first.
    list.sort((a, b) => b.z - a.z);
    cx.font = `400 11px ${font}`;
    cx.textAlign = "left";
    for (const s of list) {
      const p = s.peer;
      const rate = (p["down-idle"] ? 0 : p["down-rate"]) + (p["up-idle"] ? 0 : p["up-rate"]);
      const core = (2.2 + Math.sqrt(rate / 100_000) * 0.9) * s.size;
      const col = p.seed ? C.seed : C.star;
      const dim = rate ? 1 : 0.55;
      const glow = core * (rate ? 4 : 2.4) * (1 + s.flare * 2);
      const gr = cx.createRadialGradient(s.x, s.y, 0, s.x, s.y, glow);
      gr.addColorStop(0, col + C.glow);
      gr.addColorStop(1, col + "00");
      cx.globalAlpha = s.a * dim;
      cx.fillStyle = gr;
      cx.beginPath();
      cx.arc(s.x, s.y, glow, 0, Math.PI * 2);
      cx.fill();
      cx.globalAlpha = s.a * dim * (still ? 1 : 0.85 + 0.15 * Math.sin(s.ph * 2.3));
      cx.fillStyle = col;
      cx.beginPath();
      cx.arc(s.x, s.y, core, 0, Math.PI * 2);
      cx.fill();
      // How much of the torrent a peer that isn't a seed has.
      if (!p.seed) {
        cx.globalAlpha = s.a * dim * 0.7;
        cx.strokeStyle = C.seed;
        cx.lineWidth = 1.4;
        cx.beginPath();
        cx.arc(s.x, s.y, core + 3, -Math.PI / 2, -Math.PI / 2 + Math.min(1, p.progress) * Math.PI * 2);
        cx.stroke();
        cx.lineWidth = 1;
      }
      const picked = p.address === selected;
      if (picked || s === hover) {
        cx.globalAlpha = 1;
        cx.strokeStyle = C.ink;
        cx.lineWidth = picked ? 1.6 : 1;
        cx.beginPath();
        cx.arc(s.x, s.y, core + 8, 0, Math.PI * 2);
        cx.stroke();
        cx.lineWidth = 1;
      }
      if (rate > 500_000 || picked || s === hover) {
        cx.globalAlpha = s.a * 0.9;
        cx.fillStyle = C.faint;
        cx.fillText([p.country, p.client].filter(Boolean).join(" · "), s.x + core + 10, s.y + 4);
      }
      (s as Star & { hit: number }).hit = Math.max(core, 6);
    }
    cx.globalAlpha = 1;
    drawn = list;
  }

  let drawn: Star[] = [];

  function hit(e: PointerEvent): Star | null {
    const r = canvas!.getBoundingClientRect();
    const x = e.clientX - r.left, y = e.clientY - r.top;
    let best: Star | null = null, bd = Infinity;
    for (const s of drawn) {
      const d = Math.hypot(s.x - x, s.y - y);
      const reach = (s as Star & { hit: number }).hit + 8;
      if (d < reach && d < bd) {
        bd = d;
        best = s;
      }
    }
    return best;
  }

  let drag: { x: number; y: number; moved: boolean } | null = null;

  function down(e: PointerEvent) {
    drag = { x: e.clientX, y: e.clientY, moved: false };
    canvas!.setPointerCapture(e.pointerId);
  }
  function move(e: PointerEvent) {
    if (drag) {
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      if (Math.abs(dx) + Math.abs(dy) > 3) drag.moved = true;
      if (!drag.moved) return;
      dragging = true;
      hover = null;
      fromAbove = false;
      yaw -= dx * 0.006;
      pitch = Math.max(0.05, Math.min(1.5, pitch + dy * 0.005));
      drag.x = e.clientX;
      drag.y = e.clientY;
    } else {
      hover = hit(e);
    }
  }
  function up(e: PointerEvent) {
    if (drag && !drag.moved) selected = hit(e)?.peer.address ?? null;
    drag = null;
    dragging = false;
  }
  function wheel(e: WheelEvent) {
    e.preventDefault();
    zoom = Math.max(0.6, Math.min(2.2, zoom * Math.exp(-e.deltaY * 0.0012)));
  }

  function view3d(above: boolean) {
    fromAbove = above;
    if (!above) pitch = 0.5;
  }

  onMount(() => {
    const cx = canvas!.getContext("2d")!;
    const fit = () => {
      const r = canvas!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      W = r.width;
      H = r.height;
      canvas!.width = Math.round(W * dpr);
      canvas!.height = Math.round(H * dpr);
      cx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };
    const ro = new ResizeObserver(fit);
    ro.observe(canvas!);
    fit();
    let last = performance.now();
    let clock = 0;
    let raf = 0;
    const frame = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (!paused && !reduce.matches) clock += dt;
      draw(cx, clock, dt);
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
    };
  });

  const tip = $derived.by(() => {
    const h = hover as Star | null;
    return h && !dragging ? h.peer : null;
  });
</script>

<section class="page">
  <canvas
    bind:this={canvas}
    class:grab={!hover}
    class:dragging
    aria-label="Star map of the swarm: drag to turn, scroll to zoom"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointerleave={() => (hover = null)}
    onwheel={wheel}
  ></canvas>

  <div class="sum">
    <b>{view["DetailData.peer-head"] ?? ""}</b>
    <span class="note">{view["DetailData.peer-note"] ?? ""}</span>
  </div>

  {#if !peers.length}
    <p class="empty">{live ? "No peers connected yet" : "The swarm shows up while the torrent runs"}</p>
  {/if}

  <div class="legend" class:lift={!!sel}>
    <span><i style:background="var(--map-seed)"></i>Seed</span>
    <span><i class="ringed"></i>Peer, ring = how much it has</span>
    <span><b style:background="var(--map-down)"></b>Coming to you</span>
    <span><b style:background="var(--up)"></b>Going out</span>
    <span class="hint">Nearer answers faster · bigger moves more · outside the last ring: not timed yet</span>
  </div>

  {#if tip && hover}
    <div class="tip" style:left="{Math.min(hover.x + 16, W - 216)}px" style:top="{Math.max(70, Math.min(hover.y - 20, H - 190))}px">
      <div class="h">{#if tip.flag}<img class="flag" src={tip.flag} alt="" />{/if}{tip.address}</div>
      <div class="g">
        <span>Client</span><b>{tip.client || "–"}</b>
        <span>Has</span><b>{tip.has}</b>
        <span>Download</span><b>{tip["down-idle"] ? "–" : "↓ " + tip.down}</b>
        <span>Upload</span><b>{tip["up-idle"] ? "–" : "↑ " + tip.up}</b>
        <span>Response</span><b>{tip.response}</b>
        <span>Found via</span><b>{tip.source}</b>
      </div>
    </div>
  {/if}

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Swarm</h1>
      <span>{title}</span>
    </div>
    <span class="grow"></span>
    <div class="group" role="radiogroup" aria-label="View">
      <button role="radio" aria-checked={!fromAbove} class:on={!fromAbove} onclick={() => view3d(false)}>Orbit</button>
      <button role="radio" aria-checked={fromAbove} class:on={fromAbove} onclick={() => view3d(true)}>From above</button>
    </div>
    <PillButton label={paused ? "Paused" : "Live"} onclick={() => (paused = !paused)}>
      <span class="dot" class:paused></span>{paused ? "Paused" : "Live"}
    </PillButton>
    <div class="captions"><CaptionButtons /></div>
  </header>

  {#if sel}
    <footer class="glass bottom">
      <div class="selinfo">
        {#if sel.flag}<img class="flag" src={sel.flag} alt="" />{/if}
        <b>{sel.address}</b>
        <small>{[sel.transport, sel.client].filter(Boolean).join(" · ")}</small>
        {#if !sel["down-idle"]}<small class="dn">↓ {sel.down}</small>{/if}
        {#if !sel["up-idle"]}<small class="upv">↑ {sel.up}</small>{/if}
      </div>
      <span class="grow"></span>
      <PillButton icon="people" label="Show in Peers" onclick={onpeers} />
    </footer>
  {/if}
</section>

<style>
  .page {
    --map-down: #2563EB;
    --map-seed: #22A35A;
    --map-star: #3A3B42;
    position: relative;
    flex: 1;
    min-width: 0;
    overflow: hidden;
  }
  :global([data-theme="dark"]) .page {
    --map-down: #60A5FA;
    --map-seed: #4CC27E;
    --map-star: #F2F2F5;
  }
  canvas {
    position: absolute;
    inset: 0;
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
  }
  canvas.grab { cursor: grab; }
  canvas:not(.grab) { cursor: pointer; }
  canvas.dragging { cursor: grabbing; }

  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 10px;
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
  .bottom {
    bottom: 0;
    height: 56px;
    padding: 0 14px 0 24px;
    border-top: 1px solid var(--line);
  }
  .captions { position: absolute; top: 0; right: 0; }
  .title { display: flex; flex-direction: column; min-width: 0; line-height: 1.3; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }

  .group {
    display: flex;
    flex: none;
    gap: 2px;
    padding: 3px;
    border-radius: 19px;
    background: var(--pill);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .group button {
    height: 28px;
    padding: 0 13px;
    border: 0;
    border-radius: 14px;
    background: none;
    color: var(--ink-dim);
    font-weight: 500;
  }
  .group button.on { background: var(--field); color: var(--ink); }
  .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 2px;
    border-radius: 50%;
    background: var(--up);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--up) 25%, transparent);
  }
  .dot.paused { background: var(--ink-faint); box-shadow: none; }

  .sum {
    position: absolute;
    top: calc(var(--bar-height) + 16px);
    left: 24px;
    z-index: 1;
    display: flex;
    align-items: baseline;
    gap: 12px;
    pointer-events: none;
  }
  .sum b { font-size: 13.5px; font-weight: 500; }
  .note { color: var(--ink-faint); font-size: 12.5px; }
  .empty {
    position: absolute;
    top: 50%;
    left: 0;
    right: 0;
    margin: 60px 0 0;
    color: var(--ink-faint);
    text-align: center;
    pointer-events: none;
  }

  .legend {
    position: absolute;
    left: 24px;
    bottom: 22px;
    z-index: 1;
    display: grid;
    grid-template-columns: auto auto;
    gap: 6px 18px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px);
    backdrop-filter: blur(20px);
    box-shadow: inset 0 0 0 1px var(--pill-line);
    color: var(--ink-dim);
    font-size: 12px;
    pointer-events: none;
  }
  .legend.lift { bottom: 78px; }
  .legend span { display: flex; align-items: center; gap: 8px; white-space: nowrap; }
  .legend i { flex: none; width: 9px; height: 9px; border-radius: 50%; }
  .legend i.ringed { background: var(--map-star); box-shadow: 0 0 0 2px var(--surface), 0 0 0 3.4px var(--map-seed); }
  .legend b { display: inline-block; width: 18px; height: 2px; border-radius: 1px; }
  .legend .hint {
    grid-column: 1 / -1;
    margin-top: 2px;
    padding-top: 4px;
    border-top: 1px solid var(--line);
    color: var(--ink-faint);
  }

  .tip {
    position: absolute;
    z-index: 4;
    min-width: 196px;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--raised);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    font-size: 12.5px;
    pointer-events: none;
  }
  .tip .h { display: flex; align-items: center; gap: 8px; margin-bottom: 6px; font-weight: 500; }
  .tip .g { display: grid; grid-template-columns: auto 1fr; gap: 3px 12px; color: var(--ink-faint); }
  .tip .g b { color: var(--ink); font-weight: 400; text-align: right; }
  .flag {
    display: block;
    flex: none;
    width: 18px;
    height: 13px;
    border-radius: 2.5px;
    object-fit: cover;
    box-shadow: 0 0 0 1px #0000001A;
  }
  .selinfo { display: flex; align-items: center; gap: 10px; min-width: 0; white-space: nowrap; }
  .selinfo b { font-weight: 500; }
  .selinfo small { color: var(--ink-faint); font-size: 12.5px; }
  .selinfo .dn { color: var(--map-down); }
  .selinfo .upv { color: var(--up); }
</style>
