<!-- Add feed and Edit feed: paste an address, Membrane reads it once and shows what it found
     (name, items, whether they carry magnet links), then a name, how often, and on Add an
     optional "download everything new" that makes a rule for this feed. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call } from "../../view.svelte";
  import { Icon, PillButton, Toggle } from "../../lib/controls";
  import Dialog from "../menus/Dialog.svelte";
  import { EVERY, everyLabel, type Feed } from "./feeds";

  let { edit, onclose }: { edit?: Feed; onclose: () => void } = $props();

  type Probe = { state: "reading" | "found" | "failed"; url: string; title?: string; line?: string; why?: string; ttl?: number } | null;
  const probe = $derived((view["FeedsData.probe"] ?? null) as Probe);
  const def = $derived(Number(view["FeedsData.settings"]?.["every_min"] ?? 30));

  // svelte-ignore state_referenced_locally
  let url = $state(edit?.rawUrl ?? "");
  // svelte-ignore state_referenced_locally
  let name = $state(edit?.name ?? "");
  // svelte-ignore state_referenced_locally
  let every = $state(edit?.everyMin ?? 0);
  let everything = $state(false);
  let input: HTMLInputElement;

  const web = (u: string) => /^https?:\/\/\S+\.\S+/i.test(u.trim());
  const mine = $derived(probe && probe.url === url.trim() ? probe : null);
  const ttl = $derived(mine?.ttl ?? edit?.ttl ?? 0);
  const changed = $derived(!!edit && url.trim() !== edit.rawUrl);
  // Adding needs a look that found a feed; editing only when the address changed.
  const ready = $derived(web(url) && (edit && !changed ? true : mine?.state === "found"));

  let timer: ReturnType<typeof setTimeout> | undefined;
  function typed() {
    clearTimeout(timer);
    if (!web(url) || (edit && !changed)) return;
    timer = setTimeout(() => call("FeedsData.look", url.trim()), 500);
  }

  onMount(() => {
    input.focus();
    input.select();
    return () => {
      clearTimeout(timer);
      call("FeedsData.look-cancel");
    };
  });

  function confirm() {
    if (!ready) return;
    if (edit) call("FeedsData.edit", edit.id, url.trim(), name.trim(), every);
    else call("FeedsData.add", url.trim(), name.trim(), every, everything);
    onclose();
  }
  function remove() {
    if (edit) call("FeedsData.remove", edit.id);
    onclose();
  }
</script>

<Dialog
  icon="rss"
  title={edit ? "Edit feed" : "Add a feed"}
  text={edit ? "" : "Paste the address of an RSS or Atom feed. Membrane reads it once now to show what it holds."}
  width={560}
  enterLabel={edit ? "save" : "add"}
  onenter={confirm}
  oncancel={onclose}
>
  <label class="field" class:bad={mine?.state === "failed"}>
    <Icon name="link" size={16} />
    <input bind:this={input} bind:value={url} oninput={typed} spellcheck="false" placeholder="https://…" aria-label="Feed address" />
  </label>

  {#if mine}
    <div class="found">
      {#if mine.state === "reading"}
        <span class="mono wait"><Icon name="refresh" size={15} /></span>
        <div class="ft"><b>Reading the feed…</b><small>{mine.url}</small></div>
      {:else if mine.state === "found"}
        <span class="mono">{(mine.title || "?")[0].toUpperCase()}</span>
        <div class="ft"><b>{mine.title || "A feed without a name"}</b><small>{mine.line}</small></div>
        <span class="ok"><Icon name="check" size={13} weight={2.4} />Looks good</span>
      {:else}
        <span class="mono badm"><Icon name="alert" size={15} /></span>
        <div class="ft"><b>That didn't work</b><small>{mine.why}</small></div>
      {/if}
    </div>
  {/if}

  <div class="rows">
    <div class="r">
      <span class="l">Name</span>
      <label class="mini"><input bind:value={name} placeholder={mine?.title || edit?.name || "From the feed"} aria-label="Name" /></label>
    </div>
    <div class="r">
      <span class="l">Check every{#if ttl}<small>The feed asks for {ttl} min at least</small>{/if}</span>
      <span class="choice" role="radiogroup" aria-label="Check every">
        {#each EVERY as m}
          <button role="radio" aria-checked={every === m} class:on={every === m} disabled={m > 0 && m < ttl}
            onclick={() => (every = m)}>{everyLabel(m, def)}</button>
        {/each}
      </span>
    </div>
    {#if !edit}
      <div class="r">
        <span class="l">Download everything new<small>Makes a rule for this feed; what's there now is left alone</small></span>
        <Toggle bind:on={everything} label="Download everything new" />
      </div>
    {/if}
  </div>

  {#snippet buttons()}
    {#if edit}<span class="left"><PillButton icon="trash" label="Remove feed" danger onclick={remove} /></span>{/if}
    <PillButton icon="close" label="Cancel" onclick={onclose} />
    <PillButton icon={edit ? "check" : "plus"} label={edit ? "Save" : "Add feed"} accent disabled={!ready} onclick={confirm} />
  {/snippet}
</Dialog>

<style>
  .field {
    display: flex; align-items: center; gap: 8px; height: 38px; margin: 16px 0 0; padding: 0 12px;
    border-radius: 9px; background: var(--field); box-shadow: inset 0 0 0 1.5px var(--accent); color: var(--ink-faint);
  }
  .field.bad { box-shadow: inset 0 0 0 1.5px var(--destroy); }
  input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); font-weight: 400; }
  input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .found { display: flex; align-items: center; gap: 12px; margin-top: 12px; padding: 10px 12px; border-radius: 10px; background: var(--surface); box-shadow: inset 0 0 0 1px var(--line); }
  .mono { display: grid; flex: none; place-items: center; width: 32px; height: 32px; border-radius: 9px; background: var(--row-icon-selected); color: var(--accent); font-size: 15px; font-weight: 600; }
  .mono.wait :global(svg) { animation: spin 1.2s linear infinite; }
  .mono.badm { background: var(--pill-error); color: var(--danger); }
  @keyframes spin { to { transform: rotate(360deg); } }
  .ft { display: flex; flex: 1; flex-direction: column; gap: 2px; min-width: 0; }
  .ft b { font-weight: 500; }
  .ft small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .ok { display: inline-flex; flex: none; align-items: center; gap: 4px; height: 22px; padding: 0 9px 0 7px; border-radius: 11px; background: var(--pill-ok); color: var(--up); font-size: 11.5px; font-weight: 500; }
  .rows { margin-top: 8px; }
  .r { display: flex; align-items: center; gap: 14px; min-height: 50px; border-bottom: 1px solid var(--line-soft); }
  .r:last-child { border-bottom: 0; }
  .l { display: flex; flex: 1; flex-direction: column; gap: 2px; font-weight: 500; }
  .l small { color: var(--ink-faint); font-size: 12px; font-weight: 300; }
  .mini { display: flex; width: 240px; height: 32px; padding: 0 10px; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); }
  .mini:focus-within { border-color: var(--accent); }
  .choice { display: inline-flex; height: 32px; padding: 2px; border-radius: 8px; background: var(--field); }
  .choice button { padding: 0 10px; border: 1px solid transparent; border-radius: 6px; background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; white-space: nowrap; }
  .choice button:disabled { opacity: 0.4; }
  .choice button.on { border-color: var(--line); background: var(--surface); color: var(--ink); font-weight: 500; }
  .left { margin-right: auto; }
  @media (prefers-reduced-motion: reduce) { .mono.wait :global(svg) { animation: none; } }
</style>
