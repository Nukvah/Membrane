<!-- Watched folders (watch_view.rs fills WatchData): a page in the main area like Feeds, opened from the
     sidebar's eye. Membrane adds the .torrent and .magnet files that land in these folders.
     The folders on the left; on the right either what every folder did lately (All folders)
     or the picked folder's settings and its own recent files. -->
<script lang="ts">
  import "../settings/settings.css";
  import { view, call, set } from "../../view.svelte";
  import { CaptionButtons, Icon, Menu, PillButton, Toggle, dragWindow, type MenuItem } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import type { Editor, Folder, Seen } from "./watch";

  const folders = $derived((view["WatchData.folders"] ?? []) as Folder[]);
  const allSeen = $derived((view["WatchData.seen"] ?? []) as Seen[]);
  const folderId = $derived(Number(view["WatchData.folder"] ?? -1));
  const show = $derived(Number(view["WatchData.show"] ?? 0));
  const ed = $derived(view["WatchData.editor"] as Editor | undefined);
  const status = $derived(String(view["WatchData.status"] ?? ""));
  const summary = $derived(String(view["WatchData.summary"] ?? ""));

  const folder = $derived(folders.find((f) => f.id === folderId));
  const byId = $derived(new Map(folders.map((f) => [f.id, f])));

  const shows = [
    (_: Seen) => true,
    (s: Seen) => s.state === 0,
    (s: Seen) => s.state === 2 || s.state === 4 || s.state === 5,
  ];
  const counts = $derived(shows.map((f) => allSeen.filter(f).length));
  const seen = $derived(allSeen.filter(shows[show] ?? shows[0]));
  const mine = $derived(allSeen.filter((s) => s.folder === folderId));
  const problems = $derived(folders.reduce((n, f) => n + f.problems, 0));

  function put(key: string, v: unknown) {
    set("WatchData." + key, v);
    call("WatchData.changed");
  }

  const isWindows = navigator.userAgent.includes("Windows");
  const tile: Record<number, IconName> = { 0: "eye", 1: "eye-off", 2: "alert", 3: "globe" };
  const tagIcon: Record<number, IconName> = { 0: "check", 1: "dash", 2: "alert", 3: "clock", 4: "alert", 5: "pause" };

  /** A switch or choice of the picked folder: applies at once. */
  function edit(k: string, v: unknown) {
    if (ed) call("WatchData.set", { id: ed.id, [k]: v });
  }

  let folderBtn: HTMLButtonElement | undefined = $state();
  let folderMenu = $state(false);
  const favorites = $derived(ed?.favorites ?? []);
  const folderItems = $derived<MenuItem[]>([
    ...favorites.map((f) => ({ label: f.label, icon: "heart" as const, strong: !ed?.folderDefault && f.path === ed?.folderPath })),
    { label: "Default folder", icon: "folder", separator: favorites.length > 0, strong: !!ed?.folderDefault },
    { label: "Another folder…", icon: "open" },
  ]);
  function pickFolder(i: number) {
    folderMenu = false;
    if (!ed) return;
    if (i < favorites.length) call("WatchData.save-to", ed.id, favorites[i].path);
    else if (i === favorites.length) call("WatchData.save-to", ed.id, "");
    else call("WatchData.save-browse", ed.id);
  }
  const addFolder = () => call("WatchData.add-folder");
</script>

{#snippet row(s: Seen, withFolder: boolean)}
  {@const f = byId.get(s.folder)}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="item s{s.state}" role="listitem" ondblclick={() => s.state === 0 && call("WatchData.show-in-list", s.folder, s.key)}>
    <span class="ft"><Icon name={s.magnet ? "magnet" : "file"} size={15} /></span>
    <div class="tx">
      <span class="name" title={s.name || s.file}>{s.name || s.file}</span>
      <span class="meta">
        <span class="mt">{[s.name ? s.file : "", withFolder ? f?.name ?? "" : "", s.size, s.time].filter(Boolean).join(" · ")}</span>
        <span class="tag t{s.state}"><Icon name={tagIcon[s.state]} size={12} weight={2.2} />{s.tag}</span>
        {#if s.after}<span class="af">{s.after}</span>{/if}
      </span>
    </div>
    <span class="act">
      {#if s.state === 0}
        <button class="lnk" onclick={() => call("WatchData.show-in-list", s.folder, s.key)}><Icon name="list" size={14} />Show in list</button>
      {:else if s.state === 2 || s.state === 4}
        <button class="dl" onclick={() => call("WatchData.retry", s.folder, s.key)}><Icon name="refresh" size={14} />Try again</button>
      {:else if s.state === 5}
        <button class="dl" onclick={() => call("WatchData.retry", s.folder, s.key)}><Icon name="download" size={14} />Add</button>
      {/if}
    </span>
  </div>
{/snippet}

<section class="page watch">
  <div class="body">
    {#if !folders.length}
      <div class="first">
        <div class="ic"><Icon name="eye" size={23} /></div>
        <h2>No watched folders yet</h2>
        <p>Pick a folder, such as your browser's downloads, and Membrane adds every .torrent or .magnet file that lands in it, with the settings you choose for that folder.</p>
        <div class="acts">
          <PillButton icon="plus" label="Add folder" accent onclick={addFolder} />
        </div>
        <div class="where"><Icon name="info" size={14} />Nothing runs while no folder is watched</div>
      </div>
    {:else}
      <nav class="rail" aria-label="Watched folders">
        <button class="feed" class:on={!folder} onclick={() => put("folder", -1)}>
          <span class="mono all"><Icon name="eye" size={15} weight={2.1} /></span>
          <span class="fn">All folders</span>
          {#if problems}<span class="n bad"><Icon name="alert" size={14} />{problems}</span>{/if}
        </button>
        <h6>Folders</h6>
        {#each folders as f (f.id)}
          <button class="feed" class:on={folder?.id === f.id} class:err={f.state === 2} class:paused={f.state === 1} onclick={() => put("folder", f.id)}>
            <span class="mono st{f.state}"><Icon name={tile[f.state]} size={14} weight={2.1} /></span>
            <span class="fn">{f.name}<small>{f.sub}</small></span>
            {#if f.problems}<span class="n bad"><Icon name="alert" size={14} />{f.problems}</span>
            {:else}<span class="n">{f.added}</span>{/if}
          </button>
        {/each}
        <button class="feed add" onclick={addFolder}><span class="pi"><Icon name="plus" size={15} /></span>Add folder</button>
        <span class="grow"></span>
        <div class="next"><Icon name="bolt" size={14} /><span>{status}</span></div>
      </nav>

      {#if !folder}
        <div class="list" role="list">
          <div class="strip">
            <span class="seg" role="radiogroup" aria-label="Show">
              {#each ["All", "Added", "Needs a look"] as s, i}
                <button role="radio" aria-checked={show === i} class:on={show === i} onclick={() => put("show", i)}>{s}<small>{counts[i]}</small></button>
              {/each}
            </span>
            <span class="grow"></span>
            <span class="hint"><Icon name="check" size={14} />{summary}</span>
          </div>
          {#each seen as s, i (s.key)}
            {#if s.day !== seen[i - 1]?.day}
              <div class="label"><Icon name="calendar" size={13} />{s.day}</div>
            {/if}
            {@render row(s, true)}
          {/each}
          {#if !seen.length}<p class="none">{show ? "Nothing here" : "No file has arrived yet. Drop a .torrent file in a watched folder to try it."}</p>{/if}
          <p class="end">The last 100 files per folder are listed. Membrane remembers every file it took, so a torrent you removed isn't added again.</p>
        </div>
      {:else if ed}
        <div class="list settings">
          <div class="col">
            <div class="rhead">
              <span class="mono big st{ed.state}"><Icon name={tile[ed.state]} size={18} weight={2} /></span>
              <div class="fh"><b>{ed.name}</b><small>{ed.path}</small></div>
              <span class="grow"></span>
              <button class="quiet" onclick={() => call("WatchData.open-folder", ed.id)}><Icon name="open" size={14} />Open folder</button>
              <button class="ibtn" title="Stop watching and remove" aria-label="Remove folder" onclick={() => call("WatchData.remove", ed.id)}><Icon name="trash" size={15} /></button>
              <Toggle on={ed.on} label="Watch this folder" onchange={(on) => edit("on", on)} />
            </div>

            {#if ed.state === 2}
              <div class="banner">
                <Icon name="alert" size={18} />
                <div class="t"><b>The folder isn't there right now</b><small>Its drive may be unplugged. Membrane starts watching again on its own when it comes back, and adds what arrived meanwhile.</small></div>
                <button class="btn" onclick={() => call("WatchData.change-path", ed.id)}><Icon name="folder" size={15} />Pick it again…</button>
              </div>
            {/if}
            {#if ed.existing}
              <div class="tilebar">
                <Icon name="file" size={16} />
                <span class="t">{ed.existing === 1 ? "A torrent file is" : `${ed.existing} torrent files are`} already in this folder. New ones are added as they arrive.</span>
                <button class="btn" onclick={() => call("WatchData.existing", ed.id, false)}>Leave them</button>
                <button class="btn acc" onclick={() => call("WatchData.existing", ed.id, true)}>{ed.existing === 1 ? "Add it" : `Add these ${ed.existing}`}</button>
              </div>
            {/if}

            <section class="sec">
              <h3><span class="hi"><Icon name="eye" size={16} /></span>Watch<span class="h">{ed.how}</span></h3>
              <div class="row">
                <div class="t"><b>Folder</b></div>
                <div class="c">
                  <span class="folderbox" title={ed.path}><Icon name="folder" size={15} />{ed.path}</span>
                  <button class="btn" onclick={() => call("WatchData.change-path", ed.id)}>Change…</button>
                </div>
              </div>
              <div class="row">
                <div class="t"><b>Include subfolders</b><small>Also files in folders inside it, any depth</small></div>
                <div class="c"><Toggle on={ed.subfolders} label="Include subfolders" onchange={(on) => edit("subfolders", on)} /></div>
              </div>
              <div class="row">
                <div class="t"><b>Also .magnet files</b><small>Text files holding a magnet link, as some sites and scripts save them</small></div>
                <div class="c"><Toggle on={ed.magnets} label="Also .magnet files" onchange={(on) => edit("magnets", on)} /></div>
              </div>
            </section>

            <section class="sec">
              <h3><span class="hi"><Icon name="download" size={16} /></span>Then<span class="h">added straight away, no Add torrent window</span></h3>
              <div class="row">
                <div class="t"><b>Save to</b><small>{ed.folderDefault ? "The default folder, as Add torrent" : "A favourite folder, or any other"}</small></div>
                <div class="c">
                  <span class="folderbox" title={ed.folderPath}>
                    {#if ed.folderFav}<span class="fav"><Icon name="heart" size={15} filled /></span>{:else}<Icon name="folder" size={15} />{/if}{ed.folderLabel}<small>{ed.folderPath}</small>
                  </span>
                  <button class="btn" bind:this={folderBtn} onclick={() => (folderMenu = !folderMenu)}>Change…</button>
                </div>
              </div>
              <div class="row">
                <div class="t"><b>Start</b></div>
                <div class="c">
                  <span class="choice" role="radiogroup" aria-label="Start">
                    <button role="radio" aria-checked={!ed.paused} class:on={!ed.paused} onclick={() => edit("paused", false)}><Icon name="play" size={14} />Right away</button>
                    <button role="radio" aria-checked={ed.paused} class:on={ed.paused} onclick={() => edit("paused", true)}><Icon name="pause" size={14} />Paused</button>
                  </span>
                </div>
              </div>
              <div class="row">
                <div class="t"><b>Afterwards, the file</b>
                  <small>{["Stays where it is; Membrane remembers it and won't add it twice", "Gets .added on the end, so you can see what was taken", isWindows ? "Goes to the Recycle Bin, never deleted outright" : "Goes to the Trash, never deleted outright"][ed.after]}</small></div>
                <div class="c">
                  <span class="choice" role="radiogroup" aria-label="Afterwards">
                    <button role="radio" aria-checked={ed.after === 0} class:on={ed.after === 0} onclick={() => edit("after", 0)}><Icon name="check" size={14} />Leave it</button>
                    <button role="radio" aria-checked={ed.after === 1} class:on={ed.after === 1} onclick={() => edit("after", 1)}><Icon name="edit" size={14} />Rename</button>
                    <button role="radio" aria-checked={ed.after === 2} class:on={ed.after === 2} onclick={() => edit("after", 2)}><Icon name="trash" size={14} />{isWindows ? "Recycle Bin" : "Trash"}</button>
                  </span>
                </div>
              </div>
            </section>

            <section class="sec">
              <h3><span class="hi"><Icon name="clock" size={16} /></span>Lately in this folder<span class="h">{ed.since}</span></h3>
              {#if mine.length}
                <div class="box" role="list">
                  {#each mine as s (s.key)}{@render row(s, false)}{/each}
                </div>
              {:else}
                <p class="empty">Nothing has arrived yet. Drop a .torrent file in the folder to try it.</p>
              {/if}
            </section>
          </div>
        </div>
      {/if}
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <h1>Watched folders</h1>
    <span class="grow"></span>
    {#if folders.length}
      <PillButton icon="plus" label="Add folder" accent onclick={addFolder} />
    {/if}
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

{#if folderMenu && folderBtn}
  <Menu anchor={folderBtn} width={240} items={folderItems} onpick={pickFolder} onclose={() => (folderMenu = false)} />
{/if}

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .body { position: absolute; inset: var(--bar-height) 0 0 0; display: flex; }
  .glass {
    position: absolute; top: 0; left: 0; right: 0; z-index: 5;
    display: flex; align-items: center; gap: 10px;
    height: var(--bar-height); padding: 0 calc(var(--caption-width) + 10px) 0 22px;
    border-bottom: 1px solid var(--line);
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .captions { position: absolute; top: 0; right: 0; }
  h1 { margin: 0 8px 0 0; font-size: 15px; font-weight: 500; }
  .grow { flex: 1; }

  .rail {
    display: flex; flex: none; flex-direction: column; width: 248px; padding: 12px 10px;
    border-right: 1px solid var(--line); background: var(--surface); overflow-y: auto;
  }
  .rail h6 { margin: 14px 10px 6px; color: var(--ink-faint); font: 400 12px var(--font); }
  .feed {
    display: flex; align-items: center; gap: 10px; width: 100%; min-height: 36px; padding: 6px 8px;
    border: 0; border-radius: 8px; background: none; color: var(--ink); font-weight: 400; text-align: left;
  }
  .feed:hover { background: var(--surface-soft); }
  .feed.on { background: var(--side-on); font-weight: 500; }
  .feed .fn { display: flex; flex: 1; flex-direction: column; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .feed .fn small { overflow: hidden; color: var(--ink-faint); font-size: 11.5px; font-weight: 300; text-overflow: ellipsis; }
  .feed.err .fn small { color: var(--warn); }
  .feed.paused .fn { color: var(--ink-faint); }
  .n { color: var(--ink-faint); font-size: 12px; }
  .n.bad { display: flex; align-items: center; gap: 3px; color: var(--warn); font-weight: 500; }
  .feed.add { color: var(--accent); margin-top: 4px; }
  .pi { display: grid; place-items: center; width: 24px; }
  .next { display: flex; align-items: flex-start; gap: 7px; padding: 10px 8px 2px; border-top: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; line-height: 1.4; }
  .next > :global(svg) { flex: none; margin-top: 1px; }
  .next span { flex: 1; }

  /* A folder's tile: an open eye while watching, crossed out while paused, a warning while
     its folder is gone, a globe for a network drive (looked at now and then). */
  .mono {
    display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 7px;
    background: var(--row-icon-selected); color: var(--accent);
  }
  .mono.all { background: var(--field); color: var(--ink-dim); }
  .mono.st1 { background: var(--field); color: var(--ink-faint); }
  .mono.st2 { background: var(--peach-strong); color: var(--warn); }
  .mono.st3 { background: color-mix(in srgb, #7C3AED 13%, var(--surface)); color: #7C3AED; }
  :global([data-theme="dark"]) .mono.st3 { color: #A78BFA; }
  .mono.big { width: 34px; height: 34px; border-radius: 9px; }

  .list { flex: 1; min-width: 0; overflow-x: hidden; overflow-y: auto; }
  .strip { display: flex; align-items: center; gap: 10px; min-height: 58px; padding: 10px 24px; border-bottom: 1px solid var(--line); }
  .seg { display: inline-flex; height: 30px; padding: 2px; border-radius: 8px; background: var(--field); }
  .seg button { display: inline-flex; align-items: center; gap: 6px; padding: 0 11px; border: 1px solid transparent; border-radius: 6px; background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; }
  .seg button.on { border-color: var(--line); background: var(--surface); color: var(--ink); font-weight: 500; }
  .seg small { color: var(--ink-faint); font-size: 11.5px; font-weight: 400; }
  .hint { display: flex; align-items: center; gap: 6px; color: var(--ink-faint); font-size: 12.5px; }
  .hint :global(svg) { color: var(--up); }
  .label { display: flex; align-items: flex-end; gap: 7px; height: 36px; padding: 0 24px 7px; border-bottom: 1px solid var(--line-soft); color: var(--ink-faint); font-size: 12px; }

  .item { display: flex; align-items: center; gap: 14px; padding: 10px 24px; border-bottom: 1px solid var(--line-soft); cursor: default; }
  .item:hover { background: var(--surface-soft); }
  .ft { display: grid; flex: none; place-items: center; width: 24px; height: 24px; border-radius: 7px; background: var(--field); color: var(--ink-dim); }
  .s0 .ft { background: var(--pill-ok); color: var(--up); }
  .s2 .ft, .s4 .ft { background: var(--pill-error); color: var(--danger); }
  .tx { display: flex; flex: 1; flex-direction: column; gap: 3px; min-width: 0; }
  .name { overflow: hidden; font-size: 13.5px; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .s1 .name { color: var(--ink-dim); }
  .meta { display: flex; align-items: center; gap: 8px; height: 20px; min-width: 0; color: var(--ink-faint); font-size: 12px; white-space: nowrap; }
  .mt { overflow: hidden; text-overflow: ellipsis; }
  .af { flex: none; color: var(--ink-faint); }
  .tag { display: inline-flex; flex: none; align-items: center; gap: 4px; height: 20px; padding: 0 8px 0 6px; border-radius: 10px; font-size: 11.5px; }
  .tag.t0 { background: var(--pill-ok); color: var(--up); font-weight: 500; }
  .tag.t1 { background: var(--field); color: var(--ink-faint); }
  .tag.t2, .tag.t4 { background: var(--pill-error); color: var(--danger); }
  .tag.t3 { background: var(--field); color: var(--ink-dim); }
  .tag.t5 { background: var(--peach-strong); color: var(--warn); }
  .act { flex: none; display: flex; justify-content: flex-end; width: 120px; }
  .dl {
    display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 12px 0 10px; border: 0; border-radius: 14px;
    background: var(--pill); color: var(--ink); font-size: 12.5px; font-weight: 400;
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000000f;
  }
  .dl :global(svg) { color: var(--accent); }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .none { margin: 70px 24px; color: var(--ink-faint); text-align: center; }
  .end { margin: 18px 24px 30px; color: var(--ink-faint); font-size: 12px; text-align: center; }

  /* The picked folder */
  .col { padding-top: 18px; }
  .rhead { display: flex; align-items: center; gap: 12px; padding-bottom: 6px; }
  .fh { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .fh b { font-size: 14px; font-weight: 500; }
  .fh small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .folderbox { display: inline-flex; align-items: center; gap: 8px; max-width: 340px; height: 32px; padding: 0 12px 0 10px; overflow: hidden; border-radius: 8px; background: var(--field); font-weight: 400; white-space: nowrap; }
  .folderbox .fav { display: flex; color: var(--fav); }
  .folderbox small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; }
  .box { margin: 10px 0 4px; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); overflow: hidden; }
  .box .item { padding: 9px 14px; }
  .box .item:last-child { border-bottom: 0; }
  .empty { margin: 14px 0 4px; color: var(--ink-faint); }
  .tilebar { margin-top: 12px; }

  .first {
    display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 520px; margin: 110px auto 0; padding: 34px 28px 28px;
    border: 1.5px dashed color-mix(in srgb, var(--ink-faint) 40%, transparent); border-radius: 16px; text-align: center; height: fit-content;
  }
  .first .ic { display: grid; place-items: center; width: 48px; height: 48px; margin-bottom: 2px; border-radius: 13px; background: var(--row-icon-selected); color: var(--accent); }
  .first h2 { margin: 0; font-size: 16px; font-weight: 500; }
  .first p { max-width: 420px; margin: 0; color: var(--ink-dim); line-height: 1.5; }
  .first .acts { display: flex; gap: 10px; margin-top: 10px; }
  .first .where { display: flex; align-items: center; gap: 7px; margin-top: 10px; color: var(--ink-faint); font-size: 12.5px; }
</style>
