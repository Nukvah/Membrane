<!-- The swarm map of one torrent: a 3D star map on a pitch black sky (true #000, so OLED
     pixels stay off), in both themes (approved design: docs/design/source/peers-swarm).
     It lives in a dock at the bottom of the Peers page and expands over the page into the
     full Swarm view; the chevron folds the dock to its header strip.

     You are the sun in the middle, ringed with your completion (blue while you download, a
     full green circle and green glow once you have it all); each connected peer is a star. Distance is how fast the
     peer answers a request (log scale, rings at 10, 50, 150 and 500 ms; peers not timed yet
     sit just outside the last ring). Size is how much data it moves; seeds are green, other
     peers white with a green ring for how much they have; idle peers are dimmer. Peers of
     one country share a sector, joined by faint constellation lines. Blue light flows in
     along a line for download, green flows out for upload.

     The camera orbits slowly, one turn in about 150 s; dragging turns the map by hand and the
     orbit carries on from there. Live pauses it all, and under reduced motion nothing moves.
     The wheel zooms in the full view. Hovering a star lights its row in the table and the
     other way round; a click selects. -->
<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { view, call } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, dragWindow, tooltip } from "../lib/controls";

  let {
    title,
    full = $bindable(false),
    selected = $bindable(null),
    hot = null,
    onhover,
  }: {
    title: string;
    /** The full Swarm view over the page, or the dock under the list. */
    full?: boolean;
    /** The picked peer's address, shared with the table. */
    selected?: string | null;
    /** The address of the row under the mouse in the table. */
    hot?: string | null;
    onhover?: (address: string | null) => void;
  } = $props();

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
    /** Where along its line each light starts, 0 to 1. */
    lights: number[];
    /** Download and upload, eased toward the peer's rates (0 to 1 of a full stream), so a
     *  stream fades and speeds up or slows down smoothly between the once a second updates. */
    w: [number, number];
    /** How far the lights of each stream have travelled: summed frame by frame, so a change
     *  of speed never makes them jump. */
    run: [number, number];
    ph: number;
    // Drawn this frame: screen place and size, for hovering and clicking.
    x: number;
    y: number;
    z: number;
    size: number;
  };

  const peers = $derived((view["DetailData.peers"] ?? []) as Peer[]);
  /** Your own completion, 0 to 1, and whether you have it all (seeding or completed). */
  const haveTarget = $derived(Math.max(0, Math.min(1, (view["DetailData.head-progress"] ?? 0) as number)));
  const seeding = $derived(haveTarget >= 1);
  /** The ring as drawn, eased toward your completion. */
  let have = 0;
  const live = $derived(!!view["DetailData.live"]);
  const folded = $derived(!full && !!view["DetailData.swarm-folded"]);

  function fold(on: boolean) {
    call("DetailData.swarm-fold-changed", on);
  }

  function expand(on: boolean) {
    full = on;
    hover = null;
    onhover?.(null);
    ease = 1.2;
    if (!on) {
      zoom = 1;
      fromAbove = false;
    }
  }

  let canvas: HTMLCanvasElement | undefined = $state();
  let hover: Star | null = $state(null);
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
        w: [0, 0],
        run: [0, 0],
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

  /** One turn in about 150 s. */
  const ORBIT = (2 * Math.PI) / 150;
  /** How far the camera looks down: lower in the flat dock. */
  const PITCH_DOCK = 0.3;
  const PITCH_FULL = 0.5;
  let yaw = 0.6;
  let pitch = untrack(() => (full ? PITCH_FULL : PITCH_DOCK));
  /** The wheel's zoom, on top of the scale that fits the map to its box. */
  let zoom = 1;
  /** Seconds left to tilt toward the view's angle after a switch; a drag stops it. */
  let ease = 0;
  let W = $state(0);
  let H = $state(0);

  // The outer ring with room for the peers not timed yet.
  const REACH = rOf(500) + 40;
  /** The scale that fits the rings to the box: the full view's, or the dock strip's. */
  function fit() {
    if (full) {
      const vert = REACH * Math.sin(pitch) + REACH * 0.75 * Math.cos(pitch) * 0.55 + 30;
      return Math.min(1.12, (W / 2 - 30) / REACH, (H - 80) / 2 / vert);
    }
    // A star high above the plane may run under the dock's header.
    return Math.min(1.4, (W / 2 - 30) / REACH, (H / 2 - 6) / (REACH * Math.sin(pitch) + 34));
  }
  const top = () => (full ? 52 : 0);

  function proj(x: number, y: number, z: number) {
    const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);
    const x1 = x * cy - z * sy, z1 = x * sy + z * cy;
    const y2 = y * cp - z1 * sp, z2 = y * sp + z1 * cp;
    const f = (900 / (900 + z2)) * fit() * zoom;
    return { x: W / 2 + x1 * f, y: top() + (H - top()) / 2 - y2 * f, f, z: z2 };
  }

  function place(th: number, el: number, r: number): [number, number, number] {
    return [Math.cos(th) * Math.cos(el) * r, Math.sin(el) * r * 0.75, Math.sin(th) * Math.cos(el) * r];
  }

  // The night sky in either theme.
  const C = {
    bg: "#000000", ring: "#FFFFFF", ink: "#ECECEF", faint: "#8C8C95", down: "#60A5FA", up: "#4CC27E",
    seed: "#4CC27E", sun: "#5B8CF0", sunCore: "#E8EEFF", seedCore: "#E6FFEF", star: "#F2F2F5", glow: "66",
  };

  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

  // ---- Drawing ----

  function draw(cx: CanvasRenderingContext2D, dt: number) {
    const still = reduce.matches || paused;
    const font = getComputedStyle(canvas!).fontFamily;
    cx.fillStyle = C.bg;
    cx.fillRect(0, 0, W, H);

    if (fromAbove) pitch += (1.45 - pitch) * Math.min(1, dt * 6);
    else if (ease > 0 && !drag) {
      ease -= dt;
      pitch += ((full ? PITCH_FULL : PITCH_DOCK) - pitch) * Math.min(1, dt * 5);
    }
    // The orbit: the camera turns slowly by itself, except while a hand is on it.
    if (!still && !drag?.moved) yaw += ORBIT * dt;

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
      cx.globalAlpha = 0.11;
      cx.setLineDash([2, 5]);
      cx.stroke();
      cx.setLineDash([]);
      if (!full) continue;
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
        cx.globalAlpha = 0.14 * Math.min(g[i].a, g[i - 1].a);
        cx.beginPath();
        cx.moveTo(g[i - 1].x, g[i - 1].y);
        cx.lineTo(g[i].x, g[i].y);
        cx.stroke();
      }
    }

    // Streams: light flows in for download, out for upload. Rates come once a second, so
    // each stream eases toward its rate and its lights move by the distance summed frame by
    // frame: they speed up, slow down, come and go smoothly instead of jumping.
    const k = Math.min(1, dt * 1.5);
    for (const s of list) {
      const p = s.peer;
      const want = [p["down-idle"] ? 0 : p["down-rate"], p["up-idle"] ? 0 : p["up-rate"]];
      for (let d = 0; d < 2; d++) {
        const target = want[d] ? Math.max(0.02, Math.min(1, want[d] / 3_000_000)) : 0;
        s.w[d] += (target - s.w[d]) * k;
        if (s.w[d] < 0.002 && !target) s.w[d] = 0;
        const w = s.w[d];
        if (!w) continue;
        if (!still) s.run[d] += dt * (0.18 + w * 0.5);
        const col = d ? C.up : C.down;
        // How strongly the stream shows: fades in from nothing and out to nothing.
        const on = Math.min(1, w / 0.02);
        cx.strokeStyle = col;
        cx.globalAlpha = (0.1 + 0.25 * w) * s.a * on;
        cx.lineWidth = 0.6 + w * 1.2;
        cx.beginPath();
        cx.moveTo(sun.x, sun.y);
        cx.lineTo(s.x, s.y);
        cx.stroke();
        cx.fillStyle = col;
        // 2 to 6 lights; the one being added or dropped fades rather than pops.
        const n = 2 + w * 4;
        for (let i = 0; i < Math.ceil(n); i++) {
          const part = Math.min(1, n - i);
          // u runs from the peer (0) to you, the sun (1): download comes in, upload goes out.
          let u = (s.lights[i] + s.run[d]) % 1;
          if (d) u = 1 - u;
          cx.globalAlpha = s.a * on * part * (0.5 + 0.5 * Math.sin(u * Math.PI));
          cx.beginPath();
          cx.arc(s.x + (sun.x - s.x) * u, s.y + (sun.y - s.y) * u, (1.3 + w * 1.1) * Math.min(1, s.size * 1.3), 0, Math.PI * 2);
          cx.fill();
        }
      }
    }
    cx.lineWidth = 1;
    cx.globalAlpha = 1;

    // The sun: you, with your completion in a ring around the core: blue for what you have
    // while you download, a full green circle and a green glow once you are a seed.
    have += (haveTarget - have) * Math.min(1, dt * 3);
    const glow = seeding ? C.seed : C.sun;
    const g = cx.createRadialGradient(sun.x, sun.y, 0, sun.x, sun.y, 46 * sun.f);
    g.addColorStop(0, glow + "AA");
    g.addColorStop(0.25, glow + "40");
    g.addColorStop(1, glow + "00");
    cx.fillStyle = g;
    cx.beginPath();
    cx.arc(sun.x, sun.y, 46 * sun.f, 0, Math.PI * 2);
    cx.fill();
    cx.fillStyle = seeding ? C.seedCore : C.sunCore;
    cx.beginPath();
    cx.arc(sun.x, sun.y, Math.max(3.5, 7 * sun.f), 0, Math.PI * 2);
    cx.fill();
    const ringR = Math.max(7.5, 13 * sun.f);
    cx.lineWidth = Math.max(2, 2.5 * sun.f);
    cx.lineCap = "round";
    cx.strokeStyle = C.ring;
    cx.globalAlpha = 0.16;
    cx.beginPath();
    cx.arc(sun.x, sun.y, ringR, 0, Math.PI * 2);
    cx.stroke();
    cx.globalAlpha = 1;
    const arc = seeding ? 1 : have;
    if (arc > 0.001) {
      cx.strokeStyle = seeding ? C.seed : C.down;
      cx.beginPath();
      cx.arc(sun.x, sun.y, ringR, -Math.PI / 2, -Math.PI / 2 + arc * Math.PI * 2);
      cx.stroke();
    }
    cx.lineCap = "butt";
    cx.lineWidth = 1;
    if (full) {
      cx.fillStyle = C.ink;
      cx.font = `500 12px ${font}`;
      cx.textAlign = "center";
      const you = seeding ? "You · seeding" : `You · ${Math.floor(haveTarget * 100)}%`;
      cx.fillText(you, sun.x, sun.y + Math.max(22, 34 * sun.f));
    }

    // Stars, far ones first.
    list.sort((a, b) => b.z - a.z);
    cx.font = `400 11px ${font}`;
    cx.textAlign = "left";
    for (const s of list) {
      const p = s.peer;
      const rate = (p["down-idle"] ? 0 : p["down-rate"]) + (p["up-idle"] ? 0 : p["up-rate"]);
      // In the small dock a star keeps a size you can still point at.
      const core = (2.2 + Math.sqrt(rate / 100_000) * 0.9) * (full ? s.size : Math.max(0.62, s.size));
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
      const picked = p.address === selected;
      const lit = picked || s === hover || p.address === hot;
      cx.globalAlpha = s.a * (lit ? 1 : dim) * (still ? 1 : 0.85 + 0.15 * Math.sin(s.ph * 2.3));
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
      if (lit) {
        cx.globalAlpha = 1;
        cx.strokeStyle = C.ink;
        cx.lineWidth = picked ? 1.6 : 1;
        cx.beginPath();
        cx.arc(s.x, s.y, core + (full ? 8 : 6), 0, Math.PI * 2);
        cx.stroke();
        cx.lineWidth = 1;
      }
      if ((full && rate > 500_000) || lit) {
        cx.globalAlpha = s.a * 0.9;
        cx.fillStyle = lit ? C.ink : C.faint;
        cx.fillText([p.country, p.client].filter(Boolean).join(" · "), s.x + core + 10, s.y + 4);
      }
      (s as Star & { hit: number }).hit = Math.max(core, 6);
    }
    cx.globalAlpha = 1;
    drawn = list;
  }

  let drawn: Star[] = [];

  function hit(e: MouseEvent): Star | null {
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
      if (hover) onhover?.(null);
      hover = null;
      fromAbove = false;
      ease = 0;
      yaw -= dx * 0.006;
      pitch = Math.max(0.05, Math.min(1.5, pitch + dy * 0.005));
      drag.x = e.clientX;
      drag.y = e.clientY;
    } else {
      const h = hit(e);
      if (h !== hover) onhover?.(h?.peer.address ?? null);
      hover = h;
    }
  }
  function up(e: PointerEvent) {
    if (drag && !drag.moved) {
      const a = hit(e)?.peer.address ?? null;
      selected = a && a === selected ? null : a;
    }
    drag = null;
    dragging = false;
  }
  function wheel(e: WheelEvent) {
    if (!full) return;
    e.preventDefault();
    zoom = Math.max(0.6, Math.min(2.2, zoom * Math.exp(-e.deltaY * 0.0012)));
  }

  function view3d(above: boolean) {
    fromAbove = above;
    if (!above) pitch = PITCH_FULL;
  }

  onMount(() => {
    const cx = canvas!.getContext("2d")!;
    const resize = () => {
      const r = canvas!.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      W = r.width;
      H = r.height;
      canvas!.width = Math.round(W * dpr);
      canvas!.height = Math.round(H * dpr);
      cx.setTransform(dpr, 0, 0, dpr, 0, 0);
    };
    const ro = new ResizeObserver(resize);
    ro.observe(canvas!);
    resize();
    let last = performance.now();
    let raf = 0;
    const frame = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (!folded) draw(cx, dt);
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

  /** Speeds as the app writes them: decimal units, one decimal under 100 (format.rs). */
  function speed(bps: number): string {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let v = Math.max(0, bps), u = 0;
    while (v >= 1000 && u < units.length - 1) {
      v /= 1000;
      u++;
    }
    return `${u === 0 || v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[u]}/s`;
  }
  const seeds = $derived(peers.filter((p) => p.seed).length);
  const totalDown = $derived(peers.reduce((n, p) => n + (p["down-idle"] ? 0 : p["down-rate"]), 0));
  const totalUp = $derived(peers.reduce((n, p) => n + (p["up-idle"] ? 0 : p["up-rate"]), 0));

  // Esc folds the full view back into the dock.
  function key(e: KeyboardEvent) {
    if (e.key === "Escape" && full) expand(false);
  }
</script>

<svelte:window onkeydown={key} />

<!-- The sky is always night: dark tokens for everything drawn on it. -->
<section class="map" class:full class:folded data-theme="dark">
  <canvas
    bind:this={canvas}
    class:grab={!hover}
    class:dragging
    aria-label="Star map of the swarm: drag to turn{full ? ', scroll to zoom' : ', double-click to expand'}"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointerleave={() => {
      if (hover) onhover?.(null);
      hover = null;
    }}
    ondblclick={(e) => !full && !hit(e) && expand(true)}
    onwheel={wheel}
  ></canvas>

  <!-- The dock's header. -->
  <div class="mini" inert={full}>
    <span class="name"><Icon name="globe" size={15} />Swarm map</span>
    <span class="note">{peers.length} {peers.length === 1 ? "peer" : "peers"} · {seeds} {seeds === 1 ? "seed" : "seeds"}</span>
    <span class="grow"></span>
    {#if totalDown || totalUp}
      <span class="flow"><span class="dn">↓ {speed(totalDown)}</span><span class="upv">↑ {speed(totalUp)}</span></span>
    {/if}
    <button class="ghost" aria-label={folded ? "Show the map" : "Fold"} use:tooltip={folded ? "Show the map" : "Fold"} onclick={() => fold(!folded)}>
      <Icon name={folded ? "chevron-up" : "chevron-down"} size={16} />
    </button>
    <PillButton icon="expand" label="Expand" onclick={() => expand(true)} />
  </div>

  {#if !peers.length && !folded}
    <p class="empty">{live ? "No peers connected yet" : "The swarm shows up while the torrent runs"}</p>
  {/if}

  {#if full}
    <div class="sum">
      <b>{view["DetailData.peer-head"] ?? ""}</b>
      <span class="note">{view["DetailData.peer-note"] ?? ""}</span>
    </div>

    <div class="legend" class:lift={!!sel}>
      <span><i style:background={C.seed}></i>Seed</span>
      <span><i class="ringed"></i>Peer, ring = how much it has</span>
      <span><b style:background={C.down}></b>Coming to you</span>
      <span><b style:background={C.up}></b>Going out</span>
      <span class="hint">Nearer answers faster · bigger moves more · drag to turn · outside the last ring: not timed yet</span>
    </div>

    <header class="glass top" use:dragWindow>
      <PillButton round icon="arrow-left-long" label="Back to Peers" onclick={() => expand(false)} />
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
        <PillButton icon="people" label="Show in Peers" onclick={() => expand(false)} />
      </footer>
    {/if}
  {/if}

  {#if tip && hover}
    <div class="tip"
      style:left="{hover.x + 232 > W ? hover.x - 232 : hover.x + 16}px"
      style:top="{Math.max(full ? 70 : 8, Math.min(hover.y - 20, H - 176))}px">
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
</section>

<style>
  /* The dock: pinned to the bottom of the Peers page, it grows over the page for the full
     view and shrinks to its header when folded. */
  .map {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 6;
    height: var(--swarm-dock);
    overflow: hidden;
    border-top: 1px solid var(--line);
    background: #000;
    color: var(--ink);
    transition: height 0.38s cubic-bezier(0.2, 0.8, 0.2, 1);
  }
  .map.folded { height: var(--swarm-strip); }
  .map.full { height: 100%; border-top-color: transparent; }
  .map.folded canvas { visibility: hidden; }
  @media (prefers-reduced-motion: reduce) {
    .map { transition: none; }
  }

  .mini {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 12px 0 18px;
    background: linear-gradient(#000000D9, #00000000);
    pointer-events: none;
    transition: opacity 0.2s;
  }
  .mini > :global(*) { pointer-events: auto; }
  .map.folded .mini { height: var(--swarm-strip); }
  .map.full .mini { opacity: 0; }
  .map.full .mini > :global(*) { pointer-events: none; }
  .name { display: flex; align-items: center; gap: 8px; font-weight: 500; white-space: nowrap; }
  .name :global(svg) { color: var(--ink-faint); }
  .mini .note { white-space: nowrap; }
  .flow { display: flex; gap: 12px; font-size: 12.5px; white-space: nowrap; }
  .flow .dn { color: #60A5FA; }
  .flow .upv { color: var(--up); }
  .ghost {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 0;
    border-radius: 15px;
    background: none;
    color: var(--ink-dim);
  }
  .ghost:hover { background: var(--field); color: var(--ink); }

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
  .map:not(.full) .empty { margin-top: 14px; }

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
  .legend i.ringed { background: #F2F2F5; box-shadow: 0 0 0 2px #000, 0 0 0 3.4px #4CC27E; }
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
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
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
  .selinfo .dn { color: #60A5FA; }
  .selinfo .upv { color: var(--up); }
</style>
