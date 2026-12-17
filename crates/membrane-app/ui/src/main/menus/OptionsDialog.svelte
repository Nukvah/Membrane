<!-- Torrent settings, from the list's right-click menu: this torrent's own speed limits,
     when it stops seeding (Settings' rule, or its own), and Pieces in order. Settings rows:
     the label and a hint on the left, the controls on the right. -->
<script lang="ts">
  import { view, call, set } from "../../view.svelte";
  import { Icon, NumberBox, PillButton, Segmented, Toggle } from "../../lib/controls";
  import Dialog from "./Dialog.svelte";

  const O = (k: string) => view[`OptionsData.${k}`];
  const put = (k: string, v: unknown) => set(`OptionsData.${k}`, v);
  const own = $derived(O("seed-mode") === 1);

  const save = () => call("OptionsData.save");
  const cancel = () => call("OptionsData.cancel");

</script>

<Dialog icon="gear" title="Torrent settings" text={(O("name") as string) ?? ""} width={560}
  enterLabel="save" onenter={save} oncancel={cancel}>
  <div class="rows">
    {#each [["down", "Download limit", "arrow-down-long"], ["up", "Upload limit", "arrow-up-long"]] as [k, label, icon]}
      <div class="row">
        <Icon name={icon as "arrow-down-long"} size={16} />
        <div class="l"><b>{label}</b><small>{O(`${k}-on`) ? "On top of the limits in Settings" : "Only the limits in Settings"}</small></div>
        {#if O(`${k}-on`)}
          <NumberBox label={label} value={(O(`${k}-value`) as string) ?? ""} width={84}
            oninput={(v) => put(`${k}-value`, v)} />
          <Segmented options={["KB/s", "MB/s"]} current={(O(`${k}-unit`) as number) ?? 1}
            label="{label} unit" onchange={(i) => put(`${k}-unit`, i)} />
        {/if}
        <Toggle on={!!O(`${k}-on`)} {label} onchange={(on) => put(`${k}-on`, on)} />
      </div>
    {/each}
    <div class="row">
      <Icon name="arrow-up-long" size={16} />
      <div class="l"><b>Stop seeding</b><small>{own ? "This torrent's own rule" : `As in Settings: ${O("seed-global") ?? ""}`}</small></div>
      <Segmented options={["As in Settings", "Its own"]} current={own ? 1 : 0} label="Stop seeding"
        onchange={(i) => put("seed-mode", i)} />
    </div>
    {#if own}
      <div class="row sub">
        <span class="gap"></span>
        <div class="l"><small>Stop at the ratio or after the days, whichever comes first; empty for no limit.</small></div>
        <NumberBox label="Ratio" suffix="ratio" width={96} value={(O("seed-ratio") as string) ?? ""} oninput={(v) => put("seed-ratio", v)} />
        <NumberBox label="Days" suffix="days" width={96} value={(O("seed-days") as string) ?? ""} oninput={(v) => put("seed-days", v)} />
        <Segmented options={["Pause", "Remove"]} current={(O("seed-then") as number) ?? 0} label="Then"
          onchange={(i) => put("seed-then", i)} />
      </div>
    {/if}
    <div class="row">
      <Icon name="sort" size={16} />
      <div class="l"><b>Pieces in order</b><small>Each file from its start, to watch a video while it downloads</small></div>
      <Toggle on={!!O("in-order")} label="Pieces in order" onchange={(on) => put("in-order", on)} />
    </div>
  </div>
  {#snippet buttons()}
    <PillButton icon="close" label="Cancel" onclick={cancel} />
    <PillButton icon="check" label="Save" accent onclick={save} />
  {/snippet}
</Dialog>

<style>
  .rows { margin: 14px 0 0; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .row { display: flex; align-items: center; gap: 10px; min-height: 52px; padding: 8px 12px; border-top: 1px solid var(--line-soft); }
  .row:first-child { border-top: 0; }
  .row > :global(svg) { flex: none; color: var(--ink-dim); }
  .row.sub { min-height: 0; padding-top: 0; border-top: 0; }
  .gap { width: 16px; flex: none; }
  .l { flex: 1; min-width: 0; }
  .l b { display: block; font-weight: 400; }
  .l small { display: block; margin-top: 2px; color: var(--ink-faint); font-size: 12px; line-height: 1.4; }
</style>
