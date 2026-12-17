<!-- Settings › Import: bring torrents over from qBittorrent or Transmission. Pick the app,
     look through what was found, choose how, then Import in the glass bar under the page.
     import_view.rs does the reading and the words; this lays them out. -->
<script lang="ts">
  import { view, call, set } from "../../view.svelte";
  import { Check, Icon, Toggle } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import { showView } from "./settings";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import FolderIcon from "./FolderIcon.svelte";

  type Source = { name: string; mono: string; sub: string; path: string; found: boolean };
  type Place = { title: string; path: string; count: string; on: boolean };
  type Line = {
    on: boolean;
    locked: boolean;
    kind: number;
    name: string;
    size: string;
    folder: string;
    label1: string;
    label2: string;
    extra: string;
    state: string;
    tone: number;
    progress: number;
    why: string;
  };
  type Chip = { label: string; count: number };
  type Tile = { value: string; label: string };

  const I = (k: string): any => view["ImportData." + k];
  const sources = $derived((I("sources") ?? []) as Source[]);
  const places = $derived((I("places") ?? []) as Place[]);
  const rows = $derived((I("rows") ?? []) as Line[]);
  const skipped = $derived((I("skipped") ?? []) as Line[]);
  const chips = $derived((I("chips") ?? []) as Chip[]);
  const tiles = $derived((I("tiles") ?? []) as Tile[]);
  const phase = $derived(Number(I("phase") ?? 0));
  const scanning = $derived(!!I("scanning"));
  const note = $derived(String(I("note") ?? ""));
  const ready = $derived(phase === 0 && !scanning && !note);

  // The chips import_view.rs makes: All, Ready, Already in Membrane, Need a look.
  const chipIcons: IconName[] = ["list", "check", "copy", "alert"];
  // Tones: 0 green, 1 blue, 2 grey, 3 orange, 4 faint, 5 dark blue.
  const tones = ["var(--bar-done)", "var(--bar-down)", "var(--bar-paused)", "var(--warn)", "var(--ink-faint)", "var(--accent)"];

  let query = $state("");
  $effect.pre(() => {
    query = String(I("query") ?? "");
  });
  let whereOpen = $state(false);

  function option(k: string, v: unknown) {
    set("ImportData." + k, v);
    call("ImportData.option-changed");
  }
</script>

<div class="col wide">
  <p class="intro">
    Bring your torrents over from another app. Membrane picks up the same files in the same folders, so finished data is reused, not downloaded again.
  </p>
  <div class="srcs" role="radiogroup" aria-label="App to import from">
    {#each sources as s, i}
      <button class="src" class:on={i === I("source")} role="radio" aria-checked={i === I("source")} onclick={() => call("ImportData.pick-source", i)}>
        <span class="lt">{s.mono}</span>
        <span class="t">
          <b>{s.name}</b>
          <small>{s.sub}</small>
          {#if s.path}<small class="p"><Icon name="folder" size={13} />{s.path}</small>{/if}
        </span>
        <span class="radio"></span>
      </button>
    {/each}
  </div>
  <div class="other">
    <Icon name="info" size={14} />Portable install, a backup or another drive?
    <button class="lnk" onclick={() => call("ImportData.choose-folder")}><Icon name="open" size={14} />Choose a folder…</button>
  </div>

  {#if phase === 1}
    <div class="donehead">
      <span class="ok"><Icon name="check" size={18} weight={2.4} /></span>
      <div class="t"><b>{I("done-title") ?? ""}</b><small>{I("done-hint") ?? ""}</small></div>
      <button class="pill acc" onclick={() => call("ImportData.go-to-torrents")}><Icon name="list" size={16} />Go to torrents</button>
    </div>
    <div class="nums">
      {#each tiles as t}<div><b>{t.value}</b><small>{t.label}</small></div>{/each}
    </div>
    {#if skipped.length}
      <section class="sec">
        <h3>
          <span class="hi"><Icon name="dash" size={16} /></span>Skipped<span class="h">not imported</span>
          <span class="r"><button class="btn" onclick={() => call("ImportData.again")}><Icon name="undo" size={15} />Back to import</button></span>
        </h3>
        {#each skipped as r}{@render line(r, -1)}{/each}
      </section>
    {/if}
  {:else}
    {#if places.length > 1}
      <section class="sec">
        <h3><span class="hi"><Icon name="folder" size={16} /></span>Found in {places.length} places<span class="h">pick which {I("source-name") ?? ""} to bring over</span></h3>
        {#each places as p, i}
          <button class="place" onclick={() => call("ImportData.toggle-place", i)}>
            <Check state={p.on ? 2 : 0} />
            <span class="t"><b>{p.title}</b><small>{p.path}</small></span>
            <span class="cnt">{p.count}</span>
          </button>
        {/each}
      </section>
    {/if}
    {#if I("running")}
      <div class="warnbar">
        <Icon name="alert" size={17} />
        <div class="t">
          <b>{I("running")}</b> {I("running-hint") ?? ""}
          {#if I("running-cmd")}<code>{I("running-cmd")}</code>{/if}
        </div>
        {#if I("running-cmd")}
          <button class="btn" onclick={() => navigator.clipboard?.writeText(I("running-cmd"))}><Icon name="copy" size={15} />Copy</button>
        {/if}
        <button class="btn" onclick={() => call("ImportData.check-again")}><Icon name="refresh" size={15} />Check again</button>
      </div>
    {/if}
    {#if scanning || note}
      <p class="wait">{scanning ? `Reading ${I("source-name") ?? ""}'s torrents…` : note}</p>
    {/if}
    {#if ready}
      <section class="sec">
        <h3><span class="hi"><Icon name="list" size={16} /></span>Torrents found<span class="h">read from {I("source-name") ?? ""}; each keeps its save folder, file names and progress</span></h3>
        <div class="filt">
          <div class="tabs">
            {#each chips as c, i}
              <button class:on={i === I("filter")} onclick={() => call("ImportData.set-filter", i)}>
                <Icon name={chipIcons[i] ?? "list"} size={14} />{c.label}<b>{c.count}</b>
              </button>
            {/each}
          </div>
          <label class="search">
            <Icon name="search" size={14} />
            <input
              bind:value={query}
              placeholder="Filter by name or folder"
              aria-label="Filter by name or folder"
              oninput={() => {
                set("ImportData.query", query);
                call("ImportData.query-edited", query);
              }}
            />
          </label>
        </div>
        <div class="ihead">
          <button class="cbx" aria-label="Select all" onclick={() => call("ImportData.toggle-all")}><Check state={Number(I("all-state") ?? 0) as 0 | 1 | 2} /></button>
          <span></span><span>Name · save folder</span><span class="sz">Size</span><span>State in {I("source-name") ?? ""}</span>
        </div>
        {#each rows as r, i}{@render line(r, i)}{/each}
        {#if !rows.length}<p class="none">Nothing matches</p>{/if}
        {#if I("more")}
          <div class="more"><button class="lnk" onclick={() => call("ImportData.show-all")}><Icon name="chevron-down" size={14} />{I("more")}</button></div>
        {/if}
      </section>

      <section class="sec">
        <h3><span class="hi"><Icon name="download" size={16} /></span>How to bring them over<span class="h">files stay where they are; nothing is moved, copied or downloaded again</span></h3>
        <Row label="Saved progress" hint={I("trust-hint") ?? ""}>
          <Choice
            label="Saved progress"
            current={Number(I("trust") ?? 0)}
            options={[{ icon: "check", label: "Trust it" }, { icon: "refresh", label: "Recheck every file" }]}
            onchange={(i) => option("trust", i)}
          />
        </Row>
        {@render opt("keep-paused", "Keep paused torrents paused", "Otherwise everything starts, like after a fresh add")}
        {@render opt("keep-labels", I("labels-title") ?? "Keep labels", "Saved with each torrent, for list filters later")}
        {@render opt("star-folders", "Add the folders they use to favourites", I("star-hint") ?? "")}
        {@render opt("keep-limits", "Keep per-torrent limits", "Speed limits, ratio and seeding time goals")}
        <Row label="Skip torrents Membrane already has" hint={I("dupes-hint") ?? ""}>
          <Toggle on={true} disabled label="Skip torrents Membrane already has" />
        </Row>
        {@render opt("include-missing", "Include torrents whose files are missing", "They download again into their old folder")}
      </section>
    {/if}

    <button class="collapse" aria-expanded={whereOpen} onclick={() => (whereOpen = !whereOpen)}>
      <Icon name="info" size={16} />Where Membrane looks<span class="h">only reads; the other app is never changed</span>
      <Icon name={whereOpen ? "chevron-up" : "chevron-down"} size={16} />
    </button>
    {#if whereOpen}
      <div class="where">
        <h6>qBittorrent · one .fastresume and one .torrent per torrent</h6>
        {@render wl("Windows", "%LOCALAPPDATA%\\qBittorrent\\BT_backup", "settings in %APPDATA%\\qBittorrent")}
        {@render wl("Windows, portable", "profile\\qBittorrent\\data\\BT_backup", "next to qbittorrent.exe, choose the folder")}
        {@render wl("Debian", "~/.local/share/qBittorrent/BT_backup", "older versions: ~/.local/share/data/qBittorrent")}
        {@render wl("Database mode", "torrents.db next to BT_backup", "not read yet: switch qBittorrent back to files first")}
        <h6>Transmission · a resume/ folder and a torrents/ folder</h6>
        {@render wl("Windows", "%LOCALAPPDATA%\\transmission", "daemon: %LOCALAPPDATA%\\transmission-daemon")}
        {@render wl("Debian, app", "~/.config/transmission", "GTK and Qt versions share it")}
        {@render wl("Debian, daemon", "~/.config/transmission-daemon", "run as yourself")}
        {@render wl("Debian, service", "/var/lib/transmission-daemon/.config/transmission-daemon", "the packaged service")}
        <p>Membrane only reads these folders. The other app is never changed; remove torrents there yourself once you are happy.</p>
      </div>
    {/if}
  {/if}
</div>

{#if phase === 0 && ready}
  <footer class="bbar">
    <span class="sum"><b>{I("summary-bold") ?? ""}</b> {I("summary") ?? ""}{#if I("blocked")}<em>{I("blocked")}</em>{/if}</span>
    <button class="tbtn" onclick={() => showView(0)}><Icon name="close" size={16} />Cancel</button>
    <button class="pill acc" disabled={!I("can-import")} onclick={() => call("ImportData.import")}>
      <Icon name="download" size={16} />{I("import-label") ?? "Import"}
    </button>
  </footer>
{/if}

{#if I("busy")}
  <div class="scrim" role="presentation" onkeydown={(e) => e.key === "Escape" && call("ImportData.hide-busy")}>
    <div class="busy" role="dialog" aria-label={I("busy-title") ?? ""}>
      <div class="bh">
        <span class="bt"><Icon name="download" size={18} weight={2} /></span>
        <div><b>{I("busy-title") ?? ""}</b><small>{I("busy-count") ?? ""}</small></div>
      </div>
      <div class="bar"><i style:width="{Math.min(1, Number(I('busy-progress') ?? 0)) * 100}%"></i></div>
      <p>{I("busy-detail") ?? ""}</p>
      <div class="bf">
        <span>Hide this and Membrane keeps adding them.</span>
        <button class="btn" onclick={() => call("ImportData.hide-busy")}><Icon name="close" size={15} />Hide</button>
      </div>
    </div>
  </div>
{/if}

{#snippet line(r: Line, i: number)}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_tabindex -->
  <div
    class="irow"
    class:skip={i < 0 || (!r.on && !r.locked) || r.locked}
    role={i >= 0 ? "checkbox" : undefined}
    aria-checked={i >= 0 ? r.on : undefined}
    tabindex={i >= 0 && !r.locked ? 0 : undefined}
    onclick={() => i >= 0 && !r.locked && call("ImportData.toggle-row", i)}
  >
    {#if i >= 0}<span class:locked={r.locked}><Check state={r.on ? 2 : 0} /></span>{:else}<span></span>{/if}
    {#if r.kind === 1}<FolderIcon />{:else if r.kind === 2}<Icon name="link" size={16} />{:else}<span class="fic"><Icon name="file" size={16} /></span>{/if}
    <span class="nm">
      <b>{r.name}</b>
      <small>{[r.folder, r.label1, r.label2, r.extra].filter(Boolean).join(" · ")}</small>
    </span>
    <span class="sz">{r.size}</span>
    <span class="stt" style:color={r.why ? tones[r.tone] : undefined}>
      {r.state}{#if r.why}<em title={r.why}>{r.why}</em>{:else}<em>{Math.round(r.progress * 100)}%</em>{/if}
    </span>
    {#if !r.why}<span class="ln"><i style:width="{Math.min(1, r.progress) * 100}%" style:background={tones[r.tone]}></i></span>{/if}
  </div>
{/snippet}

{#snippet opt(k: string, label: string, hint: string)}
  <Row {label} {hint}><Toggle on={!!I(k)} {label} onchange={(on) => option(k, on)} /></Row>
{/snippet}

{#snippet wl(key: string, value: string, note: string)}
  <div class="wl"><span>{key}</span><span><b>{value}</b> · {note}</span></div>
{/snippet}

<style>
  .intro { margin: 4px 0 14px; color: var(--ink-dim); line-height: 1.5; }
  .srcs { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .src { position: relative; display: flex; align-items: flex-start; gap: 12px; padding: 14px; border: 0; border-radius: 10px; background: none; color: var(--ink); text-align: left; box-shadow: inset 0 0 0 1px var(--line); }
  .src:hover { background: var(--surface-soft); }
  .src.on { background: color-mix(in srgb, var(--row-icon-selected) 45%, transparent); box-shadow: inset 0 0 0 1.5px var(--accent); }
  .lt { display: grid; flex: none; place-items: center; width: 38px; height: 38px; border-radius: 10px; background: var(--field); color: var(--ink-dim); font-weight: 500; }
  .src.on .lt { background: var(--row-icon-selected); color: var(--accent); }
  .src .t { display: flex; flex: 1; flex-direction: column; gap: 3px; min-width: 0; }
  .src .t b { font-size: 13.5px; font-weight: 500; }
  .src .t small { overflow: hidden; color: var(--ink-dim); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }
  .src .t small.p { display: flex; align-items: center; gap: 6px; color: var(--ink-faint); }
  .src .radio { margin-top: 2px; }
  .other { display: flex; align-items: center; gap: 8px; margin-top: 10px; color: var(--ink-faint); font-size: 12.5px; }
  .warnbar { display: flex; align-items: center; gap: 10px; margin-top: 16px; padding: 10px 10px 10px 14px; border-radius: 10px; background: var(--peach-strong); }
  .warnbar > :global(svg) { flex: none; color: var(--warn); }
  .warnbar .t { flex: 1; font-weight: 400; }
  .warnbar b { color: var(--warn); font-weight: 500; }
  .warnbar code { margin-left: 4px; padding: 3px 7px; border: 1px solid var(--line); border-radius: 5px; background: var(--surface); font: 400 12px var(--mono); }
  .wait { margin: 30px 0; color: var(--ink-dim); text-align: center; }
  .place { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 52px; padding: 6px 0; border: 0; border-bottom: 1px solid var(--line-soft); background: none; color: var(--ink); text-align: left; }
  .place .t { display: flex; flex: 1; flex-direction: column; gap: 1px; min-width: 0; }
  .place .t b { font-weight: 500; }
  .place .t small { overflow: hidden; color: var(--ink-dim); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .cnt { color: var(--ink-dim); font-size: 12.5px; }
  .filt { display: flex; align-items: center; gap: 6px; margin: 12px 0 6px; }
  .tabs { display: flex; flex-wrap: wrap; gap: 2px; }
  .tabs button { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 11px; border: 0; border-radius: 14px; background: none; color: var(--ink-faint); font-size: 12.5px; font-weight: 400; }
  .tabs button b { color: var(--ink-dim); font-weight: 500; }
  .tabs button.on { background: var(--field); color: var(--ink); font-weight: 500; }
  .tabs button.on b { color: var(--ink); }
  .search { display: flex; flex: none; align-items: center; gap: 8px; width: 220px; height: 30px; margin-left: auto; padding: 0 12px; border-radius: 15px; background: var(--field); color: var(--ink-faint); }
  .search input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); font: inherit; font-size: 12.5px; }
  .ihead, .irow { display: grid; grid-template-columns: 22px 22px minmax(0, 1fr) 76px 170px; align-items: center; gap: 10px; }
  .ihead { height: 30px; border-bottom: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; }
  .cbx { display: grid; padding: 0; border: 0; background: none; }
  .sz { color: var(--ink-faint); font-size: 12.5px; text-align: right; }
  .irow { position: relative; height: 44px; padding-bottom: 2px; }
  .irow:hover { background: var(--surface-soft); }
  .irow.skip .nm, .irow.skip .sz, .irow.skip .stt { opacity: 0.55; }
  .locked { opacity: 0.4; }
  .fic { display: flex; color: var(--ink-dim); }
  .nm { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .nm b { overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .nm small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .stt { display: flex; align-items: center; gap: 6px; min-width: 0; color: var(--ink-dim); font-size: 12.5px; white-space: nowrap; }
  .stt em { overflow: hidden; margin-left: auto; color: var(--ink-faint); font-style: normal; text-overflow: ellipsis; }
  .ln { position: absolute; right: 0; bottom: 0; left: 54px; height: 2px; background: var(--line-soft); }
  .ln i { position: absolute; inset: 0 auto 0 0; }
  .none { color: var(--ink-faint); text-align: center; }
  .more { display: flex; justify-content: center; padding: 10px 0 0; }
  .collapse { display: flex; align-items: center; gap: 10px; width: 100%; margin-top: 34px; padding: 12px 0; border: 0; border-top: 1px solid var(--line); background: none; color: var(--ink); font-size: 13.5px; font-weight: 500; text-align: left; }
  .collapse > :global(svg) { color: var(--ink-faint); }
  .collapse > :global(svg:last-child) { margin-left: auto; }
  .collapse .h { color: var(--ink-faint); font-size: 12.5px; font-weight: 400; }
  .where h6 { margin: 10px 0 6px; color: var(--ink-faint); font-size: 12px; font-weight: 500; }
  .wl { display: grid; grid-template-columns: 150px 1fr; gap: 16px; padding: 3px 0; color: var(--ink-faint); font-size: 12.5px; }
  .wl > span:first-child { color: var(--ink-dim); }
  .wl b { color: var(--ink); font-weight: 400; }
  .where p { color: var(--ink-faint); font-size: 12px; }
  .donehead { display: flex; align-items: center; gap: 14px; margin-top: 22px; padding: 16px; border-radius: 10px; background: var(--pill-ok); }
  .donehead .ok { display: grid; flex: none; place-items: center; width: 38px; height: 38px; border-radius: 19px; background: var(--up); color: #fff; }
  .donehead .t { flex: 1; }
  .donehead .t b { display: block; font-size: 14px; font-weight: 500; }
  .donehead .t small { color: var(--ink-dim); font-size: 12.5px; }
  .nums { display: grid; grid-template-columns: repeat(4, 1fr); margin-top: 14px; border-bottom: 1px solid var(--line-soft); }
  .nums div { padding: 10px 0 14px; }
  .nums b { display: block; font-size: 28px; font-weight: 300; line-height: 1.1; }
  .nums small { color: var(--ink-dim); font-size: 12.5px; }
  .bbar { position: absolute; right: 0; bottom: 0; left: 0; z-index: 5; display: flex; align-items: center; gap: 10px; height: 56px; padding: 0 22px; border-top: 1px solid var(--line); background: var(--glass); -webkit-backdrop-filter: blur(20px) saturate(1.5); backdrop-filter: blur(20px) saturate(1.5); }
  .sum { flex: 1; min-width: 0; overflow: hidden; color: var(--ink-dim); text-overflow: ellipsis; white-space: nowrap; }
  .sum b { color: var(--ink); font-weight: 500; }
  .sum em { margin-left: 10px; color: var(--warn); font-style: normal; }
  .tbtn { display: inline-flex; align-items: center; gap: 7px; height: 34px; padding: 0 14px 0 11px; border: 0; border-radius: 17px; background: none; color: var(--ink-dim); font-weight: 400; }
  .tbtn:hover { background: var(--field); color: var(--ink); }
  .pill { display: inline-flex; flex: none; align-items: center; gap: 7px; height: 34px; padding: 0 15px 0 12px; border: 0; border-radius: 17px; font-weight: 500; white-space: nowrap; }
  .pill.acc { background: var(--accent); color: var(--on-accent); box-shadow: var(--accent-glow); }
  .pill.acc:hover:not(:disabled) { background: var(--accent-hover); }
  .pill:disabled { opacity: 0.5; }
  .scrim { position: absolute; inset: 0; z-index: 8; display: grid; place-items: center; background: color-mix(in srgb, var(--bg) 40%, transparent); }
  .busy { width: 440px; padding: 20px 22px 18px; border-radius: 12px; background: var(--glass); -webkit-backdrop-filter: blur(20px) saturate(1.5); backdrop-filter: blur(20px) saturate(1.5); box-shadow: inset 0 0 0 1px var(--pill-line), 0 16px 40px #00000033; }
  .bh { display: flex; align-items: center; gap: 12px; }
  .bh div { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .bh b { font-size: 15px; font-weight: 500; }
  .bh small { color: var(--ink-dim); font-size: 12.5px; }
  .bt { display: grid; place-items: center; width: 36px; height: 36px; border-radius: 8px; background: var(--row-icon-selected); color: var(--accent); }
  .bar { height: 6px; margin-top: 18px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .bar i { display: block; height: 100%; background: var(--accent); transition: width 0.3s; }
  .busy p { color: var(--ink-dim); font-size: 12.5px; }
  .bf { display: flex; align-items: center; gap: 12px; color: var(--ink-faint); font-size: 12px; }
  .bf span { flex: 1; }
</style>
