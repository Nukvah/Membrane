<!-- Thin track in the limit's colour, a white knob. `pos` is 0 to 1. Arrow keys move it by 5 %. -->
<script lang="ts">
  let {
    pos,
    tint = "var(--accent)",
    label,
    disabled = false,
    onmove,
  }: {
    pos: number;
    tint?: string;
    label: string;
    disabled?: boolean;
    onmove: (pos: number) => void;
  } = $props();

  let track: HTMLDivElement;
  const p = $derived(Math.min(1, Math.max(0, pos)));

  function at(e: PointerEvent) {
    const r = track.getBoundingClientRect();
    onmove(Math.min(1, Math.max(0, (e.clientX - r.left - 9) / (r.width - 18))));
  }
  function down(e: PointerEvent) {
    if (disabled || e.button !== 0) return;
    track.setPointerCapture(e.pointerId);
    at(e);
  }
  function move(e: PointerEvent) {
    if (track.hasPointerCapture(e.pointerId)) at(e);
  }
  function key(e: KeyboardEvent) {
    const step = e.key === "ArrowRight" || e.key === "ArrowUp" ? 0.05 : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -0.05 : 0;
    if (!step || disabled) return;
    e.preventDefault();
    onmove(Math.min(1, Math.max(0, p + step)));
  }
</script>

<div
  bind:this={track}
  class="slider"
  class:disabled
  style:--tint={tint}
  style:--p={p}
  role="slider"
  tabindex={disabled ? -1 : 0}
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={Math.round(p * 100)}
  onpointerdown={down}
  onpointermove={move}
  onkeydown={key}
>
  <span class="rail"></span>
  <span class="fill"></span>
  <span class="knob"></span>
</div>

<style>
  .slider { position: relative; height: 20px; min-width: 60px; cursor: pointer; touch-action: none; }
  .disabled { opacity: 0.45; cursor: default; }
  .rail, .fill { position: absolute; top: 8.5px; left: 0; height: 3px; border-radius: 1.5px; }
  .rail { right: 0; background: var(--slider-track); }
  .fill { width: calc((100% - 18px) * var(--p) + 9px); background: var(--tint); }
  .knob {
    position: absolute;
    top: 1px;
    left: calc((100% - 18px) * var(--p));
    width: 18px;
    height: 18px;
    border-radius: 9px;
    border: 1px solid var(--dialog-line);
    background: #FFFFFF;
    box-shadow: 0 1px 3px #0000001F;
  }
  /* White in dark too, like the toggle's knob: a dark knob was lost against the page. */
  :global([data-theme="dark"]) .knob { border-color: transparent; box-shadow: 0 1px 3px #00000080; }
</style>
