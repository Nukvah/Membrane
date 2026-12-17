<!-- The theme as three small window previews in the app's own colours (Settings › General
     and the welcome page). -->
<script lang="ts">
  import { S, put } from "./settings";

  const theme = $derived(Number(S("theme") ?? 2));
  const light = { bg: "#FFFFFF", sd: "#F4F4F5", ln: "#E4E4E7", b: "#2563EB", g: "#22A35A" };
  const dark = { bg: "#111113", sd: "#0B0B0C", ln: "#2A2A2E", b: "#60A5FA", g: "#2F9E5E" };
</script>

<div class="themes" role="radiogroup" aria-label="Theme">
  {#each ["Light", "Dark", "Follow system"] as l, i}
    <button class="th" class:on={theme === i} role="radio" aria-checked={theme === i} onclick={() => put("theme", i)}>
      <span class="pv">
        {#if i === 2}
          <span class="half a">{@render half(light)}</span><span class="half b">{@render half(dark)}</span>
        {:else}
          {@render half(i === 0 ? light : dark)}
        {/if}
      </span>
      <span class="lb"><span class="radio"></span>{l}</span>
    </button>
  {/each}
</div>

{#snippet half(c: typeof light)}
  <span class="s" style:background={c.sd}><i style:background={c.ln}></i><i style:background={c.ln}></i><i style:background={c.ln}></i></span>
  <span class="m" style:background={c.bg}>
    <i style:background={c.ln} style:width="70%"></i>
    <i class="b" style:background={c.b} style:width="60%"></i>
    <i style:background={c.ln} style:width="55%"></i>
    <i class="b" style:background={c.g}></i>
  </span>
{/snippet}

<style>
  .themes { display: flex; gap: 12px; }
  .th { display: flex; flex-direction: column; align-items: center; gap: 7px; padding: 0; border: 0; background: none; color: var(--ink-dim); font-weight: 400; }
  .th.on { color: var(--ink); font-weight: 500; }
  .pv { position: relative; display: flex; width: 92px; height: 58px; overflow: hidden; border: 1px solid var(--line); border-radius: 8px; }
  .th.on .pv { border-color: var(--accent); box-shadow: 0 0 0 1px var(--accent); }
  .half { position: absolute; inset: 0; display: flex; }
  .half.a { clip-path: polygon(0 0, 100% 0, 0 100%); }
  .half.b { clip-path: polygon(100% 0, 100% 100%, 0 100%); }
  .s { display: flex; flex-direction: column; gap: 4px; width: 26px; padding: 7px 4px; }
  .s i { height: 3px; border-radius: 2px; }
  .m { display: flex; flex: 1; flex-direction: column; gap: 6px; padding: 8px 7px; }
  .m i { display: block; height: 3px; border-radius: 2px; }
  .m i.b { height: 4px; }
  .lb { display: flex; align-items: center; gap: 6px; }
  .lb .radio { width: 14px; height: 14px; border-radius: 7px; box-shadow: inset 0 0 0 1.5px var(--ink-faint); }
  .th.on .lb .radio { box-shadow: inset 0 0 0 4.5px var(--accent); }
</style>
