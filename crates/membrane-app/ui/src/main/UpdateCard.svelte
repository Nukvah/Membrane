<!-- The update card at the foot of the sidebar, above the totals (update_view.rs,
     docs/design/source/updater): downloading, ready, updated (once) or didn't download.
     × hides it until the next start. -->
<script lang="ts">
  import { view, call, set } from "../view.svelte";
  import { Icon } from "../lib/controls";

  const U = (k: string): any => view["UpdateData." + k];
  // Phases: 1 available, 2 downloading, 3 ready, 4 installing (the Updating dialog shows instead), 5 updated, 6 failed.
  const phase = $derived(Number(U("phase") ?? 0));
  const kind = $derived(Number(U("kind") ?? 0));
  const shown = $derived(!U("card-hidden") && [1, 2, 3, 5, 6].includes(phase));
  const pct = $derived(Math.round(Math.max(0, Math.min(1, Number(U("progress") ?? 0))) * 100));
  const tone = $derived(phase === 5 ? "ok" : phase === 6 ? "bad" : "");
</script>

{#if shown}
  <div class="card {tone}">
    <button class="x" title="Hide until next start" aria-label="Hide" onclick={() => call("UpdateData.dismiss")}>
      <Icon name="close" size={12} />
    </button>
    <div class="hd">
      <span class="tl"><Icon name={phase === 5 ? "check" : phase === 6 ? "alert" : "download"} size={16} /></span>
      <div>
        <b>{U("card-title") ?? ""}</b>
        {#if phase !== 5 && phase !== 6}<small>{phase === 2 ? `Membrane ${U("version") ?? ""}` : (U("card-text") ?? "")}</small>{/if}
      </div>
    </div>
    {#if phase === 2}
      <div class="pbar"><i style:width="{pct}%"></i></div>
      <div class="pl">Downloading…<span>{pct}%</span></div>
    {:else if phase === 5 || phase === 6}
      {#if U("card-text")}<p>{U("card-text")}</p>{/if}
    {/if}
    {#if U("card-button") && phase !== 2}
      <button class="go" class:plain={phase === 6} onclick={() => call("UpdateData.go")}>
        <Icon name={phase === 6 ? "refresh" : kind === 2 ? "open" : kind === 1 ? "shield" : "refresh"} size={15} />{U("card-button")}
      </button>
    {/if}
    {#if phase === 5}
      <button class="lnk" onclick={() => call("UpdateData.open-page")}><Icon name="info" size={14} />What's new</button>
    {:else if phase !== 6 && (U("notes") ?? []).length}
      <button class="lnk" onclick={() => set("UpdateData.dialog-open", true)}><Icon name="info" size={14} />What's new</button>
    {/if}
  </div>
{/if}

<style>
  .card {
    position: relative; margin: 0 0 10px; padding: 12px; border-radius: 12px;
    background: var(--pill); box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .hd { display: flex; align-items: flex-start; gap: 10px; padding-right: 18px; }
  .tl { display: grid; flex: none; place-items: center; width: 30px; height: 30px; border-radius: 9px; background: var(--row-icon-selected); color: var(--accent); }
  .ok .tl { background: var(--pill-ok); color: var(--up); }
  .bad .tl { background: var(--peach-strong); color: var(--warn); }
  .hd b { display: block; padding-top: 1px; font-weight: 500; line-height: 1.3; }
  .hd small { display: block; margin-top: 2px; color: var(--ink-faint); font-size: 12px; }
  p { margin: 9px 0 0; color: var(--ink-dim); font-size: 12.5px; line-height: 1.45; }
  .x { position: absolute; top: 8px; right: 8px; display: grid; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 11px; background: none; color: var(--ink-faint); }
  .x:hover { background: var(--field); color: var(--ink); }
  .go {
    display: flex; align-items: center; justify-content: center; gap: 7px; width: 100%; height: 32px; margin-top: 11px;
    border: 0; border-radius: 16px; background: var(--accent); color: var(--on-accent); font-weight: 500; box-shadow: var(--accent-glow);
  }
  .go:hover { background: var(--accent-hover); }
  .go.plain { background: var(--field); color: var(--ink); box-shadow: none; }
  .go.plain:hover { background: var(--side-on); }
  .lnk { display: flex; align-items: center; justify-content: center; gap: 5px; width: 100%; margin-top: 8px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:hover { text-decoration: underline; }
  .pbar { position: relative; height: 6px; margin-top: 11px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .pbar i { position: absolute; inset: 0 auto 0 0; border-radius: 3px; background: var(--bar-down); transition: width 0.3s linear; }
  .pl { display: flex; margin-top: 6px; color: var(--ink-faint); font-size: 12px; }
  .pl span { margin-left: auto; }
</style>
