<!-- Remove asks first: what goes (name, where its files are, how much is on disk), a note
     when it matters (unfinished, seeding, a private tracker), and one box to delete the
     files too, unticked unless Shift+Del opened it. Ticked, it turns red and says the files
     are deleted for good, and so does the button. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call } from "../../view.svelte";
  import { Icon, PillButton } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";

  import Dialog from "./Dialog.svelte";

  type Info = {
    rows: { name: string; path: string; size: string; folder: boolean }[];
    disk: string;
    drives: string;
    seeding: number;
    private: number;
    unfinished: number;
    percent: string;
  };

  let info: Info | undefined = $state();
  let del = $state(!!view["remove-delete-files"]);

  onMount(async () => {
    info = (await call("remove-info")) as Info;
  });

  const n = $derived(info?.rows.length ?? 0);
  const one = $derived(n === 1);
  const shown = $derived(info ? info.rows.slice(0, n > 4 ? 3 : 4) : []);
  const notes = $derived.by(() => {
    const out: [IconName, string][] = [];
    if (!info) return out;
    if (info.seeding) {
      const who = one ? "It stops seeding" : `${info.seeding} of them stop seeding`;
      out.push(info.private
        ? ["lock", `${who}, and ${one ? "its" : "their"} private tracker${info.private > 1 ? "s" : ""} will see it gone.`]
        : ["arrow-up-long", `${who}.`]);
    } else if (info.unfinished) {
      out.push(["arrow-down-long", one ? `It isn't finished: ${info.percent} downloaded.` : `${info.unfinished} of them aren't finished.`]);
    }
    return out;
  });
  const where = $derived(info?.drives ? ` on ${info.drives}` : "");

  const confirm = () => call("remove-confirm", del);
  const cancel = () => call("remove-cancel");
</script>

<Dialog
  icon="trash"
  tone="danger"
  title={(view["remove-title"] as string) ?? "Remove?"}
  text={one ? "It leaves the list. Its files stay where they are unless you tick the box below." : "They leave the list. Their files stay where they are unless you tick the box below."}
  enterLabel="remove"
  onenter={confirm}
  oncancel={cancel}
>
  {#if info}
    <div class="what">
      {#each shown as r}
        <div class="it">
          <Icon name={r.folder ? "folder" : "file"} size={16} />
          <div class="n"><div>{r.name}</div><small>{r.path}</small></div>
          <span class="z">{r.size}</span>
        </div>
      {/each}
      {#if n > shown.length}
        <div class="it more"><Icon name="list" size={16} /><div class="n">and {n - shown.length} more</div></div>
      {/if}
    </div>
    {#each notes as [icon, text]}
      <div class="warn"><Icon name={icon} size={14} /><span>{text}</span></div>
    {/each}
    <button class="chk" class:on={del} onclick={() => (del = !del)}>
      <span class="box">{#if del}<Icon name="check" size={13} weight={2.6} />{/if}</span>
      <span>
        <b>Also delete the downloaded files</b>
        {#if del}
          <small><Icon name="alert" size={13} />{info.disk}{where} is deleted for good, not moved to the Recycle Bin.</small>
        {:else}
          <small>{info.disk}{where}. Unticked, they stay, and you can add {one ? "the torrent" : "them"} again later.</small>
        {/if}
      </span>
    </button>
  {/if}
  {#snippet buttons()}
    <PillButton icon="close" label="Cancel" onclick={cancel} />
    {#if del}
      <PillButton icon="trash" label="Remove and delete files" danger onclick={confirm} />
    {:else}
      <PillButton icon="trash" label={one ? "Remove" : `Remove ${n}`} accent onclick={confirm} />
    {/if}
  {/snippet}
</Dialog>

<style>
  .what { margin: 16px 0 0; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .it { display: flex; align-items: center; gap: 10px; min-height: 40px; padding: 8px 12px; border-top: 1px solid var(--line-soft); }
  .it:first-child { border-top: 0; }
  .it :global(svg) { flex: none; color: var(--ink-dim); }
  .n { flex: 1; min-width: 0; }
  .n div { overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .n small { display: block; margin-top: 1px; overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .z { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }
  .more { min-height: 34px; color: var(--ink-faint); }
  .warn { display: flex; align-items: flex-start; gap: 8px; margin: 12px 0 0; color: var(--ink-faint); font-size: 12.5px; line-height: 1.45; }
  .warn :global(svg) { flex: none; margin-top: 1px; }
  .chk {
    display: flex; align-items: flex-start; gap: 11px; width: 100%; margin: 14px 0 0; padding: 12px;
    border: 0; border-radius: 10px; background: var(--field); color: var(--ink); text-align: left;
  }
  .chk.on { background: var(--destroy-tile); }
  .box {
    display: grid; flex: none; place-items: center; width: 18px; height: 18px; margin-top: 1px;
    border-radius: 5px; background: var(--raised); box-shadow: inset 0 0 0 1.5px var(--ink-faint); color: #FFFFFF;
  }
  .chk.on .box { background: #DC2626; box-shadow: none; }
  .chk b { display: block; font-weight: 500; }
  .chk small { display: block; margin-top: 3px; color: var(--ink-dim); font-size: 12.5px; line-height: 1.45; }
  .chk.on small { color: var(--destroy); }
  .chk small :global(svg) { display: inline; margin-right: 3px; vertical-align: -2px; }
</style>
