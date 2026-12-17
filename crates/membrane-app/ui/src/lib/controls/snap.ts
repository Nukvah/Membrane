// Puts icons on whole device pixels. An icon in a pill or row often lands on a fraction of a
// pixel (a 1 px border above a centred row, right-aligned pills after text of fractional
// width), and WebView2 on Windows then smears its thin strokes over two pixel rows or columns.
// Each icon is nudged by under half a pixel with `translate`. All icons are measured first and
// moved after, once per frame at most, whenever the window resizes or the page changes.

const icons = new Set<SVGSVGElement>();
let queued = false;
let observer: MutationObserver | undefined;

function frac(v: number, dpr: number): number {
  return Math.round(v * dpr) / dpr - v;
}

function run() {
  queued = false;
  const dpr = window.devicePixelRatio || 1;
  const moves: [SVGSVGElement, number, number][] = [];
  for (const el of icons) {
    if (!el.isConnected) continue;
    const r = el.getBoundingClientRect();
    if (!r.width) continue;
    // Where it would be without the current nudge.
    const ox = Number(el.dataset.sx ?? 0);
    const oy = Number(el.dataset.sy ?? 0);
    moves.push([el, frac(r.left - ox, dpr), frac(r.top - oy, dpr)]);
  }
  for (const [el, x, y] of moves) {
    const sx = Math.abs(x) < 0.01 ? 0 : x;
    const sy = Math.abs(y) < 0.01 ? 0 : y;
    if (String(sx) === (el.dataset.sx ?? "0") && String(sy) === (el.dataset.sy ?? "0")) continue;
    el.dataset.sx = String(sx);
    el.dataset.sy = String(sy);
    el.style.translate = sx || sy ? `${sx}px ${sy}px` : "";
  }
}

function schedule() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(run);
}

function watch() {
  if (observer) return;
  observer = new MutationObserver(schedule);
  observer.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["class", "style"] });
  window.addEventListener("resize", schedule);
  document.addEventListener("transitionend", schedule, true);
}

/** `use:snap` on an icon's svg. */
export function snap(el: SVGSVGElement) {
  icons.add(el);
  watch();
  schedule();
  return {
    destroy() {
      icons.delete(el);
    },
  };
}
