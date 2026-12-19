// DESIGN MOCK: the sidebar speed graph (all torrents). Three looks to pick from, set by
// <html data-sg="line|blocks|cells">. History is made up here until the app sends one.

export type Look = "line" | "blocks" | "cells";

export function look(): Look {
  const v = (window as unknown as { __sg?: string }).__sg ?? document.documentElement.dataset.sg;
  return v === "blocks" || v === "cells" ? v : "line";
}

/** Made-up speed samples (bytes/s), oldest first: download and upload. */
export function fakeHistory(n: number, seed = 7): { down: number[]; up: number[] } {
  let s = seed;
  const rnd = () => ((s = (s * 16807) % 2147483647) / 2147483647);
  const down: number[] = [];
  const up: number[] = [];
  let d = 4.2e6;
  let u = 1.1e6;
  for (let i = 0; i < n; i++) {
    const t = i / n;
    const target = 3.5e6 + 4.5e6 * Math.min(1, t * 1.6) + 1.2e6 * Math.sin(t * 9);
    d += (target - d) * 0.25 + (rnd() - 0.5) * 1.6e6;
    if (t > 0.36 && t < 0.42) d *= 0.6; // a dip, as when a peer drops
    u += (1.2e6 + 0.5e6 * Math.sin(t * 5 + 1) - u) * 0.3 + (rnd() - 0.5) * 0.4e6;
    down.push(Math.max(0, d));
    up.push(Math.max(0, u));
  }
  return { down, up };
}

export function nice(max: number): number {
  const steps = [0.5e6, 1e6, 2e6, 4e6, 5e6, 8e6, 10e6, 12e6, 15e6, 20e6, 40e6, 50e6, 100e6];
  return steps.find((s) => s >= max) ?? max;
}

export function speed(b: number): string {
  if (b >= 1e6) return `${(b / 1e6).toFixed(1)} MB/s`;
  if (b >= 1e3) return `${Math.round(b / 1e3)} KB/s`;
  return `${Math.round(b)} B/s`;
}

/** A smooth line through the samples, scaled to w x h (0 at the bottom). */
export function linePath(v: number[], w: number, h: number, max: number): string {
  if (!v.length) return "";
  const x = (i: number) => (i / (v.length - 1)) * w;
  const y = (b: number) => h - Math.min(1, b / max) * (h - 1) - 0.5;
  let d = `M${x(0).toFixed(1)},${y(v[0]).toFixed(1)}`;
  for (let i = 1; i < v.length; i++) {
    const cx = (x(i - 1) + x(i)) / 2;
    d += ` C${cx.toFixed(1)},${y(v[i - 1]).toFixed(1)} ${cx.toFixed(1)},${y(v[i]).toFixed(1)} ${x(i).toFixed(1)},${y(v[i]).toFixed(1)}`;
  }
  return d;
}

export function areaPath(v: number[], w: number, h: number, max: number): string {
  const l = linePath(v, w, h, max);
  return l ? `${l} L${w},${h} L0,${h} Z` : "";
}

/** Averages the samples into n buckets (for bars and cells). */
export function buckets(v: number[], n: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < n; i++) {
    const a = Math.floor((i * v.length) / n);
    const b = Math.max(a + 1, Math.floor(((i + 1) * v.length) / n));
    let s = 0;
    for (let j = a; j < b; j++) s += v[j];
    out.push(s / (b - a));
  }
  return out;
}
