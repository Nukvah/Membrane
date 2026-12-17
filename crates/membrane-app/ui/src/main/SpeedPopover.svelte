<!-- Quick speed limits (docs/design/source/settings-page, "Quick speed limits"): opens from
     the sidebar's Download and Upload. Both global limits, each with its switch, a slider and
     the amount; during scheduled hours the scheduled ones, with a way back to the normal ones.
     The same SettingsData properties as Settings › Speed & data. -->
<script lang="ts">
  import { call } from "../view.svelte";
  import { Icon, LimitSlider } from "../lib/controls";
  import { S, put, showView } from "./settings/settings";
  import Sw from "./settings/Sw.svelte";
  import Amount from "./settings/Amount.svelte";

  let { onclose }: { onclose: () => void } = $props();

  const sched = $derived(!!S("sched-active"));

  function allSettings() {
    put("page", 0);
    showView(1);
    onclose();
  }
</script>

<div class="pop" role="dialog" aria-label="Speed limits">
  <div class="ph"><Icon name="bolt" size={16} />Speed limits<small>for all torrents</small></div>
  {#if sched}
    <div class="sched">
      <Icon name="clock" size={15} />
      <span>Scheduled limits until {S("sched-until") ?? ""}</span>
      <button class="lnk" onclick={() => call("SettingsData.skip-schedule")}><Icon name="undo" size={14} />Use normal limits</button>
    </div>
    {@render fixed(0)}
    {@render fixed(1)}
  {:else}
    {@render limit(0)}
    {@render limit(1)}
  {/if}
  <div class="pf">
    <button class="lnk" onclick={allSettings}><Icon name="gear" size={14} />All speed settings</button>
  </div>
</div>

{#snippet limit(which: number)}
  {@const p = which === 0 ? "down" : "up"}
  {@const label = which === 0 ? "Download limit" : "Upload limit"}
  <div class="qrow" class:off={!S(p + "-on")}>
    <div class="l">
      <span class="lead" class:d={which === 0} class:u={which === 1}><Icon name={which === 0 ? "arrow-down-long" : "arrow-up-long"} size={16} /></span>
      <b>{label}<small>now <span class:d={which === 0} class:u={which === 1}>{S(p + "-now") ?? ""}</span></small></b>
      <Sw k={p + "-on"} {label} />
    </div>
    <div class="ctl">
      <div class="slide">
        <LimitSlider
          pos={Number(S(p + "-pos") ?? 0)}
          tint={which === 0 ? "var(--bar-down)" : "var(--bar-done)"}
          {label}
          onmove={(pos) => call("SettingsData.slider-moved", which, pos)}
        />
      </div>
      <Amount k={p + "-value"} u={p + "-unit"} units={["KB/s", "MB/s"]} {label} />
    </div>
  </div>
{/snippet}

{#snippet fixed(which: number)}
  {@const p = which === 0 ? "sched-down" : "sched-up"}
  {@const label = which === 0 ? "Download limit" : "Upload limit"}
  <div class="qrow">
    <div class="l">
      <span class="lead" class:d={which === 0} class:u={which === 1}><Icon name={which === 0 ? "arrow-down-long" : "arrow-up-long"} size={16} /></span>
      <b>{label}<small>now <span class:d={which === 0} class:u={which === 1}>{S((which === 0 ? "down" : "up") + "-now") ?? ""}</span></small></b>
      <Amount k={p} u={p + "-unit"} units={["KB/s", "MB/s"]} label="Scheduled {label.toLowerCase()}" />
    </div>
  </div>
{/snippet}

<style>
  .pop {
    position: fixed;
    left: 216px;
    bottom: 96px;
    z-index: 20;
    width: 372px;
    padding: 14px 16px 10px;
    border-radius: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 2px 6px #0000001a, 0 16px 40px #00000033;
  }
  .ph { display: flex; align-items: center; gap: 8px; margin-bottom: 4px; font-size: 14px; font-weight: 500; }
  .ph > :global(svg) { color: var(--ink-faint); }
  .ph small { margin-left: auto; color: var(--ink-faint); font-size: 12px; font-weight: 400; }
  .qrow { padding: 12px 0; border-bottom: 1px solid var(--line-soft); }
  .l { display: flex; align-items: center; gap: 10px; }
  .l b { flex: 1; font-weight: 500; }
  .l b small { display: block; margin-top: 1px; color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .lead { display: grid; flex: none; place-items: center; width: 28px; height: 28px; border-radius: 8px; background: var(--field); }
  .d { color: var(--bar-down); }
  .u { color: var(--up); }
  .ctl { display: flex; align-items: center; gap: 10px; margin-top: 10px; padding-left: 38px; }
  .slide { flex: 1; min-width: 0; }
  .off .ctl { opacity: 0.4; }
  .sched { display: flex; align-items: center; gap: 8px; margin: 10px 0 2px; padding: 8px 10px; border-radius: 8px; background: var(--row-icon-selected); font-size: 12.5px; }
  .sched > :global(svg) { color: var(--accent); }
  .sched span { flex: 1; }
  .pf { display: flex; align-items: center; gap: 8px; padding-top: 10px; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:hover { text-decoration: underline; }
</style>
