<!-- The Add torrent window (docs/design/README.md, Add torrent): a floating window of its own.
     Glass top bar with the title, Pieces in order and Torrent settings; the link row (only
     when opened from the Add button); Save to as the favourite folders with hearts; the file
     tree with checkboxes and Priority; a glass bottom bar with Start right away, Cancel and Add torrent. -->
<script lang="ts">
  import { onMount, tick } from "svelte";
  import { view, call, set, frame, start } from "../view.svelte";
  import { followTheme } from "../lib/theme.svelte";
  import { CaptionButtons, Check, Icon, Menu, PillButton, dragWindow } from "../lib/controls";

  followTheme();

  type FileRow = {
    depth: number;
    name: string;
    size: string;
    checked: 0 | 1 | 2;
    /** 0 high, 1 normal, 2 skip, 3 mixed (a folder), 4 max, as on the Files page. */
    priority: number;
    folder: boolean;
    expanded: boolean;
    icon: string;
    "has-icon": boolean;
  };
  type Folder = { label: string; path: string; current: boolean; free: string; used: number };

  const handoff = $derived(!!view["add-handoff"]);
  const source = $derived((view["add-source"] ?? "") as string);
  const hint = $derived((view["add-hint"] ?? "") as string);
  const hintBad = $derived(!!view["add-hint-is-error"]);
  const dupe = $derived(!!view["add-dupe"]);
  const waiting = $derived(!!view["add-waiting"]);
  const hasFiles = $derived(!!view["add-summary"]);
  const known = $derived(!!source.trim() && !hintBad);
  const files = $derived((view["add-files"] ?? []) as FileRow[]);
  const folders = $derived((view["add-favorites"] ?? []) as Folder[]);
  const other = $derived(!!view["add-other"]);
  const used = $derived((view["add-disk-used"] ?? 0) as number);
  const picked = $derived((view["add-disk-selected"] ?? 0) as number);
  const over = $derived(hasFiles && used + picked > 1);
  const canAdd = $derived(!!view["add-can-confirm"]);
  const inOrder = $derived(!!view["add-in-order"]);
  const startNow = $derived(!!view["add-start-now"]);
  const newTrackers = $derived((view["add-new-trackers"] ?? 0) as number);

  const settings = [
    { key: "add-seed-ratio", label: "Stop seeding at ratio", hint: () => view["add-ratio-hint"] ?? "" },
    { key: "add-seed-days", label: "Stop seeding after days", hint: () => view["add-days-hint"] ?? "" },
    { key: "add-down-limit", label: "Download limit, MB/s", hint: () => "No limit" },
    { key: "add-up-limit", label: "Upload limit, MB/s", hint: () => "No limit" },
  ];
  const changed = $derived(settings.filter((s) => String(view[s.key] ?? "").trim()).length);
  let popOpen = $state(false);
  // The Priority dropdown of one line, as on the Files page: strongest first.
  const priorities = ["High", "Normal", "Skip", "Mixed", "Max"];
  const dropdown = [
    { label: "Max", icon: "bolt", p: 4 },
    { label: "High", icon: "arrow-up-long", p: 0 },
    { label: "Normal", icon: "dash", p: 1 },
    { label: "Skip", icon: "close", p: 2 },
  ] as const;
  let menu: { line: number; anchor: HTMLElement } | undefined = $state();
  let query = $state("");
  let sourceInput: HTMLInputElement | undefined = $state();

  /** The last part of a path: "Downloads" for "D:\\Downloads\\". */
  function folderName(p: string): string {
    return p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;
  }

  function edited(text: string) {
    set("add-source", text);
    call("add-source-edited", text);
  }

  function key(e: KeyboardEvent) {
    // The Priority menu handles its own keys (Esc closes only the menu).
    if (menu || e.defaultPrevented) return;
    if (e.key === "Escape") {
      if (popOpen) popOpen = false;
      else call("add-cancel");
    } else if (e.key === "Enter" && !(e.target as HTMLElement).closest("input") && canAdd) {
      call("add-confirm");
    }
  }

  function outside(e: MouseEvent) {
    const t = e.target as HTMLElement;
    if (popOpen && !t.closest(".pop") && !t.closest(".settings-pill")) popOpen = false;
  }

  onMount(async () => {
    await start();
    await tick();
    await frame("shown");
    if (!handoff && !source) sourceInput?.focus();
  });
</script>

<svelte:window onkeydown={key} onclick={outside} />

<section class="win">
  <div class="scroll">
    {#if !handoff}
      <div class="sec">
        <div class="sh"><Icon name="link" size={16} />Magnet link or .torrent file</div>
        <div class="frow">
          <label class="field" class:bad={hintBad}>
            <Icon name={source.toLowerCase().startsWith("magnet") || !source ? "link" : "file"} size={16} />
            <input
              bind:this={sourceInput}
              class:mono={!!source}
              placeholder="Paste a magnet link, or a .torrent file's path"
              value={source}
              oninput={(e) => edited((e.target as HTMLInputElement).value)}
            />
            {#if view["add-source-ok"]}<span class="ok"><Icon name="check" size={16} /></span>{/if}
          </label>
          <PillButton icon="folder" label="Browse…" onclick={() => call("add-browse-file")} />
        </div>
        {#if hint && !dupe && (hintBad || !known)}<p class="hint" class:warn={hintBad}>{hint}</p>{/if}
      </div>
    {:else if hintBad && !dupe}
      <div class="sec"><p class="hint warn">{hint}</p></div>
    {/if}

    {#if dupe}
      <div class="sec">
        <div class="banner">
          <span class="bi"><Icon name="info" size={18} /></span>
          <div>
            <b>Already in your list</b>
            <p>{view["add-dupe-note"] ?? ""}{newTrackers > 0 ? ` This link has ${newTrackers === 1 ? "1 tracker" : `${newTrackers} trackers`} the torrent doesn't have yet.` : ""}</p>
            <div class="acts">
              <PillButton icon="arrow-right-long" label="Show in list" onclick={() => call("add-show-existing")} />
              {#if newTrackers > 0}
                <PillButton icon="plus" label={newTrackers === 1 ? "Add 1 tracker" : `Add ${newTrackers} trackers`}
                  onclick={() => call("add-add-trackers")} />
              {/if}
            </div>
          </div>
        </div>
      </div>
    {:else if known}
      <div class="sec">
        <div class="sh"><span class="fav"><Icon name="heart" size={16} /></span>Save to<span class="f">your favourite folders</span></div>
        <div class="card folders">
          {#each folders as f, i (f.path)}
            <!-- svelte-ignore a11y_click_events_have_key_events -->
            <div class="frow2" class:on={f.current} role="radio" aria-checked={f.current} tabindex="0"
              onclick={() => call("add-pick-favorite", i)}>
              <span class="radio"></span>
              <span class="ficon"><Icon name="folder" size={17} filled weight={1.2} /></span>
              <span class="fn">{f.label}</span>
              <span class="fp" title={f.path}>{f.path}</span>
              {#if f.free}<span class="fb"><i style:width="{f.used * 100}%"></i></span><span class="ff">{f.free}</span>{/if}
              <button class="heart on" aria-label="Remove from favourites" title="Remove from favourites"
                onclick={(e) => { e.stopPropagation(); call("add-unfavorite", i); }}>
                <Icon name="heart" size={18} filled />
              </button>
            </div>
          {/each}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <div class="frow2" class:on={other} role="radio" aria-checked={other} tabindex="0"
            onclick={() => call("add-browse-folder")}>
            <span class="radio"></span>
            <span class="ficon oth"><Icon name="open" size={16} /></span>
            <span class="fn">{other ? folderName(view["add-save-dir"] ?? "") : "Other folder…"}</span>
            <span class="fp" title={other ? view["add-save-dir"] : ""}>{other ? view["add-save-dir"] : "Pick any folder"}</span>
            {#if other}
              {#if view["add-other-free"]}<span class="fb"><i style:width="{(view['add-other-used'] ?? 0) * 100}%"></i></span><span class="ff">{view["add-other-free"]}</span>{/if}
              <button class="heart" aria-label="Add to favourites" title="Add to favourites"
                onclick={(e) => { e.stopPropagation(); call("add-star-save-dir"); }}>
                <Icon name="heart" size={18} />
              </button>
            {:else}<span class="heart none"></span>{/if}
          </div>
        </div>
        {#if hasFiles}
          <div class="disk">
            <div class="dbar" class:over>
              <i class="used" style:width="{used * 100}%"></i>
              <i class="this" style:width="{Math.max(0, Math.min(picked, 1 - used)) * 100}%"></i>
            </div>
            <div class="dline">
              {#if over}
                <span class="w"><Icon name="alert" size={14} />More than is free on this disk. Skip files or pick another folder.</span>
              {:else}
                <span><b>{view["add-selected-size"] ?? ""}</b> for this torrent</span>
              {/if}
              <span><b>{view["add-free-space"] ?? ""}</b> free</span>
            </div>
          </div>
        {/if}
      </div>

      <div class="sec last">
        {#if hasFiles}
          <div class="ftools">
            <div class="sh"><Icon name="file" size={16} />Files<span class="f">{view["add-files-picked"] ?? ""} · {view["add-selected-size"] ?? ""}</span></div>
            <span class="grow"></span>
            {#if view["add-file-matches"]}<span class="matches">{view["add-file-matches"]}</span>{/if}
            <label class="srch">
              <Icon name="search" size={15} />
              <input placeholder="Search files" bind:value={query} oninput={() => call("add-search-files", query)} />
            </label>
          </div>
          <div class="card tree">
            <div class="head"><span>Name</span><span>Size</span><span>Priority</span></div>
            {#each files as l, i (i)}
              <div class="row" class:fold={l.folder} class:off={l.checked === 0}>
                <span class="left" style:padding-left="{l.depth * 22}px">
                  {#if l.folder}
                    <button class="chev" class:open={l.expanded} aria-label={l.expanded ? "Collapse" : "Expand"}
                      onclick={() => call("add-expand-file", i)}><Icon name="chevron-right" size={14} /></button>
                  {:else}<span class="chev"></span>{/if}
                  <button class="boxb" aria-label="Download this" onclick={() => call("add-toggle-file", i)}>
                    <Check state={l.checked} />
                  </button>
                  {#if l["has-icon"] && l.icon}<img class="fi" src={l.icon} alt="" />
                  {:else}<span class="fi"><Icon name={l.folder ? "folder" : "file"} size={16} /></span>{/if}
                  <span class="nm" title={l.name}>{l.name}</span>
                </span>
                <span class="meta">{l.size}</span>
                <span class="pri">
                  <button class:high={l.priority === 0} class:max={l.priority === 4} class:skip={l.priority === 2}
                    aria-label="Priority: {priorities[l.priority] ?? ''}"
                    onclick={(e) => (menu = { line: i, anchor: e.currentTarget as HTMLElement })}>
                    {#if l.priority === 4}<Icon name="bolt" size={12} weight={2} />{/if}{priorities[l.priority] ?? ""}<Icon name="chevron-down" size={12} />
                  </button>
                </span>
              </div>
            {/each}
          </div>
        {:else if waiting}
          <div class="sh"><Icon name="file" size={16} />Files</div>
          <div class="card">
            <div class="wait">
              <div class="l"><Icon name="people" size={17} />Asking peers for the file list…</div>
              <div class="indet"><i></i></div>
              <p>You can add it now: every file is downloaded, and you can skip files later on the Files page.</p>
            </div>
            {#each [62, 48, 55] as w}
              <div class="ghost"><i style:width="16px"></i><i style:width="{w}%"></i><span class="grow"></span><i style:width="44px"></i></div>
            {/each}
          </div>
        {:else}
          <p class="hint">{hint || "Reading the torrent…"}</p>
        {/if}
      </div>
    {:else if !handoff}
      <div class="sec last">
        <div class="drop" class:hot={!!view["add-drop-hover"]}>
          <div class="dic"><Icon name="download" size={22} /></div>
          <h2>Drop a .torrent file here</h2>
          <p>or paste a magnet link above. The file list and the space it needs show up here.</p>
        </div>
      </div>
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <span class="tile"><Icon name="download" size={18} /></span>
    <div class="ttl">
      <h1>Add torrent</h1>
      <span>{view["add-name"] || "Magnet link or .torrent file"}</span>
    </div>
    <span class="grow"></span>
    {#if known && !dupe}
      <button class="pill tog" class:on={inOrder} aria-pressed={inOrder}
        title="Download pieces from the start of each file to the end, so a video can be watched while it downloads"
        onclick={() => set("add-in-order", !inOrder)}>
        <Icon name="sort" size={16} />Pieces in order
      </button>
      <button class="pill settings-pill" class:open={popOpen} onclick={() => (popOpen = !popOpen)}>
        <Icon name="gear" size={16} />Torrent settings{#if changed}<span class="badge">{changed}</span>{/if}
      </button>
    {/if}
    <CaptionButtons closeOnly />
  </header>

  {#if popOpen}
    <div class="pop">
      <div class="ph">
        <Icon name="gear" size={15} /><b>This torrent only</b><span class="grow"></span>
        <button class="lnk" disabled={!changed} onclick={() => settings.forEach((s) => set(s.key, ""))}>
          <Icon name="refresh" size={13} />Use defaults
        </button>
      </div>
      {#each settings as s (s.key)}
        <label class="prow">
          <span>{s.label}</span>
          <span class="pf" class:set={!!String(view[s.key] ?? "").trim()}>
            <input inputmode="decimal" placeholder={s.hint()} value={view[s.key] ?? ""}
              oninput={(e) => set(s.key, (e.target as HTMLInputElement).value)} />
          </span>
        </label>
      {/each}
      <p class="pnote"><Icon name="info" size={13} />Empty fields follow Settings. You can change these later in the torrent's options.</p>
    </div>
  {/if}

  <footer class="glass bottom">
    {#if dupe}
      <span class="nothing">Nothing to add</span>
    {:else}
      <button class="opt" onclick={() => set("add-start-now", !startNow)}>
        <Check state={startNow ? 2 : 0} /><span class="pi"><Icon name="play" size={14} /></span>Start right away
      </button>
    {/if}
    <span class="grow"></span>
    <button class="ghostb" onclick={() => call("add-cancel")}><Icon name="close" size={15} />Cancel</button>
    <PillButton accent icon={over ? "alert" : "plus"} label={over ? "Add anyway" : "Add torrent"}
      disabled={!canAdd} onclick={() => call("add-confirm")} />
  </footer>
</section>

{#if menu}
  <Menu
    anchor={menu.anchor}
    items={dropdown.map((d) => ({ label: d.label, icon: d.icon, strong: files[menu!.line]?.priority === d.p }))}
    onpick={(k) => {
      call("add-file-priority", menu!.line, dropdown[k].p);
      menu = undefined;
    }}
    onclose={() => (menu = undefined)}
  />
{/if}

<style>
  .win { position: relative; height: 100%; background: var(--surface); overflow: hidden; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: var(--bar-height) 0 64px; }
  .scroll::-webkit-scrollbar-track { margin: var(--bar-height) 0 57px; }
  .glass {
    position: absolute;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 10px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .top { top: 0; height: var(--bar-height); padding: 0 0 0 14px; border-bottom: 1px solid var(--line); }
  .bottom { bottom: 0; height: 57px; padding: 0 12px 0 22px; border-top: 1px solid var(--line); }
  .grow { flex: 1; }
  .tile {
    display: grid;
    flex: none;
    place-items: center;
    width: 34px;
    height: 34px;
    border-radius: 9px;
    background: var(--row-icon-selected);
    color: var(--accent);
  }
  .ttl { display: flex; flex: 0 1 auto; flex-direction: column; min-width: 0; line-height: 1.3; }
  h1 { margin: 0; font-size: 15px; font-weight: 500; }
  .ttl span { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }

  .pill {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 7px;
    height: 34px;
    padding: 0 13px 0 11px;
    border: 0;
    border-radius: 999px;
    background: var(--pill);
    color: var(--ink);
    font-weight: 500;
    white-space: nowrap;
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .pill :global(svg) { color: var(--icon); }
  .pill:hover { background: var(--pill-hover); }
  .pill.open { background: var(--field); }
  .tog.on { background: var(--row-selected); color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); }
  .tog.on :global(svg) { color: var(--accent); }
  .badge {
    display: grid;
    place-items: center;
    min-width: 18px;
    height: 18px;
    margin-right: -4px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--accent);
    color: var(--on-accent);
    font-size: 11px;
    font-weight: 600;
  }

  .sec { padding: 18px 24px 0; }
  .sec.last { padding-bottom: 20px; }
  .sh { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; font-size: 13.5px; font-weight: 500; }
  .sh :global(svg) { color: var(--icon); }
  .sh .f { margin-left: 2px; color: var(--ink-faint); font-size: 12.5px; font-weight: 400; }
  .sh .fav :global(svg) { color: var(--fav); }
  .frow { display: flex; align-items: center; gap: 8px; }
  .field {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 9px;
    min-width: 0;
    height: 34px;
    padding: 0 12px 0 13px;
    border-radius: 17px;
    background: var(--field);
    color: var(--ink-faint);
    box-shadow: inset 0 0 0 1px var(--pill-line);
    cursor: text;
  }
  .field:focus-within { box-shadow: inset 0 0 0 1px var(--accent); }
  .field.bad { box-shadow: inset 0 0 0 1px var(--warn); }
  .field input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); }
  .field input::placeholder { color: var(--ink-faint); }
  .field input.mono { font-family: var(--mono); font-size: 12px; }
  .ok { color: var(--up); }
  .hint { margin: 7px 0 0 14px; color: var(--ink-faint); font-size: 12px; }
  .hint.warn { color: var(--warn); }

  .card { overflow: hidden; border-radius: 10px; background: var(--raised); box-shadow: inset 0 0 0 1px var(--line); }
  .folders { padding: 4px; }
  .frow2 { display: flex; align-items: center; gap: 10px; height: 40px; padding: 0 8px 0 12px; border-radius: 7px; }
  .frow2:hover { background: var(--surface-soft); }
  .frow2.on { background: var(--row-selected); }
  .radio { flex: none; width: 16px; height: 16px; border-radius: 8px; box-shadow: inset 0 0 0 1.5px var(--box-line); }
  .frow2.on .radio { box-shadow: inset 0 0 0 5px var(--accent); }
  .ficon { display: grid; flex: none; place-items: center; width: 20px; color: #F2B53A; }
  .ficon.oth { color: var(--ink-dim); }
  .fn { flex: none; width: 110px; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .frow2.on .fn { color: var(--accent); font-weight: 500; }
  .fp { flex: 1; min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }
  .fb { flex: none; width: 64px; height: 3px; overflow: hidden; border-radius: 2px; background: var(--bar-track); }
  .fb i { display: block; height: 100%; background: var(--bar-paused); }
  .ff { flex: none; width: 86px; color: var(--ink-faint); font-size: 12.5px; text-align: right; }
  .heart {
    display: grid;
    flex: none;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 14px;
    background: none;
    color: var(--ink-faint);
  }
  .heart:hover { background: var(--field); color: var(--fav); }
  .heart.on { color: var(--fav); }
  .heart :global(svg) { transition: transform var(--fast); }
  .heart:hover :global(svg) { transform: scale(1.12); }
  .heart.none { visibility: hidden; }

  .disk { margin-top: 14px; }
  .dbar { display: flex; height: 6px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .dbar i { height: 100%; }
  .dbar .used { background: var(--bar-paused); }
  .dbar .this { background: var(--accent); }
  .dbar.over .this { background: var(--warn); }
  .dline { display: flex; justify-content: space-between; margin-top: 7px; color: var(--ink-faint); font-size: 12.5px; }
  .dline b { color: var(--ink); font-weight: 500; }
  .dline .w { display: flex; align-items: center; gap: 6px; color: var(--warn); }

  .ftools { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; }
  .ftools .sh { margin: 0; }
  .matches { color: var(--ink-faint); font-size: 12px; }
  .srch {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 210px;
    height: 30px;
    padding: 0 12px;
    border-radius: 15px;
    background: var(--field);
    color: var(--ink-faint);
    box-shadow: inset 0 0 0 1px var(--pill-line);
    cursor: text;
  }
  .srch input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); font-size: 12.5px; }
  .srch input::placeholder { color: var(--ink-faint); }
  .head, .row { display: grid; grid-template-columns: minmax(0, 1fr) 84px 96px; align-items: center; padding: 0 16px; }
  .head { height: 34px; border-bottom: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; }
  .head span:nth-child(n + 2), .meta { text-align: right; }
  .row { height: 36px; border-bottom: 1px solid var(--line-soft); }
  .row:last-child { border-bottom: 0; }
  .row:hover { background: var(--surface-soft); }
  .left { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .nm { min-width: 0; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .fold .nm { font-weight: 500; }
  .off .nm, .off .meta { color: var(--ink-faint); }
  .meta { color: var(--ink-faint); font-size: 12.5px; }
  /* Priority, as on the Files page: a quiet button that opens the dropdown. */
  .pri { display: flex; justify-content: flex-end; }
  .pri button {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 24px;
    margin-right: -6px;
    padding: 0 6px 0 9px;
    border: 0;
    border-radius: 12px;
    background: none;
    color: var(--ink-faint);
    font-size: 12.5px;
  }
  .pri button :global(svg) { opacity: 0.7; }
  .pri button:hover { background: var(--field); color: var(--ink); }
  .pri button.high { color: var(--pri-high); font-weight: 500; }
  .pri button.max { color: var(--pri-max); font-weight: 500; }
  .pri button.max :global(svg:first-child) { opacity: 1; }
  .pri button.skip { opacity: 0.6; }
  .chev {
    display: grid;
    flex: none;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink-faint);
    transition: transform var(--fast);
  }
  .chev.open { transform: rotate(90deg); }
  .boxb { display: grid; flex: none; place-items: center; padding: 0; border: 0; background: none; }
  .fi { display: grid; flex: none; place-items: center; width: 18px; height: 18px; color: var(--ink-faint); object-fit: contain; }

  .wait { padding: 18px 18px 16px; }
  .wait .l { display: flex; align-items: center; gap: 10px; font-weight: 400; }
  .wait .l :global(svg) { color: var(--accent); }
  .wait p { margin: 6px 0 0 27px; color: var(--ink-faint); font-size: 12.5px; line-height: 1.5; }
  .indet { position: relative; height: 4px; margin: 14px 0 4px 27px; overflow: hidden; border-radius: 2px; background: var(--bar-track); }
  .indet i { position: absolute; top: 0; bottom: 0; width: 30%; border-radius: 2px; background: var(--bar-down); animation: ind 1.6s ease-in-out infinite; }
  @keyframes ind { from { left: -30%; } to { left: 100%; } }
  @media (prefers-reduced-motion: reduce) { .indet i { left: 0; width: 100%; opacity: 0.35; animation: none; } }
  .ghost { display: flex; align-items: center; gap: 10px; height: 36px; padding: 0 16px; border-top: 1px solid var(--line-soft); }
  .ghost i { display: block; height: 8px; border-radius: 4px; background: var(--bar-track); }

  .drop {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 9px;
    padding: 46px 24px 44px;
    border: 1.5px dashed var(--box-line);
    border-radius: 10px;
    color: var(--ink-faint);
    text-align: center;
  }
  .drop.hot { border-color: var(--accent); background: var(--row-selected); color: var(--accent); }
  .dic { display: grid; place-items: center; width: 46px; height: 46px; margin-bottom: 2px; border-radius: 12px; background: var(--field); }
  .drop h2 { margin: 0; color: var(--ink); font-size: 14px; font-weight: 500; }
  .drop p { max-width: 360px; margin: 0; line-height: 1.5; }

  .banner { display: flex; align-items: flex-start; gap: 12px; padding: 14px 16px; border-radius: 10px; background: var(--row-selected); }
  .bi { margin-top: 1px; color: var(--accent); }
  .banner b { font-weight: 500; }
  .banner p { margin: 3px 0 10px; color: var(--ink-dim); line-height: 1.45; }
  .acts { display: flex; gap: 8px; }

  .pop {
    position: absolute;
    z-index: 6;
    top: 48px;
    right: 46px;
    width: 340px;
    padding: 12px 14px;
    border-radius: 12px;
    background: var(--pill);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 12px 40px #0000002E;
  }
  .ph { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
  .ph b { font-weight: 500; }
  .ph :global(svg) { color: var(--icon); }
  .lnk { display: flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:disabled { color: var(--ink-faint); }
  .lnk :global(svg) { color: inherit; }
  .prow { display: flex; align-items: center; gap: 10px; height: 38px; border-top: 1px solid var(--line-soft); }
  .prow > span:first-child { flex: 1; color: var(--ink-dim); }
  .pf { display: flex; align-items: center; width: 140px; height: 28px; padding: 0 10px; border-radius: 14px; background: var(--field); box-shadow: inset 0 0 0 1px var(--pill-line); }
  .pf.set { box-shadow: inset 0 0 0 1px var(--accent); }
  .pf input { width: 100%; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); font-size: 12.5px; font-weight: 400; text-align: right; }
  .pf input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .pnote { display: flex; align-items: flex-start; gap: 7px; margin: 8px 0 0; color: var(--ink-faint); font-size: 12px; line-height: 1.4; }
  .pnote :global(svg) { margin-top: 2px; }

  .opt { display: flex; align-items: center; gap: 9px; padding: 0; border: 0; background: none; color: var(--ink); font-weight: 400; }
  .opt .pi { color: var(--ink-dim); }
  .nothing { color: var(--ink-faint); }
  .ghostb {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    height: 34px;
    padding: 0 14px 0 11px;
    border: 0;
    border-radius: 999px;
    background: none;
    color: var(--ink-dim);
    font-weight: 500;
  }
  .ghostb:hover { background: var(--field); color: var(--ink); }
</style>
