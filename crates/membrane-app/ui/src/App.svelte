<script lang="ts">
  // Step 1 shell: proves the window and the app talk to each other. The real screens come
  // with steps 2 and 3 of the move to Tauri, each designed first.
  import { onMount, tick } from "svelte";
  import { view, frame, start } from "./view.svelte";

  onMount(async () => {
    await start();
    await tick();
    // Made hidden, shown once the first state is drawn: no blank flash.
    await frame("shown");
  });

  function drag(e: MouseEvent) {
    if (e.button === 0 && e.detail === 1) frame("drag");
  }
</script>

<!-- The title bar: drag to move, double-click to maximize (mouse only, like any title bar). -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="titlebar" onmousedown={drag} ondblclick={() => frame("toggle-maximize")}>
  <span class="title">Membrane</span>
  <span class="speeds">↓ {view["total-down"] ?? ""} · ↑ {view["total-up"] ?? ""}</span>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="buttons" onmousedown={(e) => e.stopPropagation()}>
    <button onclick={() => frame("minimize")} aria-label="Minimize">–</button>
    <button onclick={() => frame("toggle-maximize")} aria-label="Maximize">□</button>
    <button onclick={() => frame("close")} aria-label="Close">✕</button>
  </div>
</div>

<main>
  <h1>{view["list-title"] ?? ""} <small>{view["torrent-count"] ?? 0}</small></h1>
  <ul>
    {#each view["torrents"] ?? [] as t (t.id)}
      <li>
        <span class="name">{t.name}</span>
        <span class="line">{t.percent} · {t.line}</span>
      </li>
    {/each}
  </ul>
  {#if view["notice"]}<p class="notice">{view["notice"]}</p>{/if}
</main>
