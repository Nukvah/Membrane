<!-- A right-click menu: the list popovers' card at the pointer (`at`), or beside a menu item
     (`beside`, for a submenu), kept inside the window: it flips up near the bottom and left
     near the right edge. Closes on Esc, a click outside or the window losing focus. Arrow
     keys move between items, Enter picks, → opens a submenu and ← closes it. -->
<script lang="ts">
  import { onMount, tick, type Snippet } from "svelte";

  let {
    at,
    beside,
    width = 288,
    sub = false,
    onclose,
    onleft,
    children,
  }: {
    at?: { x: number; y: number };
    beside?: DOMRect;
    width?: number;
    sub?: boolean;
    onclose: () => void;
    /** ← in a submenu: back to its menu. */
    onleft?: () => void;
    children: Snippet;
  } = $props();

  let card: HTMLDivElement;
  let x = $state(-9999);
  let y = $state(0);

  async function place() {
    await tick();
    const h = card.offsetHeight;
    const W = window.innerWidth;
    const H = window.innerHeight;
    if (beside) {
      x = beside.right - 4 + width > W - 8 ? beside.left - width + 4 : beside.right - 4;
      y = Math.min(beside.top - 6, H - 8 - h);
    } else if (at) {
      x = at.x + width > W - 8 ? Math.max(8, at.x - width) : at.x;
      y = at.y + h > H - 8 ? Math.max(8, at.y - h) : at.y;
      if (y + h > H - 8) y = Math.max(8, H - 8 - h);
    }
  }

  function items(): HTMLElement[] {
    return [...card.querySelectorAll<HTMLElement>("[data-mi]:not(:disabled)")];
  }

  function key(e: KeyboardEvent) {
    const list = items();
    const i = list.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      e.stopPropagation();
      const n = list.length;
      if (!n) return;
      const next = i < 0 ? (e.key === "ArrowDown" ? 0 : n - 1) : (i + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
      list[next].focus();
    } else if (e.key === "ArrowRight" && i >= 0 && list[i].dataset.sub !== undefined) {
      e.preventDefault();
      e.stopPropagation();
      list[i].click();
    } else if (e.key === "ArrowLeft" && sub) {
      e.preventDefault();
      e.stopPropagation();
      onleft?.();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (sub) onleft?.();
      else onclose();
    }
  }

  export function focusFirst() {
    items()[0]?.focus();
  }

  onMount(() => {
    place();
    if (sub) tick().then(focusFirst);
    else card.focus();
    const outside = (e: PointerEvent) => {
      const t = e.target as Element;
      if (!t.closest?.(".ctx-menu")) onclose();
    };
    const blur = () => onclose();
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("blur", blur);
    window.addEventListener("resize", blur);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("blur", blur);
      window.removeEventListener("resize", blur);
    };
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  class="ctx-menu"
  class:sub
  role="menu"
  tabindex="-1"
  bind:this={card}
  style:left="{x}px"
  style:top="{y}px"
  style:width="{width}px"
  onkeydown={key}
  oncontextmenu={(e) => e.preventDefault()}
>
  {@render children()}
</div>

<style>
  .ctx-menu {
    position: fixed;
    z-index: 950;
    max-height: calc(100vh - 16px);
    overflow-y: auto;
    padding: 6px;
    border-radius: 12px;
    outline: none;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 2px 6px #0000001a, 0 16px 40px #00000033;
    animation: pop 0.12s ease-out;
    user-select: none;
  }
  :global([data-theme="dark"]) .ctx-menu {
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 16px 40px #000000b3;
  }
  @keyframes pop { from { opacity: 0; transform: scale(0.97); } }
  @media (prefers-reduced-motion: reduce) { .ctx-menu { animation: none; } }

  /* Shared parts of the right-click menus. */
  .ctx-menu :global(.hd) { display: flex; align-items: center; gap: 10px; padding: 6px 8px 8px; }
  .ctx-menu :global(.hd .tl) { flex: 1; min-width: 0; }
  .ctx-menu :global(.hd .t) { overflow: hidden; font-size: 13.5px; font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
  .ctx-menu :global(.hd .s) { margin-top: 2px; overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .ctx-menu :global(.hd .s.bad) { color: var(--bar-stuck); }
  .ctx-menu :global(.hd .tile) {
    display: grid; flex: none; place-items: center; width: 30px; height: 30px; border-radius: 8px;
    background: var(--field); color: var(--ink-dim); font-size: 13px; font-weight: 600;
  }
  .ctx-menu :global(.hd .tile.blue) { background: var(--row-icon-selected); color: var(--accent); }
  .ctx-menu :global(hr) { height: 1px; margin: 5px 8px; border: 0; background: var(--line); }
  .ctx-menu :global(.mi) {
    position: relative; display: flex; align-items: center; gap: 10px; width: 100%; height: 32px;
    padding: 0 8px; border: 0; border-radius: 7px; outline: none; background: none;
    color: var(--ink); font-weight: 400; text-align: left;
  }
  .ctx-menu :global(.mi:hover), .ctx-menu :global(.mi:focus-visible), .ctx-menu :global(.mi.open) { background: var(--field); }
  .ctx-menu :global(.mi > svg:first-child) { color: var(--ink-dim); }
  .ctx-menu :global(.mi .lb) { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ctx-menu :global(.mi .lb small) { margin-left: 6px; color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .ctx-menu :global(.mi .h) { color: var(--ink-faint); font-size: 12px; font-weight: 300; white-space: nowrap; }
  .ctx-menu :global(.mi .h.set) { color: var(--accent); font-weight: 400; }
  .ctx-menu :global(.mi .kbd) {
    padding: 1px 6px; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--line);
    color: var(--ink-faint); font-size: 11px; font-weight: 400; white-space: nowrap;
  }
  .ctx-menu :global(.mi .chev) { color: var(--ink-faint); }
  .ctx-menu :global(.mi:disabled) { color: var(--ink-faint); }
  .ctx-menu :global(.mi:disabled > svg:first-child) { opacity: 0.6; }
  .ctx-menu :global(.mi.lead > svg:first-child) { color: var(--accent); }
  .ctx-menu :global(.mi.danger), .ctx-menu :global(.mi.danger > svg:first-child) { color: var(--destroy); }
  .ctx-menu :global(.mi.danger:hover), .ctx-menu :global(.mi.danger:focus-visible) { background: var(--destroy-tile); }
  .ctx-menu :global(.mi.here) { pointer-events: none; }
  .ctx-menu :global(.mi.here .lb) { font-weight: 500; }
  .ctx-menu :global(.mi .ck) { color: var(--accent); }
  .ctx-menu :global(.mi .fav) { display: grid; color: var(--fav); }
  .ctx-menu :global(.mi .fav svg) { fill: var(--fav-fill); }
  .ctx-menu :global(.sw) { position: relative; flex: none; width: 28px; height: 16px; border-radius: 8px; background: var(--tile-line); transition: background var(--fast); }
  .ctx-menu :global(.sw::after) {
    content: ""; position: absolute; top: 2px; left: 2px; width: 12px; height: 12px; border-radius: 6px;
    background: #FFFFFF; box-shadow: 0 1px 2px #0000003a; transition: left var(--fast);
  }
  .ctx-menu :global(.sw.on) { background: var(--accent); }
  .ctx-menu :global(.sw.on::after) { left: 14px; }
  .ctx-menu :global(.sw.mixed) { background: var(--accent); opacity: 0.55; }
  .ctx-menu :global(.sw.mixed::after) { left: 8px; }
  .ctx-menu :global(.note) { display: flex; align-items: flex-start; gap: 8px; padding: 6px 8px 4px; color: var(--ink-faint); font-size: 12px; line-height: 1.45; }
  .ctx-menu :global(.note svg) { flex: none; margin-top: 1px; }
  .ctx-menu :global(.sub) { display: flex; align-items: center; gap: 8px; padding: 6px 8px 4px; color: var(--ink-faint); font-size: 12px; }
  .ctx-menu :global(.sub small) { margin-left: auto; font-size: 12px; }
</style>
