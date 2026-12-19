<!-- The Trackers page: replaces the list for one torrent, with the same glass top bar and
     36 px rows as Peers. A summary line, then one row per tracker: its address (host in ink),
     status (the reason when it fails), what it last reported and when it is asked next. DHT,
     peer exchange and local network sit under a quiet "Other sources" label. Add tracker opens
     a field at the top of the list that takes one address or a pasted list. A selected
     tracker fills the bottom bar: Announce, Copy address, Edit and Remove. -->
<script lang="ts">
  import { tick } from "svelte";
  import { view, call } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, dragWindow } from "../lib/controls";
  import Completion from "./Completion.svelte";
  import type { IconName } from "../lib/icons";

  let { title, onback }: { title: string; onback: () => void } = $props();

  type Tracker = {
    url: string;
    scheme: string;
    host: string;
    rest: string;
    status: number;
    label: string;
    seeds: string;
    leeches: string;
    peers: string;
    next: string;
  };
  /** A web seed (BEP 19/17): an HTTP server with the torrent's files. */
  type WebSeed = { url: string; scheme: string; host: string; rest: string; status: number; label: string; got: string; speed: string };
  type Source = {
    title: string; state: string; on: boolean; found: string; connected: string; extra: string;
    /** DHT scrape (BEP 33) while paused or queued: "~16 seeds · ~60 peers". */
    scrape?: string;
  };

  // Sort keys as detail_view.rs numbers them.
  const columns: { label: string; key: number; right?: boolean; hint?: string }[] = [
    { label: "Address", key: 5 },
    { label: "Status", key: 0 },
    { label: "Seeds", key: 2, right: true, hint: "What the tracker counts in the whole swarm" },
    { label: "Leeches", key: 3, right: true, hint: "What the tracker counts in the whole swarm" },
    { label: "Peers", key: 1, right: true, hint: "Peers it gave you in its last answer" },
    { label: "Next announce", key: 4, right: true },
  ];
  // Status number (0 asking … 4 stopped) to its look.
  const tones = ["asking", "ok", "slow", "bad", "off"];
  const sourceIcons: Record<string, IconName> = { "DHT": "globe", "Peer exchange": "people", "Local network": "monitor" };

  const trackers = $derived((view["DetailData.trackers"] ?? []) as Tracker[]);
  const seeds = $derived((view["DetailData.web-seeds"] ?? []) as WebSeed[]);
  const sources = $derived((view["DetailData.sources"] ?? []) as Source[]);
  const sortKey = $derived((view["DetailData.tracker-sort"] ?? 0) as number);
  const desc = $derived(!!view["DetailData.tracker-desc"]);
  const live = $derived(!!view["DetailData.live"]);

  let picked: string | null = $state(null);
  const chosen = $derived(trackers.find((t) => t.url === picked));
  const chosenSeed = $derived(seeds.find((w) => w.url === picked));
  $effect(() => {
    if (picked && !chosen && !chosenSeed) picked = null;
  });

  // The add field; `editing` is the address being replaced.
  let adding = $state(false);
  /** What the add field adds: a tracker (top of the list) or a web seed (in its section). */
  let kind: "tracker" | "seed" = $state("tracker");
  let editing: string | null = $state(null);
  let text = $state("");
  let field: HTMLTextAreaElement | undefined = $state();
  const multi = $derived(text.includes("\n"));
  let copied = $state(false);

  function sortBy(key: number) {
    if (key === sortKey) call("DetailData.tracker-sort-order", !desc);
    else call("DetailData.tracker-sort-pick", key);
  }

  async function openAdd(value = "", replaces: string | null = null, what: "tracker" | "seed" = "tracker") {
    adding = true;
    kind = what;
    editing = replaces;
    text = value;
    await tick();
    field?.focus();
    field?.select();
  }

  function closeAdd() {
    adding = false;
    editing = null;
    text = "";
  }

  function commit() {
    const value = text.trim();
    if (!value) return closeAdd();
    const what = kind === "seed" ? "web-seed" : "tracker";
    if (editing && value !== editing) call(`DetailData.remove-${what}`, editing);
    if (value !== editing) call(`DetailData.add-${what}`, value);
    closeAdd();
  }

  function keys(e: KeyboardEvent) {
    if (e.key === "Escape") closeAdd();
    // Enter adds; Shift+Enter starts another line for a list.
    else if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      commit();
    }
  }

  function grow(el: HTMLTextAreaElement) {
    el.style.height = "34px";
    if (el.value.includes("\n")) el.style.height = Math.min(120, el.scrollHeight) + "px";
  }

  async function copy(url: string) {
    await navigator.clipboard.writeText(url);
    copied = true;
    setTimeout(() => (copied = false), 1400);
  }

  function remove(url: string, what = "tracker") {
    call(`DetailData.remove-${what}`, url);
    picked = null;
  }
</script>

<section class="page">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="scroll" class:picked={!!chosen || !!chosenSeed} onclick={(e) => { if (!(e.target as Element).closest(".row, .add, .head")) picked = null; }}>
    {#if trackers.length}
      <div class="sum">
        <b>{view["DetailData.tracker-head"] ?? ""}</b>
        <span class="note">{view["DetailData.tracker-note"] ?? ""}</span>
      </div>
      <div class="head grid">
        {#each columns as c (c.key)}
          <button class:r={c.right} class:on={c.key === sortKey} title={c.hint} onclick={() => sortBy(c.key)}>
            {c.label}
            {#if c.key === sortKey}<Icon name={desc ? "chevron-down" : "chevron-up"} size={11} />{/if}
          </button>
        {/each}
      </div>
    {/if}

    {#if adding && kind === "tracker"}{@render addRow()}{/if}

    {#each trackers as t (t.url)}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="row grid" class:sel={t.url === picked} title={t.url} onclick={() => (picked = picked === t.url ? null : t.url)}>
        <span class="url"><span class="faint">{t.scheme}</span>{t.host}<span class="faint">{t.rest}</span></span>
        <span class="st {tones[t.status] ?? 'off'}"><i class="dot"></i><span>{t.label}</span></span>
        <span class="r num" class:z={!t.seeds || t.seeds === "0"}>{t.seeds || "–"}</span>
        <span class="r num" class:z={!t.leeches || t.leeches === "0"}>{t.leeches || "–"}</span>
        <span class="r num" class:z={!t.peers || t.peers === "0"}>{t.peers || "–"}</span>
        <span class="r next">{t.next || "–"}</span>
      </div>
    {/each}

    {#if !trackers.length && !(adding && kind === "tracker")}
      <div class="empty">
        <span class="tile"><Icon name="link" size={22} /></span>
        <h2>No trackers</h2>
        <p>This torrent finds peers through DHT, peer exchange and the local network only. Add a tracker to reach more of the swarm.</p>
        <PillButton icon="plus" label="Add tracker" onclick={() => openAdd()} />
      </div>
    {/if}

    <div class="label">
      <span>Web seeds</span>
      <button class="lnk" onclick={() => openAdd("", null, "seed")}><Icon name="plus" size={13} />Add web seed</button>
    </div>
    {#if adding && kind === "seed"}{@render addRow()}{/if}
    {#each seeds as w (w.url)}
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
      <div class="row grid ws" class:sel={w.url === picked} title={w.url} onclick={() => (picked = picked === w.url ? null : w.url)}>
        <span class="url"><Icon name="globe" size={15} /><span class="faint">{w.scheme}</span>{w.host}<span class="faint">{w.rest}</span></span>
        <span class="st {tones[w.status] ?? 'off'}"><i class="dot"></i><span>{w.label}</span></span>
        <span class="r num got" class:z={!w.got}>{w.got ? `${w.got} got` : "–"}</span>
        <span class="r spd" class:on={!!w.speed}>{w.speed ? `↓ ${w.speed}` : "–"}</span>
      </div>
    {/each}
    {#if !seeds.length && !(adding && kind === "seed")}
      <p class="wnote">None. A web seed is a web server that has the same files; Membrane fetches pieces from it when peers are slow or missing.</p>
    {/if}

    {#if sources.length}
      <div class="label"><span>Other sources</span><span>Change in Settings › Connection</span></div>
      {#each sources as s (s.title)}
        <div class="row src">
          <span class="name"><Icon name={sourceIcons[s.title] ?? "globe"} size={16} />{s.title}</span>
          <span class="st" class:ok={s.on} class:off={!s.on}>
            {#if s.state.startsWith("Off for")}<Icon name="lock" size={13} />{:else}<i class="dot"></i>{/if}<span>{s.state}</span>
          </span>
          <span class="found">{#if s.scrape}{s.scrape}{:else if s.found}<b>{s.found}</b> found{#if s.connected && s.connected !== "0"}{" · "}{s.connected} connected{/if}{/if}</span>
          <span class="r extra">{s.extra}</span>
        </div>
      {/each}
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <PillButton round icon="arrow-left-long" label="Back" onclick={onback} />
    <div class="title">
      <h1>Trackers</h1>
      <span>{title}</span>
    </div>
    <Completion />
    <span class="grow"></span>
    {#if trackers.length}
      <PillButton icon="refresh" label="Announce now" disabled={!live} onclick={() => call("reannounce-selected")} />
      <PillButton icon="plus" label="Add tracker" onclick={() => openAdd()} />
    {/if}
    <div class="captions"><CaptionButtons /></div>
  </header>

  {#if chosen}
    <footer class="glass bottom">
      <span class="who"><span class="nm">{chosen.host}</span> <span class="sub">{chosen.label}</span></span>
      <PillButton icon="refresh" label="Announce" disabled={!live} onclick={() => call("DetailData.announce-tracker", chosen.url)} />
      <PillButton icon={copied ? "check" : "copy"} label={copied ? "Copied" : "Copy address"} onclick={() => copy(chosen.url)} />
      <PillButton icon="edit" label="Edit" onclick={() => openAdd(chosen.url, chosen.url)} />
      <PillButton round icon="trash" label="Remove tracker" onclick={() => remove(chosen.url)} />
    </footer>
  {:else if chosenSeed}
    <footer class="glass bottom">
      <span class="who"><Icon name="globe" size={15} /><span class="nm">{chosenSeed.host}</span> <span class="sub">Web seed · {chosenSeed.label}</span></span>
      <PillButton icon={copied ? "check" : "copy"} label={copied ? "Copied" : "Copy address"} onclick={() => copy(chosenSeed.url)} />
      <PillButton icon="edit" label="Edit" onclick={() => openAdd(chosenSeed.url, chosenSeed.url, "seed")} />
      <PillButton round icon="trash" label="Remove web seed" onclick={() => remove(chosenSeed.url, "web-seed")} />
    </footer>
  {/if}
</section>

{#snippet addRow()}
  <div class="add">
    <div class="box" class:multi>
      <textarea
        bind:this={field}
        bind:value={text}
        class:multi
        rows="1"
        spellcheck="false"
        placeholder={kind === "seed" ? "Web seed address, or paste a list" : "Tracker address, or paste a list"}
        oninput={(e) => grow(e.currentTarget)}
        onkeydown={keys}
      ></textarea>
      <button class="ghost" onclick={closeAdd}><Icon name="close" size={14} />Cancel</button>
      <PillButton accent icon={editing ? "check" : "plus"} label={editing ? "Save" : "Add"} onclick={commit} />
    </div>
    {#if kind === "seed"}
      <p class="hint">http:// or https://, the folder or file the torrent's files are in. A pasted list adds one per line.</p>
    {:else}
      <p class="hint">udp://, http:// or https://. A pasted list adds one tracker per line; ones already here are skipped.</p>
    {/if}
  </div>
{/snippet}

<style>
  /* The rows scroll under the glass bars, as in the torrent list. */
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: var(--bar-height) 0 24px;
  }
  .scroll.picked { padding-bottom: 72px; }
  .scroll::-webkit-scrollbar-track { margin-top: var(--bar-height); }
  .scroll.picked::-webkit-scrollbar-track { margin-bottom: 57px; }
  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 12px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .top {
    top: 0;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 14px;
    border-bottom: 1px solid var(--line);
  }
  .bottom { bottom: 0; height: 56px; gap: 8px; padding: 0 12px 0 24px; border-top: 1px solid var(--line); }
  .captions { position: absolute; top: 0; right: 0; }
  .title { display: flex; flex-direction: column; min-width: 0; line-height: 1.3; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .title span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .grow { flex: 1; }
  .who { display: flex; flex: 1; gap: 8px; min-width: 0; font-size: 13px; }
  .who .nm { overflow: hidden; font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
  .who .sub { flex: none; color: var(--ink-faint); }

  .sum { display: flex; align-items: baseline; gap: 14px; padding: 22px 24px 12px; }
  .sum b { flex: none; font-size: 13.5px; font-weight: 500; }
  .note { min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }

  .grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 196px 70px 70px 70px 118px;
    align-items: center;
    padding: 0 24px;
  }
  .head { height: 32px; border-bottom: 1px solid var(--line); }
  .head button {
    display: flex;
    align-items: center;
    gap: 3px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    font-size: 12px;
    white-space: nowrap;
  }
  .head button:hover { color: var(--ink-dim); }
  .head button.r { justify-content: flex-end; }
  .head button.on { color: var(--ink); font-weight: 500; }
  .r { text-align: right; }

  .row { position: relative; height: 36px; font-size: 13px; }
  .row:hover { background: var(--surface-soft); }
  .row.sel { background: var(--row-selected); }
  .url { min-width: 0; overflow: hidden; padding-right: 16px; text-overflow: ellipsis; white-space: nowrap; user-select: text; }
  .faint { color: var(--ink-faint); }
  .st { display: flex; align-items: center; gap: 8px; min-width: 0; color: var(--ink-dim); font-size: 12.5px; white-space: nowrap; }
  .st span { overflow: hidden; text-overflow: ellipsis; }
  .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--bar-paused); }
  .st.ok .dot { background: var(--up); }
  .st.asking { color: var(--accent); }
  .st.asking .dot { background: var(--accent); animation: pulse 1.1s ease-in-out infinite; }
  .st.slow { color: var(--warn); }
  .st.slow .dot { background: var(--warn); }
  .st.bad { color: var(--bar-stuck); }
  .st.bad .dot { background: var(--bar-stuck); }
  .st.off { color: var(--ink-faint); }
  @keyframes pulse { 50% { opacity: 0.25; } }
  @media (prefers-reduced-motion: reduce) { .st.asking .dot { animation: none; } }
  .num { color: var(--ink-dim); }
  .num.z { color: var(--ink-faint); }
  .next { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }

  .label {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    height: 46px;
    padding: 0 24px 6px;
    border-bottom: 1px solid var(--line-soft);
    color: var(--ink-faint);
    font-size: 12px;
  }
  .src {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 196px 210px 118px;
    align-items: center;
    padding: 0 24px;
  }
  .ws .url { display: flex; align-items: center; }
  .ws .url :global(svg) { flex: none; margin-right: 9px; color: var(--accent); }
  .ws .got { grid-column: 3 / 5; }
  .ws .spd { grid-column: 5 / 7; color: var(--ink-faint); font-size: 12.5px; }
  .ws .spd.on { color: var(--down, var(--accent)); font-weight: 500; }
  .wnote { margin: 0; padding: 11px 24px 4px; color: var(--ink-faint); font-size: 12.5px; line-height: 1.5; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12px; font-weight: 500; }
  .lnk:hover { text-decoration: underline; }
  .who :global(svg) { flex: none; align-self: center; color: var(--accent); }
  .name { display: flex; align-items: center; gap: 10px; }
  .name :global(svg) { color: var(--ink-faint); }
  .found { color: var(--ink-dim); font-size: 12.5px; }
  .found b { color: var(--ink); font-weight: 500; }
  .extra { color: var(--ink-faint); font-size: 12.5px; white-space: nowrap; }

  .add { padding: 12px 24px; border-bottom: 1px solid var(--line-soft); }
  .box { display: flex; align-items: center; gap: 8px; }
  .box.multi { align-items: flex-end; }
  textarea {
    flex: 1;
    height: 34px;
    max-height: 120px;
    padding: 9px 15px;
    overflow: hidden;
    border: 0;
    border-radius: 17px;
    outline: 0;
    background: var(--field);
    color: var(--ink);
    font: inherit;
    line-height: 16px;
    resize: none;
    box-shadow: inset 0 0 0 1px var(--pill-line);
  }
  textarea.multi { overflow: auto; border-radius: 12px; }
  textarea:focus { box-shadow: inset 0 0 0 1px var(--accent); }
  textarea::placeholder { color: var(--ink-faint); }
  .ghost {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 7px;
    height: 34px;
    padding: 0 13px 0 11px;
    border: 0;
    border-radius: 999px;
    background: none;
    color: var(--ink-dim);
    font-weight: 500;
  }
  .ghost:hover { background: var(--field); color: var(--ink); }
  .hint { margin: 7px 0 0 15px; color: var(--ink-faint); font-size: 12px; }

  .empty { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 70px 24px 40px; text-align: center; }
  .empty h2 { margin: 0; font-size: 15px; font-weight: 500; }
  .empty p { max-width: 380px; margin: 0 0 6px; color: var(--ink-faint); line-height: 1.5; }
  .tile { display: grid; place-items: center; width: 46px; height: 46px; margin-bottom: 4px; border-radius: 12px; background: var(--field); color: var(--ink-faint); }
</style>
