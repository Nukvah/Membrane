<!-- The updater's two dialogs (update_view.rs, docs/design/source/updater): What's new, opened
     from the sidebar card or Settings › About, and Updating, the few seconds before Membrane
     closes to install. -->
<script lang="ts">
  import { view, call, set } from "../../view.svelte";
  import { Icon, PillButton } from "../../lib/controls";
  import appIcon from "../../../../data/icon/app-256.png";
  import Dialog from "./Dialog.svelte";

  const U = (k: string): any => view["UpdateData." + k];
  // Phases: 1 available, 2 downloading, 3 ready, 4 installing, 5 updated, 6 failed.
  const phase = $derived(Number(U("phase") ?? 0));
  // Kinds: 0 Windows installer, 1 apt, 2 anything else (the release page).
  const kind = $derived(Number(U("kind") ?? 0));
  const notes = $derived((U("notes") ?? []) as string[]);
  const steps = $derived((U("steps") ?? []) as string[]);
  const step = $derived(Number(U("step") ?? 0));
  const ready = $derived(phase === 3);

  function close() {
    set("UpdateData.dialog-open", false);
  }
  function later() {
    call("UpdateData.later");
  }
  function go() {
    call("UpdateData.go");
  }
</script>

{#if phase === 4}
  <Dialog icon="refresh" bare width={440} title="Updating to {U('version') ?? ''}" text="Back in a few seconds">
    <div class="steps">
      {#each steps as s, i}
        <div class:done={i < step} class:now={i === step}>
          <span class="dot">{#if i < step}<Icon name="check" size={12} weight={2.6} />{/if}</span>{s}
        </div>
      {/each}
    </div>
    <div class="pbar"><i style:width="{Math.min(100, ((step + 0.6) / Math.max(1, steps.length)) * 100)}%"></i></div>
    <p class="quiet"><Icon name="info" size={14} />The window disappears for a moment. You don't need to do anything.</p>
  </Dialog>
{:else if U("dialog-open") && phase === 5}
  <!-- Just updated: what this version brought, from its own release notes. -->
  <Dialog
    icon="list"
    image={appIcon}
    width={580}
    title="What's new in Membrane {U('version') ?? ''}"
    text={U("dialog-sub") ?? ""}
    enterLabel="close"
    escLabel="close"
    onenter={close}
    oncancel={close}
  >
    <ul class="notes first">
      {#each notes as n}<li>{n}</li>{/each}
    </ul>
    <button class="lnk" onclick={() => call("UpdateData.open-page")}><Icon name="open" size={14} />Full release notes on GitHub</button>

    {#snippet buttons()}
      <PillButton icon="check" label="Close" accent onclick={close} />
    {/snippet}
  </Dialog>
{:else if U("dialog-open")}
  <Dialog
    icon="download"
    image={appIcon}
    width={580}
    title={kind === 2 ? `Membrane ${U("version") ?? ""} is out` : `Membrane ${U("version") ?? ""} is ready`}
    text={U("dialog-sub") ?? ""}
    enterLabel={kind === 0 ? (ready ? "restart" : "update") : kind === 1 ? "update" : "download"}
    escLabel="later"
    onenter={go}
    oncancel={kind === 0 ? later : close}
  >
    {#if notes.length}
      <h4><Icon name="list" size={15} />What's new</h4>
      <ul class="notes">
        {#each notes as n}<li>{n}</li>{/each}
      </ul>
    {/if}
    <button class="lnk" onclick={() => call("UpdateData.open-page")}><Icon name="open" size={14} />Full release notes on GitHub</button>
    {#if kind !== 2}
      <div class="facts">
        {#if U("size-text")}<span class="chip"><Icon name="download" size={14} />{U("size-text")}</span>{/if}
        {#if U("trust-text")}<span class="chip ok"><Icon name="shield" size={14} />{U("trust-text")}</span>{/if}
      </div>
    {/if}
    <div class="how">
      <Icon name={kind === 2 ? "info" : "refresh"} size={15} />
      <span>{kind === 2 ? "This copy can't update itself. Download opens the release page; run the installer there and your torrents and settings stay." : (U("how-text") ?? "")}</span>
    </div>

    {#snippet buttons()}
      <button class="quietpill" onclick={() => call("UpdateData.skip")}><Icon name="close" size={15} />Skip this version</button>
      <PillButton icon="clock" label="Later" onclick={kind === 0 ? later : close} />
      <PillButton
        icon={kind === 0 ? "refresh" : kind === 1 ? "shield" : "open"}
        label={kind === 0 ? (ready ? "Restart to update" : "Update now") : kind === 1 ? "Update now" : "Download"}
        accent
        onclick={go}
      />
    {/snippet}
  </Dialog>
{/if}

<style>
  h4 { display: flex; align-items: center; gap: 8px; margin: 20px 0 8px; font-size: 13px; font-weight: 500; }
  h4 :global(svg) { color: var(--ink-faint); }
  .notes { display: flex; flex-direction: column; gap: 7px; margin: 0 0 12px; padding: 0; list-style: none; }
  .notes.first { margin-top: 20px; }
  .notes li { display: flex; gap: 10px; color: var(--ink-dim); line-height: 1.45; }
  .notes li::before { content: ""; flex: none; width: 5px; height: 5px; margin-top: 7px; border-radius: 3px; background: var(--accent); }
  .lnk { display: inline-flex; align-items: center; gap: 5px; margin-top: 14px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .notes + .lnk { margin-top: 0; }
  .lnk:hover { text-decoration: underline; }
  .facts { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
  .chip { display: inline-flex; align-items: center; gap: 6px; height: 26px; padding: 0 10px 0 8px; border-radius: 13px; background: var(--field); color: var(--ink-dim); font-size: 12px; font-weight: 400; }
  .chip.ok { background: var(--pill-ok); color: var(--up); }
  .how { display: flex; gap: 10px; margin-top: 14px; padding: 11px 13px; border-radius: 10px; background: var(--field); color: var(--ink-dim); font-size: 12.5px; line-height: 1.5; }
  .how :global(svg) { flex: none; margin-top: 1px; color: var(--ink-faint); }
  .quietpill {
    display: inline-flex; flex: none; align-items: center; gap: 7px; height: 34px; padding: 0 13px 0 11px;
    border: 0; border-radius: 17px; background: none; color: var(--ink-dim); font-weight: 400;
  }
  .quietpill:hover { background: var(--field); color: var(--ink); }

  .steps { display: flex; flex-direction: column; gap: 10px; margin: 18px 0 4px; }
  .steps div { display: flex; align-items: center; gap: 10px; color: var(--ink-faint); }
  .steps div.done { color: var(--ink-dim); }
  .steps div.now { color: var(--ink); font-weight: 400; }
  .dot { position: relative; display: grid; flex: none; place-items: center; width: 20px; height: 20px; border-radius: 10px; box-shadow: inset 0 0 0 1.5px var(--line); }
  .done .dot { background: var(--up); box-shadow: none; color: #FFFFFF; }
  .now .dot { box-shadow: inset 0 0 0 2px var(--line); }
  .now .dot::after { content: ""; position: absolute; inset: 0; border: 2px solid transparent; border-top-color: var(--accent); border-radius: 10px; animation: spin 0.8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .pbar { position: relative; height: 6px; margin-top: 16px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .pbar i { position: absolute; inset: 0 auto 0 0; border-radius: 3px; background: var(--bar-down); transition: width 0.4s ease-out; }
  .quiet { display: flex; align-items: center; gap: 7px; margin: 12px 0 2px; color: var(--ink-faint); font-size: 12.5px; }
</style>
