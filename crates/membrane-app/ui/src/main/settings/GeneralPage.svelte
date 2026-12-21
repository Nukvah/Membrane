<!-- Settings › General: favourite folders (the same list and hearts as Add torrent),
     downloads, network, seeding, the app and its look. -->
<script lang="ts">
  import { view, call, set } from "../../view.svelte";
  import { Icon, NumberBox, Toggle } from "../../lib/controls";
  import { S, put } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import Sw from "./Sw.svelte";
  import Num from "./Num.svelte";
  import FolderIcon from "./FolderIcon.svelte";
  import ThemePicker from "./ThemePicker.svelte";

  type Fav = { name: string; path: string; free: string; used: number; default: boolean };
  const favs = $derived((S("favorites") ?? []) as Fav[]);
  const portState = $derived(Number(S("port-state") ?? 1));
  const enc = $derived(Number(S("encryption") ?? 1));

  // Watched folders' shared settings (watch_view.rs).
  type WatchSettings = { on: boolean; ask_above: number; network_secs: number; notify: boolean; folders: number };
  const ws = $derived((view["WatchData.settings"] ?? {}) as WatchSettings);
  const NET = [30, 60, 300];
  function putWatch(k: keyof WatchSettings, v: unknown) {
    call("WatchData.settings-set", { ...$state.snapshot(ws), [k]: v });
  }
  let askAbove = $state("20");
  $effect.pre(() => {
    askAbove = String(ws.ask_above ?? 20);
  });
</script>

<div class="col">
  <Sec icon="heart" fav title="Favourite folders" hint="show in the sidebar and in Add torrent; new torrents go to the default one" groups={[5]}>
    <div class="flist">
      {#each favs as f, i (f.path)}
        <div class="frow">
          <FolderIcon />
          <span class="fn">{f.name}</span>
          <span class="fp" title={f.path}>{f.path}</span>
          {#if f.free}
            <span class="fb"><i style:width="{Math.min(1, f.used) * 100}%"></i></span>
            <span class="ff">{f.free}</span>
          {/if}
          <span class="slot">
            {#if f.default}
              <span class="def"><Icon name="check" size={12} />Default</span>
            {:else}
              <button class="mk" onclick={() => call("SettingsData.fav-default", i)}><Icon name="check" size={13} />Make default</button>
            {/if}
          </span>
          <button class="hrt" title="Remove from favourites" aria-label="Remove {f.name} from favourites" onclick={() => call("SettingsData.fav-remove", i)}>
            <Icon name="heart" size={16} filled />
          </button>
        </div>
      {/each}
      {#if favs.length < 8}
        <button class="frow add" onclick={() => call("SettingsData.fav-add")}>
          <span class="pi"><Icon name="plus" size={16} /></span>Add a folder<small>{favs.length} of 8</small>
        </button>
      {/if}
    </div>
  </Sec>

  <Sec icon="folder" title="Downloads" hint="for torrents added from now on" groups={[5]}>
    <Row label="Save new torrents to" hint="The default favourite; Add torrent can pick another">
      <span class="folderbox"><FolderIcon /><span>{S("folder") ?? ""}</span></span>
      <button class="btn" onclick={() => call("SettingsData.change-folder")}><Icon name="open" size={15} />Change…</button>
    </Row>
    <Row label="Keep unfinished files in a separate folder" hint={S("separate-note") ?? ""}><Sw k="separate" label="Keep unfinished files in a separate folder" /></Row>
    <Row label="Start torrents right away" hint="Otherwise they are added paused"><Sw k="start-now" label="Start torrents right away" /></Row>
    <Row label="Pre-allocate disk space" hint="Reserves the full size up front"><Sw k="preallocate" label="Pre-allocate disk space" /></Row>
    <Row label="Check hybrid torrents against both hashes" hint="Also checks v2 hashes and stops a torrent whose two halves disagree; about twice the hashing"><Sw k="check-both" label="Check hybrid torrents against both hashes" /></Row>
  </Sec>

  <Sec icon="eye" title="Watched folders" hint={ws.folders ? `${ws.folders === 1 ? "1 folder" : `${ws.folders} folders`}; each has its own settings` : "none yet"} groups={[14]}>
    {#snippet right()}<Toggle on={!!ws.on} label="Watch folders" onchange={(on) => putWatch("on", on)} />{/snippet}
    <Row label="Ask first when many arrive at once" hint="More than this in one go waits on the Watched folders page; guards against a folder full of old files">
      <NumberBox label="Ask first above" bind:value={askAbove} width={110} suffix="files"
        ondone={() => { const n = parseInt(askAbove, 10); if (n >= 0 && n !== ws.ask_above) putWatch("ask_above", n); else askAbove = String(ws.ask_above ?? 20); }} />
    </Row>
    <Row label="Network drives" hint="Shares don't report new files reliably, so Membrane looks in them now and then">
      <Choice label="Network drives" current={NET.indexOf(ws.network_secs)} options={NET.map((n) => ({ label: n < 60 ? `${n} s` : `${n / 60} min` }))} onchange={(i) => putWatch("network_secs", NET[i])} />
    </Row>
    <Row label="Notify when a folder adds a torrent"><Toggle on={!!ws.notify} label="Notify when a folder adds a torrent" onchange={(on) => putWatch("notify", on)} /></Row>
    <div class="gnote"><Icon name="info" size={15} />Membrane listens for the system's file notifications, so a quiet folder costs nothing; files are read once, shared, and never kept open.</div>
    <div class="gnote"><button class="lnk" onclick={() => { set("view", 5); call("view-changed", 5); }}><Icon name="eye" size={14} />Open Watched folders</button></div>
  </Sec>

  <Sec icon="globe" title="Network" hint="how peers find and reach you" groups={[6]}>
    <Row label="Listening port" hint={S("port-note") ?? ""}>
      <span class="chip" class:ok={portState === 0} class:bad={portState === 2} class:idle={portState === 1}>
        <Icon name={portState === 0 ? "check" : portState === 2 ? "alert" : "dash"} size={13} />{S("port-label") ?? ""}
      </span>
      <Num k="port" label="Listening port" width={72} placeholder="auto" />
    </Row>
    <Row label="Map the port with UPnP" hint="Lets peers reach you behind a router"><Sw k="upnp" label="Map the port with UPnP" /></Row>
    <Row label="DHT, peer exchange, local discovery" hint="Find peers without trackers"><Sw k="discovery" label="DHT, peer exchange, local discovery" /></Row>
    <Row
      label="Encryption"
      hint={["Plain connections only; encrypted peers are turned away", "Encrypt whenever the peer can", "Only peers that encrypt; fewer peers"][enc]}
    >
      <Choice
        label="Encryption"
        current={enc}
        options={[{ icon: "close", label: "Off" }, { icon: "shield", label: "When possible" }, { icon: "lock", label: "Always" }]}
        onchange={(i) => put("encryption", i)}
      />
    </Row>
    {#if S("network-note")}<div class="gnote"><Icon name="info" size={15} />{S("network-note")}</div>{/if}
  </Sec>

  <Sec icon="upload" title="Seeding" hint="when a finished torrent stops sharing; one torrent can differ in Torrent settings" groups={[7]}>
    <Row label="Stop at ratio" hint="Empty: no limit"><Num k="seed-ratio" label="Stop at ratio" width={98} suffix="ratio" placeholder="–" /></Row>
    <Row label="Or after" hint="Counted from when it finished"><Num k="seed-days" label="Seeding days" width={98} suffix="days" placeholder="–" /></Row>
    <Row label="Then" hint={Number(S("seed-then") ?? 0) ? "Removing keeps the downloaded files" : "It stays in the list, paused"}>
      <Choice
        label="Then"
        current={Number(S("seed-then") ?? 0)}
        options={[{ icon: "pause", label: "Pause" }, { icon: "trash", label: "Remove from list" }]}
        onchange={(i) => put("seed-then", i)}
      />
    </Row>
  </Sec>

  <Sec icon="monitor" title="App" hint="start, tray and notifications" groups={[8]}>
    <Row label="Open at login" hint="Starts in the tray"><Sw k="open-at-login" label="Open at login" /></Row>
    <Row label="Close to tray" hint={S("tray-note") ?? ""}><Sw k="close-to-tray" label="Close to tray" /></Row>
    <Row label="Notify when a download finishes"><Sw k="notify-finished" label="Notify when a download finishes" /></Row>
    <Row label="Open magnet links and .torrent files" hint={S("handler-note") ?? ""}>
      {#if S("handler-is-membrane")}
        <span class="chip ok"><Icon name="check" size={13} />Membrane</span>
      {:else}
        <button class="btn acc" onclick={() => call("SettingsData.use-membrane")}><Icon name="link" size={15} />Use Membrane</button>
      {/if}
    </Row>
  </Sec>

  <Sec icon="moon" title="Look" groups={[8]}>
    <Row label="Theme" hint="Follow system switches with Windows or GNOME">
      <ThemePicker />
    </Row>
    <Row label="Interface size" hint="Auto follows the system scale · applies after a restart">
      <Choice
        label="Interface size"
        current={Number(S("interface-size") ?? 0)}
        options={[{ icon: "monitor", label: "Auto" }, { label: "100%" }, { label: "150%" }, { label: "200%" }, { label: "300%" }]}
        onchange={(i) => put("interface-size", i)}
      />
    </Row>
    {#if S("needs-restart")}
      <div class="tilebar">
        <Icon name="refresh" size={16} />
        <span class="t">The new interface size shows after a restart</span>
        <button class="btn acc" onclick={() => call("SettingsData.restart-now")}><Icon name="refresh" size={15} />Restart now</button>
      </div>
    {/if}
  </Sec>

  <div class="foot"><Icon name="check" size={14} />Changes apply right away</div>
</div>

<style>
  .flist { margin: 12px 0 8px; padding: 4px; overflow: hidden; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .frow { display: flex; align-items: center; gap: 10px; width: 100%; height: 40px; padding: 0 6px 0 12px; border: 0; border-radius: 7px; background: none; color: var(--ink); text-align: left; }
  .frow:hover { background: var(--surface-soft); }
  .fn { flex: none; width: 120px; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .fp { flex: 1; min-width: 0; overflow: hidden; color: var(--ink-faint); font-size: 12.5px; text-overflow: ellipsis; white-space: nowrap; }
  .fb { display: block; flex: none; width: 64px; height: 3px; overflow: hidden; border-radius: 2px; background: var(--bar-track); }
  .fb i { display: block; height: 100%; background: var(--bar-paused); }
  .ff { width: 84px; color: var(--ink-faint); font-size: 12.5px; text-align: right; white-space: nowrap; }
  .slot { display: flex; flex: none; justify-content: flex-end; width: 112px; }
  .def { display: inline-flex; flex: none; align-items: center; gap: 4px; height: 22px; padding: 0 8px; border-radius: 11px; background: var(--row-icon-selected); color: var(--accent); font-size: 11.5px; font-weight: 500; }
  .mk { display: inline-flex; flex: none; align-items: center; gap: 5px; height: 26px; padding: 0 9px 0 7px; border: 0; border-radius: 13px; background: none; color: var(--ink-faint); font-size: 12px; font-weight: 400; opacity: 0; }
  .frow:hover .mk, .mk:focus-visible { opacity: 1; }
  .mk:hover { background: var(--field); color: var(--ink); }
  .hrt { display: grid; flex: none; place-items: center; width: 28px; height: 28px; padding: 0; border: 0; border-radius: 14px; background: none; color: var(--fav); }
  .hrt:hover { background: var(--field); }
  .hrt :global(svg) { transition: transform 0.15s; }
  .hrt:hover :global(svg) { transform: scale(1.12); }
  .add { color: var(--accent); font-weight: 400; }
  .pi { display: grid; place-items: center; width: 18px; }
  .add small { margin-left: auto; padding-right: 8px; color: var(--ink-faint); font-size: 12.5px; }
  .folderbox { display: inline-flex; align-items: center; gap: 8px; max-width: 300px; height: 32px; padding: 0 12px 0 10px; border-radius: 8px; background: var(--field); font-weight: 400; }
  .folderbox span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
