<!-- Settings › General: favourite folders (the same list and hearts as Add torrent),
     downloads, network, seeding, the app and its look. -->
<script lang="ts">
  import { call } from "../../view.svelte";
  import { Icon } from "../../lib/controls";
  import { S, put } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import Sw from "./Sw.svelte";
  import Num from "./Num.svelte";
  import FolderIcon from "./FolderIcon.svelte";

  type Fav = { name: string; path: string; free: string; used: number; default: boolean };
  const favs = $derived((S("favorites") ?? []) as Fav[]);
  const portState = $derived(Number(S("port-state") ?? 1));
  const enc = $derived(Number(S("encryption") ?? 1));
  const theme = $derived(Number(S("theme") ?? 2));

  // Small window previews for the theme choice, in the app's own colours.
  const light = { bg: "#FFFFFF", sd: "#F4F4F5", ln: "#E4E4E7", b: "#2563EB", g: "#22A35A" };
  const dark = { bg: "#111113", sd: "#0B0B0C", ln: "#2A2A2E", b: "#60A5FA", g: "#2F9E5E" };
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
      <div class="themes" role="radiogroup" aria-label="Theme">
        {#each ["Light", "Dark", "Follow system"] as l, i}
          <button class="th" class:on={theme === i} role="radio" aria-checked={theme === i} onclick={() => put("theme", i)}>
            <span class="pv">
              {#if i === 2}
                <span class="half a">{@render half(light)}</span><span class="half b">{@render half(dark)}</span>
              {:else}
                {@render half(i === 0 ? light : dark)}
              {/if}
            </span>
            <span class="lb"><span class="radio"></span>{l}</span>
          </button>
        {/each}
      </div>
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

{#snippet half(c: typeof light)}
  <span class="s" style:background={c.sd}><i style:background={c.ln}></i><i style:background={c.ln}></i><i style:background={c.ln}></i></span>
  <span class="m" style:background={c.bg}>
    <i style:background={c.ln} style:width="70%"></i>
    <i class="b" style:background={c.b} style:width="60%"></i>
    <i style:background={c.ln} style:width="55%"></i>
    <i class="b" style:background={c.g}></i>
  </span>
{/snippet}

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
  .themes { display: flex; gap: 12px; }
  .th { display: flex; flex-direction: column; align-items: center; gap: 7px; padding: 0; border: 0; background: none; color: var(--ink-dim); font-weight: 400; }
  .th.on { color: var(--ink); font-weight: 500; }
  .pv { position: relative; display: flex; width: 92px; height: 58px; overflow: hidden; border: 1px solid var(--line); border-radius: 8px; }
  .th.on .pv { border-color: var(--accent); box-shadow: 0 0 0 1px var(--accent); }
  .half { position: absolute; inset: 0; display: flex; }
  .half.a { clip-path: polygon(0 0, 100% 0, 0 100%); }
  .half.b { clip-path: polygon(100% 0, 100% 100%, 0 100%); }
  .s { display: flex; flex-direction: column; gap: 4px; width: 26px; padding: 7px 4px; }
  .s i { height: 3px; border-radius: 2px; }
  .m { display: flex; flex: 1; flex-direction: column; gap: 6px; padding: 8px 7px; }
  .m i { display: block; height: 3px; border-radius: 2px; }
  .m i.b { height: 4px; }
  .lb { display: flex; align-items: center; gap: 6px; }
  .lb .radio { width: 14px; height: 14px; border-radius: 7px; box-shadow: inset 0 0 0 1.5px var(--ink-faint); }
  .th.on .lb .radio { box-shadow: inset 0 0 0 4.5px var(--accent); }
</style>
