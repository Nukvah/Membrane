<!-- The Create torrent page (docs/design/source/create-torrent): replaces the main area like
     Statistics, flat sections like Settings in a 784 px column, under a glass top bar. What
     to share (drop area, or the picked file or folder with its biggest files), About it
     (name, comment, piece size), Trackers (one per row, checked as typed; Private), After
     creating (where the .torrent goes, seeding). The glass bottom bar carries the summary
     and Create, then the progress and Stop, then Show in folder / Show in list / Create
     another. A drop anywhere on the window while this page shows is what to share
     (main.rs `dropped`). The values live in CreateData (menus.rs). -->
<script lang="ts">
  import "./settings/settings.css";
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, Toggle, dragWindow } from "../lib/controls";
  import FolderIcon from "./settings/FolderIcon.svelte";

  let { onopen }: { onopen: (id: number) => void } = $props();

  type CreateFile = { path: string; size: string; share: number };

  const C = (k: string): any => view["CreateData." + k];
  const source = $derived(String(C("source") ?? ""));
  const picked = $derived(!!source);
  const folder = $derived(!!C("is-folder"));
  const busy = $derived(!!C("busy"));
  const done = $derived(!!C("done"));
  const bytes = $derived(Number(C("bytes") ?? 0));
  const files = $derived((C("files") ?? []) as CreateFile[]);
  const fileCount = $derived(Number(C("file-count") ?? 0));
  const piece = $derived(Number(C("piece-size") ?? 0));
  const hover = $derived(!!view["drop-hover"]);

  // Same as auto_piece_length in menus.rs: about 1,500 pieces, 256 KB to 16 MB.
  const SIZES = [0, 256 << 10, 1 << 20, 4 << 20, 16 << 20];
  function autoPiece(b: number): number {
    let p = 256 << 10;
    while (p < 16 << 20 && b / p > 1500) p *= 2;
    return p;
  }
  const plabel = (p: number) => (p >= 1 << 20 ? `${p / (1 << 20)} MB` : `${p / 1024} KB`);
  const pieceBytes = $derived(piece ? SIZES[piece] : autoPiece(bytes));
  const pieces = $derived(Math.max(1, Math.ceil(bytes / pieceBytes)));
  const num = (n: number) => n.toLocaleString("en-US");
  // Same as format::size: decimal units.
  function size(b: number): string {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let u = 0;
    while (b >= 1000 && u < units.length - 1) {
      b /= 1000;
      u++;
    }
    return `${u === 0 || b >= 100 ? b.toFixed(0) : b.toFixed(1)} ${units[u]}`;
  }

  // Trackers: one per line in CreateData.trackers.
  const trackers = $derived(
    String(C("trackers") ?? "")
      .split("\n")
      .map((t) => t.trim())
      .filter(Boolean),
  );
  const isTracker = (t: string) => /^(udp|https?):\/\/.+/i.test(t);
  const badAt = $derived(trackers.findIndex((t) => !isTracker(t)));
  const priv = $derived(!!C("private"));
  // Web seeds (BEP 19): one per line in CreateData.web-seeds, written as url-list.
  const seeds = $derived(
    String(C("web-seeds") ?? "")
      .split("\n")
      .map((t) => t.trim())
      .filter(Boolean),
  );
  const isSeed = (t: string) => /^https?:\/\/.+/i.test(t);
  const seedBadAt = $derived(seeds.findIndex((t) => !isSeed(t)));
  let addingSeed = $state("");
  function putSeeds(list: string[]) {
    set("CreateData.web-seeds", list.join("\n"));
  }
  function addSeeds(text: string) {
    const more = text
      .split(/[\r\n]+/)
      .map((t) => t.trim())
      .filter((t) => t && !seeds.includes(t));
    if (more.length) putSeeds([...seeds, ...more]);
  }
  function seedKey(e: KeyboardEvent) {
    if (e.key === "Enter" && addingSeed.trim()) {
      addSeeds(addingSeed);
      addingSeed = "";
    }
  }
  function seedPaste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text") ?? "";
    if (text.includes("\n")) {
      e.preventDefault();
      addSeeds(text);
    }
  }
  let adding = $state("");
  let addBox: HTMLInputElement | undefined = $state();

  function putTrackers(list: string[]) {
    set("CreateData.trackers", list.join("\n"));
    if (C("hint-is-error")) set("CreateData.hint", "");
  }
  function addTrackers(text: string) {
    const more = text
      .split(/[\r\n]+/)
      .map((t) => t.trim())
      .filter((t) => t && !trackers.includes(t));
    if (more.length) putTrackers([...trackers, ...more]);
  }
  function addKey(e: KeyboardEvent) {
    if (e.key === "Enter" && adding.trim()) {
      addTrackers(adding);
      adding = "";
    }
  }
  function addPaste(e: ClipboardEvent) {
    const text = e.clipboardData?.getData("text") ?? "";
    if (text.includes("\n")) {
      e.preventDefault();
      addTrackers(text);
    }
  }
  async function paste() {
    try {
      const text = await navigator.clipboard.readText();
      if (text.trim()) {
        addTrackers(text);
        return;
      }
    } catch {
      // No clipboard access here: Ctrl V in the field does the same.
    }
    addBox?.focus();
  }

  let showAll = $state(false);
  $effect(() => {
    if (!source) showAll = false;
  });
  const listed = $derived(showAll ? files : files.slice(0, 4));

  const torrentName = $derived(
    `${(folder && String(C("name") ?? "").trim()) || String(C("source-title") ?? "")}.torrent`,
  );
  const error = $derived(
    badAt >= 0
      ? `Fix tracker line ${badAt + 1} to create it`
      : seedBadAt >= 0
        ? `Fix web seed line ${seedBadAt + 1} to create it`
        : C("hint-is-error")
        ? String(C("hint") ?? "")
        : "",
  );

  let copied = $state(false);
  async function copyMagnet() {
    await navigator.clipboard?.writeText(String(C("magnet") ?? ""));
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }
</script>

<section class="page settings create" class:busy>
  <div class="scroll">
    <div class="col">
      {#if done}
        <div class="done">
          <span class="ok"><Icon name="check" size={18} weight={2.2} /></span>
          <div class="t">
            <b>Saved {C("done-file")}</b>
            <small>{C("done-note")}</small>
            {#if C("magnet")}
              <div class="mag">
                <Icon name="link" size={14} />
                <span>{C("magnet")}</span>
                <button class="btn" onclick={copyMagnet}><Icon name={copied ? "check" : "copy"} size={13} />{copied ? "Copied" : "Copy"}</button>
              </div>
            {/if}
          </div>
        </div>
      {/if}

      <section class="sec src">
        <h3><span class="hi"><Icon name="upload" size={16} /></span>What to share<span class="h">a single file, or a folder with everything inside it</span></h3>
        {#if !picked}
          <div class="drop" class:over={hover}>
            <span class="ic"><Icon name={hover ? "download" : "upload"} size={22} /></span>
            <b>{hover ? "Drop to share it" : "Drop a file or folder here"}</b>
            <small>Everything inside a folder goes into one torrent</small>
            {#if !hover}
              <div class="acts">
                <PillButton icon="file" label="Choose file…" onclick={() => call("CreateData.browse-file")} />
                <PillButton icon="folder" label="Choose folder…" onclick={() => call("CreateData.browse-folder")} />
              </div>
            {/if}
          </div>
        {:else}
          <div class="picked">
            <span class="big" class:file={!folder}>
              {#if folder}<FolderIcon />{:else}<Icon name="file" size={24} />{/if}
            </span>
            <div class="t">
              <b>{C("source-title")}</b>
              <small>{C("source-info")}</small>
            </div>
            {#if !busy && !done}
              <button class="btn" onclick={() => call(folder ? "CreateData.browse-folder" : "CreateData.browse-file")}><Icon name="refresh" size={15} />Change…</button>
            {/if}
          </div>
          {#if folder && files.length}
            <div class="files">
              {#each listed as f (f.path)}
                {@const k = f.path.lastIndexOf("/")}
                <div class="f">
                  <Icon name="file" size={15} />
                  <span class="nm">{#if k > 0}<span>{f.path.slice(0, k + 1)}</span>{/if}{f.path.slice(k + 1)}</span>
                  <span class="bar"><i style:width="{Math.max(3, f.share * 100)}%"></i></span>
                  <span class="sz">{f.size}</span>
                </div>
              {/each}
              {#if files.length > 4}
                <button class="more" onclick={() => (showAll = !showAll)}>
                  <Icon name={showAll ? "chevron-up" : "chevron-down"} size={14} />
                  {#if showAll}Show fewer{:else}Show all {num(fileCount)} files, biggest first{/if}
                </button>
              {/if}
              {#if showAll && fileCount > files.length}
                <p class="rest">and {num(fileCount - files.length)} smaller files</p>
              {/if}
            </div>
          {/if}
        {/if}
      </section>

      <section class="sec" class:off={!picked}>
        <h3><span class="hi"><Icon name="info" size={16} /></span>About it<span class="h">stored in the .torrent file</span></h3>
        <div class="row">
          <div class="t"><b>Name</b><small>{picked && !folder ? "A single file keeps its own name" : "Shown to everyone who adds it"}</small></div>
          <div class="c">
            {#if picked && !folder}
              <span class="field wide lock"><Icon name="lock" size={14} /><input value={C("name") ?? ""} disabled /></span>
            {:else}
              <label class="field wide"><Icon name="edit" size={14} /><input value={C("name") ?? ""} placeholder="From the file or folder" oninput={(e) => set("CreateData.name", e.currentTarget.value)} /></label>
            {/if}
          </div>
        </div>
        <div class="row">
          <div class="t"><b>Comment</b><small>Optional, shown in the torrent's Info</small></div>
          <div class="c"><label class="field wide"><Icon name="edit" size={14} /><input value={C("comment") ?? ""} placeholder="Optional" oninput={(e) => set("CreateData.comment", e.currentTarget.value)} /></label></div>
        </div>
        <div class="row">
          <div class="t"><b>Piece size</b><small>{picked ? `${num(pieces)} pieces of ${plabel(pieceBytes)}${piece ? "" : " · Auto aims for about 1,500"}` : "Auto picks about 1,500 pieces"}</small></div>
          <div class="c">
            <span class="choice" role="radiogroup" aria-label="Piece size">
              {#each SIZES as z, i}
                <button role="radio" aria-checked={piece === i} class:on={piece === i} onclick={() => set("CreateData.piece-size", i)}>
                  {#if i === 0}<Icon name="bolt" size={14} />{picked ? `Auto · ${plabel(autoPiece(bytes))}` : "Auto"}{:else}{plabel(z)}{/if}
                </button>
              {/each}
            </span>
          </div>
        </div>
      </section>

      <section class="sec" class:off={!picked}>
        <h3>
          <span class="hi"><Icon name="globe" size={16} /></span>Trackers<span class="h">where peers look for each other</span>
          <span class="r"><button class="lnk" onclick={paste}><Icon name="copy" size={14} />Paste</button></span>
        </h3>
        <div class="trk">
          {#each trackers as t, i (t)}
            <div class="ln" class:bad={i === badAt}>
              <span class="g"><Icon name={i === badAt ? "alert" : "globe"} size={13} /></span>
              <span class="u">{t}</span>
              <button class="x" aria-label="Remove" onclick={() => putTrackers(trackers.filter((_, j) => j !== i))}><Icon name="close" size={13} /></button>
            </div>
          {/each}
          <label class="add">
            <Icon name="plus" size={15} />
            <input
              bind:this={addBox}
              bind:value={adding}
              placeholder={trackers.length ? "Add another: udp://, http:// or https://" : "Add a tracker: udp://, http:// or https://"}
              onkeydown={addKey}
              onpaste={addPaste}
            />
            <kbd>Enter</kbd>
          </label>
        </div>
        {#if badAt >= 0}
          <p class="tnote bad"><Icon name="alert" size={14} />Line {badAt + 1} isn't a tracker address. It starts with udp://, http:// or https://.</p>
        {:else if priv && !trackers.length}
          <p class="tnote warn"><Icon name="alert" size={14} />A private torrent with no tracker can't be found by anyone. Add one, or turn Private off.</p>
        {:else}
          <p class="tnote"><Icon name="info" size={14} />{#if trackers.length}{trackers.length} {trackers.length === 1 ? "tracker" : "trackers"}, tried in this order.{" "}{/if}No trackers is fine too: peers still find it through DHT.</p>
        {/if}
        <div class="row">
          <div class="t"><b>Private</b><small>Only the trackers above; no DHT, peer exchange or local discovery</small></div>
          <div class="c">
            {#if priv}<span class="faint"><Icon name="lock" size={15} /></span>{/if}
            <Toggle on={priv} label="Private" onchange={(on) => set("CreateData.private", on)} />
          </div>
        </div>
      </section>

      <section class="sec" class:off={!picked}>
        <h3>
          <span class="hi"><Icon name="download" size={16} /></span>Web seeds<span class="h">web servers with the same files</span>
        </h3>
        <div class="trk">
          {#each seeds as t, i (t)}
            <div class="ln" class:bad={i === seedBadAt}>
              <span class="g"><Icon name={i === seedBadAt ? "alert" : "globe"} size={13} /></span>
              <span class="u">{t}</span>
              <button class="x" aria-label="Remove" onclick={() => putSeeds(seeds.filter((_, j) => j !== i))}><Icon name="close" size={13} /></button>
            </div>
          {/each}
          <label class="add">
            <Icon name="plus" size={15} />
            <input
              bind:value={addingSeed}
              placeholder={seeds.length ? "Add another: http:// or https://" : "Add a web seed: http:// or https://"}
              onkeydown={seedKey}
              onpaste={seedPaste}
            />
            <kbd>Enter</kbd>
          </label>
        </div>
        {#if seedBadAt >= 0}
          <p class="tnote bad"><Icon name="alert" size={14} />Line {seedBadAt + 1} isn't a web address. It starts with http:// or https://.</p>
        {:else}
          <p class="tnote"><Icon name="info" size={14} />{folder ? "The folder that holds" : "The address of"} {String(C("source-title") ?? "what you share")}{folder ? " on the server" : ""}. Downloaders fetch from it when peers are slow or missing. Optional.</p>
        {/if}
      </section>

      <section class="sec" class:off={!picked}>
        <h3><span class="hi"><Icon name="play" size={16} /></span>After creating</h3>
        <div class="row">
          <div class="t"><b>Save the .torrent to</b><small>Next to what you share, unless you pick another folder</small></div>
          <div class="c">
            {#if C("save-dir")}<span class="addr dir"><FolderIcon />{C("save-dir")}</span>{/if}
            <button class="btn" onclick={() => call("CreateData.browse-save")}><Icon name="open" size={15} />Change…</button>
          </div>
        </div>
        <div class="row">
          <div class="t"><b>Start seeding right away</b><small>Adds it to your list from the files where they are</small></div>
          <div class="c"><Toggle on={!!C("seed")} label="Start seeding right away" onchange={(on) => set("CreateData.seed", on)} /></div>
        </div>
      </section>
    </div>
  </div>

  <header class="glass top" use:dragWindow>
    <h1><Icon name="file-plus" size={17} />Create torrent</h1>
    <div class="captions"><CaptionButtons /></div>
  </header>

  <footer class="glass bottom">
    {#if busy}
      <div class="prog">
        <div class="l">
          <span>Reading pieces</span><b>{C("progress-label")}</b>
          {#if C("eta")}<span class="r"><Icon name="clock" size={13} />{C("eta")}</span>{/if}
        </div>
        <div class="pbar"><i style:width="{(C('progress') ?? 0) * 100}%"></i></div>
      </div>
      <PillButton icon="close" label="Stop" onclick={() => call("CreateData.stop")} />
    {:else if done}
      <span class="msg ok"><Icon name="check" size={16} /><b>{C("done-file")}</b>{#if C("seed")}<span class="dim">seeding</span>{/if}</span>
      <PillButton icon="folder" label="Show in folder" onclick={() => call("CreateData.show-in-folder")} />
      {#if C("seed")}
        <PillButton icon="list" label="Show in list" disabled={(C("done-id") ?? -1) < 0} onclick={() => onopen(C("done-id"))} />
      {/if}
      <PillButton icon="plus" label="Create another" accent onclick={() => call("CreateData.clear")} />
    {:else if !picked}
      <span class="msg"><Icon name="info" size={16} />Pick a file or folder first</span>
      <PillButton icon="file-plus" label="Create torrent" accent disabled />
    {:else}
      {#if error}
        <span class="msg bad"><Icon name="alert" size={16} /><span class="cut">{error}</span></span>
      {:else}
        <span class="msg">
          <Icon name="file" size={16} /><b>{torrentName}</b>
          <span class="dim">{size(bytes)} · {num(pieces)} pieces · {priv && !trackers.length ? "private, no trackers" : `${trackers.length} ${trackers.length === 1 ? "tracker" : "trackers"}`}{seeds.length ? ` · ${seeds.length} ${seeds.length === 1 ? "web seed" : "web seeds"}` : ""}</span>
        </span>
      {/if}
      <button class="quietpill" onclick={() => call("CreateData.clear")}><Icon name="undo" size={15} />Start over</button>
      <PillButton icon="file-plus" label="Create torrent" accent disabled={badAt >= 0 || seedBadAt >= 0} onclick={() => call("CreateData.create")} />
    {/if}
  </footer>
</section>

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: var(--bar-height) 0 56px; }
  .scroll::-webkit-scrollbar-track { margin: var(--bar-height) 0 56px; }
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
  .top {
    top: 0;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 22px;
    border-bottom: 1px solid var(--line);
  }
  .captions { position: absolute; top: 0; right: 0; }
  h1 { display: flex; align-items: center; gap: 9px; margin: 0; font-size: 15px; font-weight: 500; }
  h1 :global(svg) { color: var(--ink-faint); }
  .bottom { bottom: 0; height: 56px; padding: 0 16px 0 22px; border-top: 1px solid var(--line); }

  .msg { display: flex; flex: 1; align-items: center; gap: 9px; min-width: 0; overflow: hidden; color: var(--ink-dim); white-space: nowrap; }
  .msg b { overflow: hidden; color: var(--ink); font-weight: 500; text-overflow: ellipsis; }
  .msg .dim { color: var(--ink-faint); }
  .msg .cut { overflow: hidden; text-overflow: ellipsis; }
  .msg.ok > :global(svg) { color: var(--up); }
  .msg.bad { color: var(--danger); }
  .quietpill {
    display: inline-flex; flex: none; align-items: center; gap: 7px; height: 34px; padding: 0 13px 0 11px;
    border: 0; border-radius: 17px; background: none; color: var(--ink-dim); font-weight: 400;
  }
  .quietpill:hover { background: var(--field); color: var(--ink); }

  .prog { display: flex; flex: 1; flex-direction: column; gap: 7px; min-width: 0; margin-right: 18px; }
  .prog .l { display: flex; align-items: center; gap: 6px; color: var(--ink-dim); font-size: 12.5px; }
  .prog .l b { color: var(--ink); font-weight: 500; }
  .prog .l .r { display: inline-flex; align-items: center; gap: 5px; margin-left: auto; color: var(--ink-faint); }
  .pbar { position: relative; height: 6px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .pbar i { position: absolute; inset: 0 auto 0 0; overflow: hidden; border-radius: 3px; background: var(--bar-down); transition: width 0.2s linear; }
  .pbar i::after {
    content: ""; position: absolute; inset: 0;
    background: linear-gradient(90deg, transparent, var(--shine), transparent) no-repeat;
    background-size: 40% 100%;
    animation: sweep 2s linear infinite;
  }
  @keyframes sweep { from { background-position: -60% 0; } to { background-position: 160% 0; } }
  @media (prefers-reduced-motion: reduce) { .pbar i::after { animation: none; opacity: 0; } }

  .busy .sec:not(.src) { opacity: 0.55; pointer-events: none; }
  .create .sec.off { opacity: 0.45; pointer-events: none; }
  .create .sec.off .row { opacity: 1; }

  .drop {
    display: flex; flex-direction: column; align-items: center; gap: 6px; margin-top: 14px; padding: 30px 20px 28px;
    border: 1.5px dashed color-mix(in srgb, var(--ink-faint) 45%, transparent); border-radius: 12px; text-align: center;
    transition: background 0.15s, border-color 0.15s;
  }
  .drop .ic { display: grid; place-items: center; width: 44px; height: 44px; margin-bottom: 6px; border-radius: 12px; background: var(--row-icon-selected); color: var(--accent); }
  .drop b { font-size: 14px; font-weight: 500; }
  .drop small { color: var(--ink-dim); font-size: 12.5px; }
  .drop .acts { display: flex; gap: 10px; margin-top: 12px; }
  .drop.over { border-color: var(--accent); background: color-mix(in srgb, var(--accent) 7%, transparent); }
  .drop.over .ic { background: var(--accent); color: var(--on-accent); }

  .picked { display: flex; align-items: center; gap: 14px; padding: 16px 0 14px; }
  .picked .big { display: grid; flex: none; place-items: center; width: 44px; height: 44px; border-radius: 12px; background: var(--field); }
  .picked .big :global(svg) { width: 26px; height: 26px; }
  .picked .big.file { color: var(--ink-dim); }
  .picked .big.file :global(svg) { width: 24px; height: 24px; }
  .picked .t { flex: 1; min-width: 0; }
  .picked .t b { display: block; overflow: hidden; font-size: 15px; font-weight: 500; text-overflow: ellipsis; white-space: nowrap; }
  .picked .t small { display: block; margin-top: 3px; overflow: hidden; color: var(--ink-dim); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }

  .files { overflow: hidden; border: 1px solid var(--line); border-radius: 10px; }
  .files .f { display: flex; align-items: center; gap: 10px; height: 32px; padding: 0 14px; border-bottom: 1px solid var(--line-soft); font-size: 12.5px; }
  .files .f :global(svg) { color: var(--ink-faint); }
  .files .nm { flex: 1; min-width: 0; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .files .nm span { color: var(--ink-faint); font-weight: 300; }
  .files .sz { min-width: 56px; color: var(--ink-faint); text-align: right; }
  .files .bar { width: 80px; height: 4px; overflow: hidden; border-radius: 2px; background: var(--bar-track); }
  .files .bar i { display: block; height: 100%; border-radius: 2px; background: color-mix(in srgb, var(--ink-faint) 55%, transparent); }
  .files .more { display: flex; align-items: center; gap: 6px; width: 100%; height: 32px; padding: 0 14px; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .files .rest { margin: 0; padding: 0 14px 10px 34px; color: var(--ink-faint); font-size: 12.5px; }

  .field.wide { width: 340px; }
  .field.lock { border-color: transparent; background: var(--field); }
  .field.lock input { color: var(--ink-dim); }
  .faint { display: flex; color: var(--ink-faint); }
  .addr.dir { max-width: 300px; overflow: hidden; text-overflow: ellipsis; user-select: text; }
  .addr.dir > :global(svg:first-child) { flex: none; }

  .trk { margin-top: 12px; overflow: hidden; border: 1px solid var(--line); border-radius: 10px; background: var(--surface); }
  .trk:focus-within { border-color: var(--accent); box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent); }
  .trk .ln { display: flex; align-items: center; gap: 10px; height: 34px; padding: 0 10px 0 12px; border-bottom: 1px solid var(--line-soft); font-weight: 400; }
  .trk .g { display: grid; flex: none; place-items: center; width: 20px; height: 20px; border-radius: 6px; background: var(--field); color: var(--ink-faint); }
  .trk .u { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; user-select: text; }
  .trk .x { display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: 0; border-radius: 12px; background: none; color: var(--ink-faint); opacity: 0; }
  .trk .ln:hover .x, .trk .x:focus-visible { opacity: 1; }
  .trk .x:hover { background: var(--field); color: var(--ink); }
  .trk .ln.bad { background: color-mix(in srgb, var(--danger) 10%, transparent); }
  .trk .ln.bad .g { background: none; color: var(--danger); }
  .trk .ln.bad .u { color: var(--danger); }
  .trk .add { display: flex; align-items: center; gap: 10px; height: 38px; padding: 0 12px; }
  .trk .add > :global(svg) { color: var(--accent); }
  .trk .add input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); font: inherit; font-weight: 400; }
  .trk .add input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .trk kbd { padding: 1px 6px; border: 1px solid var(--line); border-radius: 5px; color: var(--ink-faint); font: inherit; font-size: 11.5px; }
  .tnote { display: flex; align-items: center; gap: 7px; margin: 9px 0 0; color: var(--ink-faint); font-size: 12.5px; }
  .tnote.bad { color: var(--danger); }
  .tnote.warn { color: var(--warn); }

  .done { display: flex; align-items: center; gap: 14px; margin: 4px 0 6px; padding: 14px 16px; border-radius: 12px; background: var(--pill-ok); }
  .done .ok { display: grid; flex: none; place-items: center; width: 36px; height: 36px; border-radius: 18px; background: var(--up); color: var(--on-accent); }
  .done .t { flex: 1; min-width: 0; }
  .done .t b { display: block; font-size: 14px; font-weight: 500; }
  .done .t small { color: var(--ink-dim); font-size: 12.5px; }
  .mag {
    display: flex; align-items: center; gap: 10px; height: 36px; margin-top: 10px; padding: 0 6px 0 12px; border-radius: 9px;
    background: color-mix(in srgb, var(--surface) 70%, transparent); color: var(--ink-dim); font-family: "Roboto Mono", monospace; font-size: 12px; font-weight: 400;
  }
  .mag > :global(svg) { flex: none; color: var(--ink-faint); }
  .mag span { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; user-select: all; }
  .mag .btn { height: 26px; padding: 0 10px 0 8px; font-family: "Funnel Sans", sans-serif; font-size: 12.5px; }
</style>
