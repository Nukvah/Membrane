<!-- The torrent's completion in the top bar of its pages (Files, Peers, Trackers, Info, Piece
     map), right after the page title (approved design: docs/design/source/completion-bar).
     A ring in the torrent list's colours (blue downloading, grey paused, red stuck, faint
     turning dashes queued) or a green check for seeding and completed, then the big word
     ("63%", "Seeding") over a quiet line. The bar's bottom edge doubles as a page wide
     progress line, shimmering while data moves, like the list's bars. -->
<script lang="ts">
  import { view } from "../view.svelte";
  import { Icon } from "../lib/controls";

  const progress = $derived(Math.max(0, Math.min(1, (view["DetailData.head-progress"] ?? 0) as number)));
  // main.rs row_tone: 0 downloading, 1 seeding, 2 paused, 3 queued or checking,
  // 4 stalled, 5 error, 6 finished and stopped.
  const kind = $derived(
    ["down", "seed", "paused", "queued", "stuck", "stuck", "complete"][(view["DetailData.head-tone"] ?? 2) as number] ??
      "paused",
  );
  const big = $derived((view["DetailData.head-big"] ?? "") as string);
  const line = $derived((view["DetailData.head-line"] ?? "") as string);
  /** "ratio 1.42 · ↑ 1.2 MB/s": the upload part shows in green. */
  const parts = $derived(line.split(" · "));
  const R = 11.5;
  const C = 2 * Math.PI * R;
</script>

{#if big}
  <div class="done {kind}">
    {#if kind === "seed" || kind === "complete"}
      <span class="ck"><Icon name="check" size={15} weight={2.6} /></span>
    {:else}
      <svg class="ring" viewBox="0 0 26 26" aria-hidden="true">
        <circle class="tr" cx="13" cy="13" r={R} />
        {#if progress > 0}<circle class="fill" cx="13" cy="13" r={R} stroke-dasharray="{C * progress} {C}" />{/if}
      </svg>
    {/if}
    <div class="nums">
      <b>{big}</b>
      <span>{#each parts as x, i}{i ? " · " : ""}<span class:up={x.startsWith("↑")}>{x}</span>{/each}</span>
    </div>
  </div>
  <div class="edge {kind}"><i style:width="{(kind === 'seed' || kind === 'complete' ? 1 : progress) * 100}%"></i></div>
{/if}

<style>
  .done {
    display: flex;
    flex: none;
    align-items: center;
    gap: 10px;
    height: 30px;
    min-width: 0;
    margin-left: 2px;
    padding-left: 14px;
    border-left: 1px solid var(--line);
  }
  .ring { flex: none; width: 26px; height: 26px; transform: rotate(-90deg); }
  .ring circle { fill: none; stroke-width: 3; }
  .tr { stroke: var(--bar-track); }
  .fill { stroke-linecap: round; transition: stroke-dasharray 0.6s ease; }
  .ck { display: grid; flex: none; place-items: center; width: 26px; height: 26px; border-radius: 50%; background: var(--bar-done); color: #fff; }
  .nums { display: flex; flex-direction: column; min-width: 0; line-height: 1.3; white-space: nowrap; }
  .nums b { font-size: 15px; font-weight: 500; }
  .nums > span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; }
  .up { color: var(--up); }
  .down .fill { stroke: var(--bar-down); }
  .seed b { color: var(--bar-done); }
  .paused .fill { stroke: var(--bar-paused); }
  .stuck .fill { stroke: var(--bar-stuck); }
  .stuck b, .stuck .nums > span { color: var(--bar-stuck); }
  .queued .tr { stroke: var(--bar-paused); stroke-dasharray: 2 3; opacity: 0.7; animation: turn 6s linear infinite; }
  @keyframes turn { to { stroke-dashoffset: -30; } }

  /* The bar's bottom line, page wide: the torrent's progress bar. */
  .edge { position: absolute; right: 0; bottom: -1px; left: 0; height: 3px; overflow: hidden; background: var(--bar-track); pointer-events: none; }
  .edge i { position: absolute; inset: 0 auto 0 0; overflow: hidden; transition: width 0.6s ease; }
  .edge.down i { background: var(--bar-down); }
  .edge.seed i, .edge.complete i { background: var(--bar-done); }
  .edge.paused i { background: var(--bar-paused); }
  .edge.stuck i { background: var(--bar-stuck); }
  .edge.queued {
    background: linear-gradient(-45deg, var(--bar-paused) 25%, transparent 25% 50%, var(--bar-paused) 50% 75%, transparent 75%) 0 0 / 8px 8px;
    opacity: 0.6;
    animation: drift 1.4s linear infinite;
  }
  .edge.queued i { display: none; }
  @keyframes drift { to { background-position: 8px 0; } }
  .edge.down i::before, .edge.seed i::before {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: -200px;
    width: 200px;
    background: linear-gradient(90deg, transparent, var(--shine) 50%, transparent);
    animation: shimmer 2.2s cubic-bezier(0.4, 0, 0.2, 1) infinite;
  }
  @keyframes shimmer { to { left: 100%; } }
  @media (prefers-reduced-motion: reduce) {
    .edge.down i::before, .edge.seed i::before { display: none; }
    .edge.queued, .queued .tr { animation: none; }
  }
</style>
