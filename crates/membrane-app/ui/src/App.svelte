<script lang="ts">
  // Still the step 1 placeholder page, now in the Quiet native look. The real screens come
  // with the next steps of the move to Tauri, each designed first.
  import { onMount, tick } from "svelte";
  import { view, frame, start } from "./view.svelte";
  import { followTheme } from "./lib/theme.svelte";
  import { CaptionButtons, dragWindow } from "./lib/controls";

  followTheme();

  onMount(async () => {
    await start();
    await tick();
    // Made hidden, shown once the first state is drawn: no blank flash.
    await frame("shown");
  });
</script>

<header class="bar" use:dragWindow>
  <span class="title">{view["list-title"] ?? ""}</span>
  <span class="count">{view["torrent-count"] ?? 0}</span>
  <span class="speeds">
    <span class="down">↓ {view["total-down"] ?? ""}</span>
    <span class="up">↑ {view["total-up"] ?? ""}</span>
  </span>
  <div class="captions"><CaptionButtons /></div>
</header>

<main>
  {#each view["torrents"] ?? [] as t (t.id)}
    <div class="row">
      <span class="name">{t.name}</span>
      <span class="line">{t.percent} · {t.line}</span>
    </div>
  {/each}
  {#if view["notice"]}<p class="notice">{view["notice"]}</p>{/if}
</main>

<style>
  :global(#app) { display: flex; flex-direction: column; }
  .bar {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 8px) 0 18px;
    border-bottom: 1px solid var(--line);
    background: var(--surface);
  }
  .title { font-size: 15px; font-weight: 600; }
  .count { color: var(--ink-faint); }
  .speeds { flex: 1; display: flex; justify-content: flex-end; gap: 14px; color: var(--ink-dim); }
  .down { color: var(--down); }
  .up { color: var(--up); }
  .captions { position: absolute; top: 0; right: 0; }
  main { flex: 1; overflow: auto; }
  .row {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 3px;
    height: 58px;
    padding: 0 18px;
    border-bottom: 1px solid var(--line-soft);
  }
  .name { font-weight: 500; }
  .line { color: var(--ink-dim); font-size: 12px; }
  .notice {
    position: fixed;
    bottom: 12px;
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: 8px 14px;
    border-radius: 8px;
    background: var(--raised);
    color: var(--notice-ink);
    box-shadow: 0 4px 14px var(--shadow);
  }
</style>
