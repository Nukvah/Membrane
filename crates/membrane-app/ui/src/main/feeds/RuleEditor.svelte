<!-- A rule's editor on the Feeds page: Match, Episodes, Then, and "In the feed now", a live
     preview of what the rule makes of the items already read. Every change is saved a
     moment after typing stops. -->
<script lang="ts">
  import { view, call } from "../../view.svelte";
  import { Icon, Menu, NumberBox, Toggle, type MenuItem } from "../../lib/controls";
  import { tint, type Feed } from "./feeds";

  let { feeds }: { feeds: Feed[] } = $props();

  type Editor = {
    id: number; name: string; on: boolean; feeds: number[]; must: string; must_not: string; regex: boolean;
    min_gb: number | null; max_gb: number | null; episodes_once: boolean; from_episode: string; paused: boolean; notify: boolean;
    since: string; folderLabel: string; folderPath: string; folderFav: boolean; folderDefault: boolean;
    favorites: { label: string; path: string }[]; problem: string;
  };
  type Preview = { summary: string; old: number; rows: { title: string; take: boolean; why: string; hits: [number, number][] }[] };

  const live = $derived(view["FeedsData.editor"] as Editor);
  const preview = $derived((view["FeedsData.preview"] ?? { summary: "", old: 0, rows: [] }) as Preview);

  // The fields being edited: taken from the app when another rule is picked, sent back as typed.
  let ed: Editor = $state(structuredClone($state.snapshot(view["FeedsData.editor"])) as Editor);
  let min = $state("");
  let max = $state("");
  let shownId = -1;
  $effect.pre(() => {
    if (live && live.id !== shownId) {
      shownId = live.id;
      ed = structuredClone($state.snapshot(live)) as Editor;
      min = live.min_gb == null ? "" : String(live.min_gb);
      max = live.max_gb == null ? "" : String(live.max_gb);
    }
  });

  let timer: ReturnType<typeof setTimeout> | undefined;
  function save(now = false) {
    clearTimeout(timer);
    const send = () => call("FeedsData.rule-set", $state.snapshot(ed));
    if (now) send();
    else timer = setTimeout(send, 250);
  }
  function num(t: string): number | null {
    const v = parseFloat(t.replace(",", "."));
    return Number.isFinite(v) && v > 0 ? v : null;
  }

  const byId = $derived(new Map(feeds.map((f) => [f.id, f])));
  const others = $derived(feeds.filter((f) => !ed.feeds.includes(f.id)));

  let feedBtn: HTMLButtonElement | undefined = $state();
  let feedMenu = $state(false);
  const feedItems = $derived<MenuItem[]>([
    ...others.map((f) => ({ label: f.name, icon: "rss" as const })),
    { label: "All feeds", icon: "list", separator: others.length > 0, strong: ed.feeds.length === 0 },
  ]);
  function pickFeed(i: number) {
    feedMenu = false;
    ed.feeds = i < others.length ? [...ed.feeds, others[i].id] : [];
    save(true);
  }

  let folderBtn: HTMLButtonElement | undefined = $state();
  let folderMenu = $state(false);
  const folderItems = $derived<MenuItem[]>([
    ...live.favorites.map((f) => ({ label: f.label, icon: "heart" as const, strong: !live.folderDefault && f.path === live.folderPath })),
    { label: "Default folder", icon: "folder", separator: live.favorites.length > 0, strong: live.folderDefault },
    { label: "Another folder…", icon: "open" },
  ]);
  function pickFolder(i: number) {
    folderMenu = false;
    const favs = live.favorites;
    if (i < favs.length) call("FeedsData.rule-folder", ed.id, favs[i].path);
    else if (i === favs.length) call("FeedsData.rule-folder", ed.id, "");
    else call("FeedsData.rule-browse", ed.id);
  }

  // A title split into plain and highlighted parts (UTF-16 offsets from the app).
  function parts(t: string, hits: [number, number][]) {
    const out: { s: string; hit: boolean }[] = [];
    let at = 0;
    for (const [a, b] of hits) {
      if (a < at) continue;
      if (a > at) out.push({ s: t.slice(at, a), hit: false });
      out.push({ s: t.slice(a, b), hit: true });
      at = b;
    }
    if (at < t.length) out.push({ s: t.slice(at), hit: false });
    return out;
  }
</script>

<div class="col">
  <div class="rhead">
    <span class="mono"><Icon name="funnel" size={17} weight={2.1} /></span>
    <div class="fh"><b>{ed.name || "Unnamed rule"}</b><small>{live.since}</small></div>
    <span class="grow"></span>
    <button class="quiet" onclick={() => call("FeedsData.rule-duplicate", ed.id)}><Icon name="copy" size={14} />Duplicate</button>
    <button class="ibtn" title="Delete rule" aria-label="Delete rule" onclick={() => call("FeedsData.rule-remove", ed.id)}><Icon name="trash" size={15} /></button>
    <Toggle bind:on={ed.on} label="Rule on" onchange={() => save(true)} />
  </div>

  <section class="sec">
    <h3><span class="hi"><Icon name="funnel" size={16} /></span>Match<span class="h">every field must agree</span></h3>
    <div class="row">
      <div class="t"><b>Name</b></div>
      <div class="c"><label class="field w"><Icon name="edit" size={15} /><input bind:value={ed.name} oninput={() => save()} aria-label="Name" /></label></div>
    </div>
    <div class="row">
      <div class="t"><b>In feeds</b><small>Or All feeds, also ones added later</small></div>
      <div class="c wrap">
        {#if !ed.feeds.length}
          <span class="fchip"><Icon name="list" size={14} />All feeds</span>
        {/if}
        {#each ed.feeds as id (id)}
          {@const f = byId.get(id)}
          {#if f}
            <span class="fchip">
              <span class="mono s" style:--h={tint(f)}>{f.name[0]?.toUpperCase()}</span>{f.name}
              <button aria-label="Remove {f.name}" onclick={() => { ed.feeds = ed.feeds.filter((x) => x !== id); save(true); }}><Icon name="close" size={12} weight={2} /></button>
            </span>
          {/if}
        {/each}
        {#if others.length || ed.feeds.length}
          <button class="quiet" bind:this={feedBtn} onclick={() => (feedMenu = !feedMenu)}><Icon name="plus" size={14} />Feed</button>
        {/if}
      </div>
    </div>
    <div class="row">
      <div class="t"><b>Must contain</b>
        <small>{#if ed.regex}A regular expression{:else}Every word · <code>a | b</code> either · <code>*</code> any text{/if}</small></div>
      <div class="c"><label class="field w" class:bad={!!live.problem}><Icon name="check" size={15} /><input bind:value={ed.must} oninput={() => save()} spellcheck="false" aria-label="Must contain" placeholder="Words in the title" /></label></div>
    </div>
    <div class="row">
      <div class="t"><b>Must not contain</b><small>Any one of these skips the item</small></div>
      <div class="c"><label class="field w"><Icon name="close" size={15} /><input bind:value={ed.must_not} oninput={() => save()} spellcheck="false" aria-label="Must not contain" placeholder="Nothing" /></label></div>
    </div>
    <div class="row">
      <div class="t"><b>Size</b><small>Empty for any</small></div>
      <div class="c">
        <NumberBox label="At least" bind:value={min} placeholder="–" suffix="GB" width={92} ondone={() => { ed.min_gb = num(min); save(true); }} />
        <span class="to">to</span>
        <NumberBox label="At most" bind:value={max} placeholder="–" suffix="GB" width={92} ondone={() => { ed.max_gb = num(max); save(true); }} />
      </div>
    </div>
    <div class="row">
      <div class="t"><b>Use regular expressions</b><small>For the two text fields; for experts</small></div>
      <div class="c"><Toggle bind:on={ed.regex} label="Use regular expressions" onchange={() => save(true)} /></div>
    </div>
    {#if live.problem}<div class="gnote bad"><Icon name="alert" size={15} />{live.problem}</div>{/if}
  </section>

  <section class="sec">
    <h3><span class="hi"><Icon name="list" size={16} /></span>Episodes</h3>
    <div class="row">
      <div class="t"><b>Download each episode once</b><small>Knows S02E06, 2x06 and dates like 2026-12-21; the first release wins</small></div>
      <div class="c"><Toggle bind:on={ed.episodes_once} label="Download each episode once" onchange={() => save(true)} /></div>
    </div>
    <div class="row">
      <div class="t"><b>Starting from</b><small>Older episodes are left alone</small></div>
      <div class="c"><label class="field s"><input bind:value={ed.from_episode} oninput={() => save()} placeholder="Any" aria-label="Starting from" spellcheck="false" /></label></div>
    </div>
  </section>

  <section class="sec">
    <h3><span class="hi"><Icon name="download" size={16} /></span>Then</h3>
    <div class="row">
      <div class="t"><b>Save to</b><small>{live.folderDefault ? "The default folder, as Add torrent" : "A favourite folder, or any other"}</small></div>
      <div class="c">
        <span class="folderbox" title={live.folderPath}>
          {#if live.folderFav}<span class="fav"><Icon name="heart" size={15} filled /></span>{:else}<Icon name="folder" size={15} />{/if}{live.folderLabel}<small>{live.folderPath}</small>
        </span>
        <button class="btn" bind:this={folderBtn} onclick={() => (folderMenu = !folderMenu)}>Change…</button>
      </div>
    </div>
    <div class="row">
      <div class="t"><b>Start</b></div>
      <div class="c">
        <span class="choice" role="radiogroup" aria-label="Start">
          <button role="radio" aria-checked={!ed.paused} class:on={!ed.paused} onclick={() => { ed.paused = false; save(true); }}><Icon name="play" size={14} />Right away</button>
          <button role="radio" aria-checked={ed.paused} class:on={ed.paused} onclick={() => { ed.paused = true; save(true); }}><Icon name="pause" size={14} />Paused</button>
        </span>
      </div>
    </div>
    <div class="row">
      <div class="t"><b>Notify when it adds something</b></div>
      <div class="c"><Toggle bind:on={ed.notify} label="Notify when it adds something" onchange={() => save(true)} /></div>
    </div>
  </section>

  <section class="sec">
    <h3><span class="hi"><Icon name="search" size={16} /></span>In the feed now<span class="h">{preview.summary}</span></h3>
    {#if preview.rows.length}
      <div class="prev">
        {#each preview.rows as p}
          <div class="pv" class:take={p.take}>
            <span class="pk"><Icon name={p.take ? "check" : "dash"} size={14} weight={2.4} /></span>
            <span class="pt" title={p.title}>{#each parts(p.title, p.hits) as m}{#if m.hit}<mark>{m.s}</mark>{:else}{m.s}{/if}{/each}</span>
            <span class="pw">{p.why}</span>
          </div>
        {/each}
      </div>
    {:else}
      <p class="empty">{ed.must.trim() ? "Nothing in its feeds matches yet." : "Type in Must contain to see what it would take."}</p>
    {/if}
    {#if preview.old}
      <div class="tilebar">
        <Icon name="download" size={16} />
        <span class="t">A rule only takes items that arrive after it is made. {preview.old === 1 ? "One match is" : `${preview.old} matches are`} already here.</span>
        <button class="btn acc" onclick={() => call("FeedsData.rule-take-old", ed.id)}>Download {preview.old === 1 ? "it" : `these ${preview.old}`}</button>
      </div>
    {/if}
  </section>
</div>

{#if feedMenu && feedBtn}
  <Menu anchor={feedBtn} width={240} items={feedItems} onpick={pickFeed} onclose={() => (feedMenu = false)} />
{/if}
{#if folderMenu && folderBtn}
  <Menu anchor={folderBtn} width={240} items={folderItems} onpick={pickFolder} onclose={() => (folderMenu = false)} />
{/if}

<style>
  .col { padding-top: 18px; }
  .rhead { display: flex; align-items: center; gap: 12px; padding-bottom: 6px; }
  .fh { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .fh b { font-size: 14px; font-weight: 500; }
  .fh small { color: var(--ink-faint); font-size: 12px; }
  .grow { flex: 1; }
  .mono {
    display: grid; flex: none; place-items: center; width: 34px; height: 34px; border-radius: 9px;
    background: var(--field); color: var(--ink-dim);
  }
  .mono.s { width: 18px; height: 18px; border-radius: 5px; background: color-mix(in srgb, var(--h) 14%, var(--surface)); color: var(--h); font-size: 10.5px; font-weight: 600; }
  .c.wrap { flex-wrap: wrap; max-width: 420px; }
  .field.w { width: 300px; }
  .field.s { width: 110px; }
  .field.bad { border-color: var(--destroy); }
  code { padding: 0 4px; border-radius: 4px; background: var(--field); font: 400 11.5px "Roboto Mono", monospace; }
  .fchip { display: inline-flex; align-items: center; gap: 7px; height: 30px; padding: 0 6px 0 7px; border-radius: 15px; background: var(--row-icon-selected); font-weight: 400; white-space: nowrap; }
  .fchip > :global(svg) { color: var(--accent); }
  .fchip button { display: grid; place-items: center; width: 18px; height: 18px; padding: 0; border: 0; border-radius: 9px; background: none; color: var(--ink-dim); }
  .fchip button:hover { background: #0000000f; color: var(--ink); }
  .folderbox { display: inline-flex; align-items: center; gap: 8px; max-width: 340px; height: 32px; padding: 0 12px 0 10px; overflow: hidden; border-radius: 8px; background: var(--field); font-weight: 400; white-space: nowrap; }
  .folderbox .fav { display: flex; color: var(--fav); }
  .folderbox small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; }
  .gnote.bad { color: var(--destroy); }
  .prev { margin: 10px 0 4px; padding: 4px; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .pv { display: flex; align-items: center; gap: 10px; height: 34px; padding: 0 10px; border-radius: 7px; color: var(--ink-faint); }
  .pv.take { color: var(--ink); }
  .pk { display: grid; flex: none; place-items: center; width: 20px; height: 20px; border-radius: 10px; background: var(--field); color: var(--ink-faint); }
  .take .pk { background: var(--pill-ok); color: var(--up); }
  .pt { flex: 1; min-width: 0; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  mark { padding: 0 2px; border-radius: 3px; background: var(--hit); color: inherit; }
  .pv:not(.take) mark { background: color-mix(in srgb, var(--hit) 45%, transparent); }
  .pw { flex: none; font-size: 12px; }
  .take .pw { color: var(--up); }
  .empty { margin: 14px 0 4px; color: var(--ink-faint); }
  .tilebar { margin-top: 12px; }
</style>
