<!-- The squares of the Info page's Piece map card, drawn on a canvas in whole device pixels:
     a CSS grid of 1fr columns rounds each square to its own width, so some came out a pixel
     wider than others. Here every square has the same size and every gap the same width, at
     any window width and display scale. Done green, partly there mixed into the track, arriving
     blue (breathing). -->
<script lang="ts">
  import { onMount } from "svelte";

  type Dot = { state: number; fill: number };
  let { dots, cols }: { dots: Dot[]; cols: number } = $props();

  let box: HTMLDivElement | undefined = $state();
  let canvas: HTMLCanvasElement | undefined = $state();
  let width = $state(0);
  let dpr = $state(window.devicePixelRatio || 1);

  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");

  // In device pixels: one gap, one square, one step from a square to the next.
  const gap = $derived(Math.max(1, Math.round(dpr)));
  const cell = $derived(Math.max(1, Math.floor((Math.floor(width * dpr) - (cols - 1) * gap) / cols)));
  const pitch = $derived(cell + gap);
  const rows = $derived(Math.ceil(dots.length / cols));
  const across = $derived(cols * pitch - gap);
  const down = $derived(Math.max(0, rows * pitch - gap));

  function colours() {
    const cs = getComputedStyle(canvas!);
    const v = (n: string) => cs.getPropertyValue(n).trim();
    return { done: v("--bar-done"), track: v("--bar-track"), arriving: v("--bar-down") };
  }

  /** Draws every square; true while one is arriving (it breathes). */
  function draw(t: number): boolean {
    if (!canvas || !width || !dots.length) return false;
    if (canvas.width !== across || canvas.height !== down) {
      canvas.width = across;
      canvas.height = down;
    }
    const cx = canvas.getContext("2d")!;
    cx.setTransform(1, 0, 0, 1, 0, 0);
    cx.clearRect(0, 0, across, down);
    const C = colours();
    const r = Math.min(cell / 3, 1.5 * dpr);
    let breathing = false;
    dots.forEach((d, i) => {
      const x = (i % cols) * pitch;
      const y = Math.floor(i / cols) * pitch;
      cx.globalAlpha = 1;
      cx.fillStyle = C.track;
      if (d.state === 3) {
        breathing = true;
        cx.fillStyle = C.arriving;
        if (!reduce.matches) cx.globalAlpha = 0.725 + 0.275 * Math.cos((2 * Math.PI * (t - (i % 7) * 230)) / 1600);
      }
      cx.beginPath();
      cx.roundRect(x, y, cell, cell, r);
      cx.fill();
      const fill = d.state === 1 || d.state === 2 ? 1 : d.state === 3 ? 0 : d.fill;
      if (fill > 0) {
        cx.globalAlpha = fill;
        cx.fillStyle = C.done;
        cx.fill();
      }
    });
    cx.globalAlpha = 1;
    return breathing;
  }

  let frame = 0;
  function redraw() {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(function tick(t) {
      if (draw(t) && !reduce.matches) frame = requestAnimationFrame(tick);
    });
  }
  $effect(() => {
    void [dots, cols, width, dpr];
    redraw();
  });

  onMount(() => {
    const ro = new ResizeObserver(() => {
      width = box?.clientWidth ?? 0;
      dpr = window.devicePixelRatio || 1;
    });
    ro.observe(box!);
    // Colours change with the theme.
    const mo = new MutationObserver(redraw);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => {
      ro.disconnect();
      mo.disconnect();
      cancelAnimationFrame(frame);
    };
  });
</script>

<div class="grid" bind:this={box}>
  <canvas bind:this={canvas} style:width="{across / dpr}px" style:height="{down / dpr}px"></canvas>
</div>

<style>
  .grid { width: 100%; }
  canvas { display: block; margin: 0 auto; }
</style>
