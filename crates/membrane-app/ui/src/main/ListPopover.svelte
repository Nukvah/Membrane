<!-- A card under a top bar pill (the Sort menu, the filter menu): left edge under the pill,
     kept inside the window. Closes on Esc or a click outside the card and the pill. -->
<script lang="ts">
  import { onMount, tick, type Snippet } from "svelte";

  let {
    anchor,
    width,
    onclose,
    children,
  }: { anchor: HTMLElement; width: number; onclose: () => void; children: Snippet } = $props();

  let card: HTMLDivElement;
  let x = $state(0);
  let y = $state(0);

  async function place() {
    await tick();
    const a = anchor.getBoundingClientRect();
    x = Math.max(6, Math.min(a.left, window.innerWidth - width - 12));
    y = a.bottom + 6;
  }

  onMount(() => {
    place();
    const outside = (e: PointerEvent) => {
      const t = e.target as Node;
      if (!card.contains(t) && !anchor.contains(t)) onclose();
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onclose();
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", esc);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", esc);
      window.removeEventListener("resize", place);
    };
  });
</script>

<div class="pop" bind:this={card} style:left="{x}px" style:top="{y}px" style:width="{width}px">
  {@render children()}
</div>

<style>
  .pop {
    position: fixed;
    z-index: 900;
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 12px 8px 8px;
    border-radius: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 2px 6px #0000001a, 0 16px 40px #00000033;
  }
  :global([data-theme="dark"]) .pop {
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 16px 40px #000000b3;
  }
  /* Shared parts of the list's popovers. */
  .pop :global(.ph) { display: flex; align-items: center; gap: 8px; padding: 0 8px 6px; font-size: 14px; font-weight: 500; }
  .pop :global(.ph svg) { color: var(--ink-faint); }
  .pop :global(.ph small) { margin-left: auto; color: var(--ink-faint); font-size: 12px; font-weight: 400; }
  .pop :global(.sub) { display: flex; align-items: center; gap: 8px; padding: 10px 8px 4px; color: var(--ink-faint); font-size: 12px; }
  .pop :global(.sub small) { margin-left: auto; display: inline-flex; align-items: center; gap: 4px; font-size: 12px; }
  .pop :global(.opt) {
    display: flex; align-items: center; gap: 10px; width: 100%; height: 34px; padding: 0 8px;
    border: 0; border-radius: 7px; background: none; color: var(--ink); font-weight: 400; text-align: left;
  }
  .pop :global(.opt:hover), .pop :global(.opt.kb) { background: var(--field); }
  .pop :global(.opt > svg:first-child) { color: var(--ink-dim); }
  .pop :global(.opt.on) { font-weight: 500; }
  .pop :global(.opt.on > svg:first-child) { color: var(--accent); }
  .pop :global(.opt .lb) { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .pop :global(.opt .lb small) { margin-left: 6px; color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .pop :global(.opt .h) { color: var(--ink-faint); font-size: 12px; white-space: nowrap; }
  .pop :global(.opt .ck) { color: var(--accent); }
  .pop :global(hr) { height: 1px; margin: 6px 8px; border: 0; background: var(--line); }
  .pop :global(.note) { display: flex; align-items: flex-start; gap: 8px; padding: 8px 8px 4px; color: var(--ink-faint); font-size: 12px; line-height: 1.45; }
  .pop :global(.note svg) { margin-top: 1px; }
  .pop :global(mark) { border-radius: 3px; padding: 0 1px; background: var(--hit); color: inherit; }
</style>
