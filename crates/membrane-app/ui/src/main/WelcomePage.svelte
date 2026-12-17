<!-- The first start (welcome.rs, docs/design/source/welcome): one page in the whole window,
     no sidebar yet. Every row is the real setting and applies at once, like Settings; the
     glass bottom bar says what Skip keeps, and Start using Membrane closes the page. -->
<script lang="ts">
  import "./settings/settings.css";
  import { view, call, set } from "../view.svelte";
  import { CaptionButtons, Icon, PillButton, Toggle, dragWindow } from "../lib/controls";
  import appIcon from "../../../data/icon/app-256.png";
  import logoDark from "../assets/logo-dark-ink.png";
  import logoLight from "../assets/logo-light-ink.png";
  import { S, put } from "./settings/settings";
  import Sec from "./settings/Sec.svelte";
  import Row from "./settings/Row.svelte";
  import Choice from "./settings/Choice.svelte";
  import Sw from "./settings/Sw.svelte";
  import Amount from "./settings/Amount.svelte";
  import ThemePicker from "./settings/ThemePicker.svelte";

  const W = (k: string): any => view["WelcomeData." + k];
  const bring = $derived(Number(W("bring") ?? 0) === 1);
  const client = $derived(Number(W("client") ?? 0) === 0 ? "qBittorrent" : "Transmission");
  const resize = $derived(Number(S("interface-size") ?? 0) !== Number(W("size-at-start") ?? 0));

  // The limit boxes keep what is typed until they lose focus; welcome.rs reads them then.
  let down = $state("");
  let up = $state("");
  $effect.pre(() => {
    down = String(W("down") ?? "");
  });
  $effect.pre(() => {
    up = String(W("up") ?? "");
  });
  function limits() {
    set("WelcomeData.down", down);
    set("WelcomeData.up", up);
    call("WelcomeData.limits-edited");
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter") (e.target as HTMLInputElement).blur();
  }
</script>

<section class="page settings">
  <div class="scroll">
    <div class="col">
      <div class="hero">
        <img src={appIcon} alt="" />
        <div>
          <h2>Welcome to Membrane</h2>
          <p>A few choices to start with. Every one of them is also in Settings, so nothing here is final.</p>
        </div>
      </div>

      {#if W("found")}
        <div class="imp" class:on={bring}>
          <span class="tl"><Icon name="arrow-in" size={20} /></span>
          <div class="t">
            <b>{W("found-title") ?? ""}</b>
            {#if bring}
              <small class="go"><Icon name="check" size={13} />After Start, Import opens with {client} picked, so you can look before anything moves</small>
            {:else}
              <small>{W("found-hint") ?? ""}</small>
            {/if}
          </div>
          <Choice
            label="Bring the torrents over"
            current={bring ? 1 : 0}
            options={[{ icon: "close", label: "Not now" }, { icon: "arrow-in", label: "Bring them over" }]}
            onchange={(i) => set("WelcomeData.bring", i)}
          />
        </div>
      {/if}

      <Sec icon="download" title="Downloads">
        <Row label="Save torrents to" hint="Becomes your first favourite folder. Add more later in Settings or when you add a torrent.">
          <span class="folderbox"><span class="fav"><Icon name="heart" size={15} filled /></span><span>{W("folder") ?? ""}</span></span>
          <button class="btn" onclick={() => call("SettingsData.change-folder")}><Icon name="folder" size={15} />Change…</button>
        </Row>
        <Row label="Open magnet links and .torrent files" hint={S("handler-is-membrane") ? "Membrane already opens them" : (W("handler-hint") ?? "")}>
          {#if S("handler-is-membrane")}
            <span class="chip ok"><Icon name="check" size={13} />Membrane</span>
          {:else}
            <Toggle on={!!W("handler-on")} label="Open magnet links and .torrent files" onchange={(on) => set("WelcomeData.handler-on", on)} />
          {/if}
        </Row>
      </Sec>

      <Sec icon="bolt" title="Speed & data" hint="scheduled limits and more are in Settings">
        <Row label="Limit speed" hint="Leave empty for no limit">
          <label class="num">
            <span class="ar d"><Icon name="arrow-down-long" size={15} /></span>
            <input bind:value={down} placeholder="None" aria-label="Download limit in MB/s" onblur={limits} onkeydown={key} />
            <span class="unit">MB/s</span>
          </label>
          <label class="num">
            <span class="ar u"><Icon name="arrow-up-long" size={15} /></span>
            <input bind:value={up} placeholder="None" aria-label="Upload limit in MB/s" onblur={limits} onkeydown={key} />
            <span class="unit">MB/s</span>
          </label>
        </Row>
        <Row label="Monthly data cap" hint="For capped or metered internet: pauses torrents before you go over">
          <span class:dim={!S("cap-on")}><Amount k="cap-value" u="cap-unit" units={["GB", "TB"]} label="Data cap" /></span>
          <Sw k="cap-on" label="Monthly data cap" />
        </Row>
      </Sec>

      <Sec icon="monitor" title="App">
        <Row label="Keep downloading when the window is closed" hint="Membrane stays in the tray. Quit from the tray icon.">
          <Sw k="close-to-tray" label="Keep downloading when the window is closed" />
        </Row>
        <Row label="Open at login" hint="Starts quietly in the tray"><Sw k="open-at-login" label="Open at login" /></Row>
        <Row label="Theme" hint="Applies at once. Follow system switches with your desktop.">
          <ThemePicker />
        </Row>
        <Row label="Interface size" hint={resize ? "" : (W("scale-hint") ?? "")}>
          {#snippet note()}
            {#if resize}<span class="restart"><Icon name="refresh" size={14} />Membrane restarts once after Start to apply it</span>{:else}{W("scale-hint") ?? ""}{/if}
          {/snippet}
          <Choice
            label="Interface size"
            current={Number(S("interface-size") ?? 0)}
            options={[{ icon: "monitor", label: "Auto" }, { label: "100%" }, { label: "150%" }, { label: "200%" }, { label: "300%" }]}
            onchange={(i) => put("interface-size", i)}
          />
        </Row>
        <Row label="Check for updates" hint="Once a day Membrane asks GitHub which version is newest. Nothing about you is sent.">
          <Toggle
            on={!!view["UpdateData.check-on"]}
            label="Check for updates"
            onchange={(on) => {
              set("UpdateData.check-on", on);
              call("UpdateData.settings-changed");
            }}
          />
        </Row>
      </Sec>
    </div>
  </div>

  <header class="glass top" use:dragWindow>
    <span class="brand">
      <img class="logo on-light" src={logoDark} alt="" />
      <img class="logo on-dark" src={logoLight} alt="" />
      Membrane
    </span>
    <div class="captions"><CaptionButtons /></div>
  </header>

  <footer class="glass bottom">
    <span class="msg"><Icon name="info" size={16} /><span class="cut">{W("skip-note") ?? ""}</span></span>
    <button class="quietpill" onclick={() => call("WelcomeData.skip")}><Icon name="close" size={16} />Skip</button>
    <PillButton icon="arrow-right-long" label="Start using Membrane" accent onclick={() => call("WelcomeData.start")} />
  </footer>
</section>

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: var(--bar-height) 0 56px; }
  .scroll::-webkit-scrollbar-track { margin: var(--bar-height) 0 56px; }
  .settings .col { max-width: 784px; padding-top: 30px; }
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
  .brand { display: flex; align-items: center; gap: 9px; font-size: 15px; font-weight: 600; }
  .logo { flex: none; width: 23px; height: 20px; }
  :global([data-theme="dark"]) .on-light, :global([data-theme="light"]) .on-dark { display: none; }
  .bottom { bottom: 0; height: 56px; padding: 0 16px 0 22px; border-top: 1px solid var(--line); }
  .msg { display: flex; flex: 1; align-items: center; gap: 9px; min-width: 0; overflow: hidden; color: var(--ink-faint); white-space: nowrap; }
  .msg :global(svg) { flex: none; }
  .msg .cut { overflow: hidden; text-overflow: ellipsis; }
  .quietpill {
    display: inline-flex; flex: none; align-items: center; gap: 7px; height: 34px; padding: 0 13px 0 11px;
    border: 0; border-radius: 17px; background: none; color: var(--ink-dim); font-weight: 400;
  }
  .quietpill:hover { background: var(--field); color: var(--ink); }

  .hero { display: flex; align-items: center; gap: 20px; padding: 6px 0 4px; }
  .hero img { flex: none; width: 76px; height: 76px; filter: drop-shadow(0 6px 14px #00000026); }
  .hero h2 { margin: 0; font-size: 24px; font-weight: 500; letter-spacing: -0.01em; }
  .hero p { margin: 6px 0 0; color: var(--ink-dim); font-size: 13.5px; line-height: 1.5; }

  .imp {
    display: flex; align-items: center; gap: 14px; margin: 26px 0 -4px; padding: 14px 14px 14px 16px;
    border-radius: 12px; box-shadow: inset 0 0 0 1px var(--line); transition: background 0.15s, box-shadow 0.15s;
  }
  .imp.on {
    background: color-mix(in srgb, var(--row-icon-selected) 55%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--accent) 35%, transparent);
  }
  .imp .tl { display: grid; flex: none; place-items: center; width: 40px; height: 40px; border-radius: 11px; background: var(--row-icon-selected); color: var(--accent); }
  .imp .t { flex: 1; min-width: 0; }
  .imp .t b { display: block; font-size: 14px; font-weight: 500; }
  .imp .t small { display: block; margin-top: 3px; color: var(--ink-dim); font-size: 12.5px; line-height: 1.45; }
  .imp .t small.go { color: var(--accent); }
  .imp .t small :global(svg) { display: inline; margin-right: 3px; vertical-align: -2px; }

  .folderbox { display: inline-flex; align-items: center; gap: 8px; max-width: 300px; height: 32px; padding: 0 12px 0 10px; border-radius: 8px; background: var(--field); font-weight: 400; }
  .folderbox span:last-child { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fav { display: flex; color: var(--fav); }

  .num { display: inline-flex; align-items: center; height: 32px; overflow: hidden; border: 1px solid var(--line); border-radius: 8px; background: var(--surface); }
  .num:focus-within { border-color: var(--accent); }
  .num .ar { display: grid; flex: none; place-items: center; width: 30px; height: 100%; }
  .num .ar.d { color: var(--bar-down); }
  .num .ar.u { color: var(--up); }
  .num input { width: 58px; height: 100%; padding: 0 6px 0 0; border: 0; outline: 0; background: none; color: var(--ink); font: inherit; font-weight: 400; text-align: right; }
  .num input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .num .unit { display: grid; place-items: center; height: 100%; padding: 0 10px; border-left: 1px solid var(--line); background: var(--field); color: var(--ink-faint); font-size: 12.5px; }
  .dim { opacity: 0.5; }
  .restart { display: inline-flex; align-items: center; gap: 6px; color: var(--accent); }
</style>
