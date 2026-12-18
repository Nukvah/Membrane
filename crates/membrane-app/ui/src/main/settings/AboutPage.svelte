<!-- Settings › About: the app, its updates (update_view.rs), what it is built with and where
     its files are. -->
<script lang="ts">
  import { view, call, set } from "../../view.svelte";
  import { Icon, Toggle } from "../../lib/controls";
  import appIcon from "../../../../data/icon/app-256.png";
  import { S, shown } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";

  type License = { name: string; license: string; note: string };
  const U = (k: string): any => view["UpdateData." + k];
  const phase = $derived(Number(U("phase") ?? 0));
  // Phases (update_view.rs): 1 ready to download, 2 downloading, 3 ready, 6 ready to install;
  // 0 and 5 nothing new.
  const pending = $derived((phase >= 1 && phase <= 3) || phase === 6);
  const licenses = $derived((S("licenses") ?? []) as License[]);

  function updates(k: string, v: unknown) {
    set("UpdateData." + k, v);
    call("UpdateData.settings-changed");
  }
</script>

<div class="col">
  {#if shown([12])}
    <div class="sec hero">
      <img src={appIcon} alt="" />
      <div class="t">
        <b>Membrane</b>
        <span>Version {S("version") ?? ""}</span>
        <small>A light BitTorrent client for Windows and Debian · MIT or Apache-2.0</small>
      </div>
      <div class="r">
        <button class="btn" onclick={() => call("SettingsData.open-source")}><Icon name="open" size={15} />Source code</button>
        {#if S("has-kofi")}
          <button class="btn kofi" onclick={() => call("SettingsData.open-kofi")}><Icon name="heart" size={15} filled />Support on Ko-fi</button>
        {/if}
      </div>
    </div>
  {/if}

  <Sec icon="refresh" title="Updates" groups={[12]}>
    <div class="upd" class:ready={pending}>
      <span class="ok" class:new={pending}><Icon name={pending ? "download" : "check"} size={16} weight={2.4} /></span>
      <div class="t"><b>{U("status-title") ?? ""}</b><small>{U("status-text") ?? ""}</small></div>
      {#if pending}
        <button class="btn acc" disabled={phase === 2} onclick={() => call("UpdateData.go")}>
          <Icon name="refresh" size={15} />{U("card-button") || "Downloading…"}
        </button>
      {:else}
        <button class="btn" disabled={!!U("checking")} onclick={() => call("UpdateData.check-now")}>
          <Icon name="refresh" size={15} />{U("checking") ? "Checking…" : "Check now"}
        </button>
      {/if}
    </div>
    <Row label="Check for updates" hint="Once a day Membrane asks GitHub which version is newest. Nothing about you or your torrents is sent.">
      <Toggle on={!!U("check-on")} label="Check for updates" onchange={(on) => updates("check-on", on)} />
    </Row>
    {#if Number(U("kind") ?? 0) === 0}
      <Row label="When an update is ready" hint="Signed downloads of about 10 MB">
        <Choice
          label="When an update is ready"
          current={Number(U("when") ?? 0)}
          options={[{ icon: "download", label: "Download, then ask" }, { icon: "close", label: "Install when I quit" }, { icon: "alert", label: "Only tell me" }]}
          onchange={(i) => updates("when", i)}
        />
      </Row>
    {/if}
    {#if Number(U("apt-source") ?? -1) >= 0}
      <Row
        label="Use Membrane's package source"
        hint="Added with the .deb, so updates also arrive with Software updates and apt upgrade. Changing it asks for your password."
      >
        <Toggle on={Number(U("apt-source")) === 1} disabled={!!U("apt-busy")} label="Use Membrane's package source" onchange={(on) => call("UpdateData.set-apt-source", on)} />
      </Row>
    {/if}
    <Row label="Release notes and older versions" hint="github.com/Nukvah/membrane/releases">
      <button class="btn" onclick={() => call("UpdateData.open-page")}><Icon name="open" size={15} />Open</button>
    </Row>
  </Sec>

  <Sec icon="bolt" title="Built with" hint="every library and font that ships with Membrane" groups={[12]}>
    {#each licenses as l}
      <div class="row">
        <div class="t"><b>{l.name}<span class="lic">{l.license}</span></b><small>{l.note}</small></div>
      </div>
    {/each}
    {#if S("licenses-file")}
      <Row label="All third-party licences" hint="Every library and font that ships with Membrane">
        <button class="btn" onclick={() => call("SettingsData.open-licenses")}><Icon name="file" size={15} />View licences</button>
      </Row>
    {/if}
  </Sec>

  <Sec icon="folder" title="Your files" groups={[12]}>
    <Row label="Settings" hint={S("settings-file") ?? ""}>
      <button class="btn" onclick={() => call("SettingsData.open-settings-folder")}><Icon name="folder" size={15} />Open folder</button>
    </Row>
    {#if S("state-folder")}
      <Row label="Torrents, progress and statistics" hint={S("state-folder")}>
        <button class="btn" onclick={() => call("SettingsData.open-state-folder")}><Icon name="folder" size={15} />Open folder</button>
      </Row>
    {/if}
  </Sec>
</div>

<style>
  .hero { display: flex; align-items: center; gap: 18px; padding: 6px 0 4px; }
  .hero img { flex: none; width: 72px; height: 72px; border-radius: 16px; box-shadow: 0 2px 10px #0000001f; }
  .hero .t { display: flex; flex: 1; flex-direction: column; gap: 3px; }
  .hero .t b { font-size: 26px; font-weight: 400; line-height: 1.15; letter-spacing: -0.3px; }
  .hero .t span { color: var(--ink-dim); }
  .hero .t small { color: var(--ink-faint); font-size: 12.5px; }
  .hero .r { display: flex; flex-direction: column; align-items: stretch; gap: 8px; }
  .upd { display: flex; align-items: center; gap: 14px; min-height: 64px; margin: 12px 0 4px; padding: 12px 14px; border-radius: 10px; background: var(--field); }
  .upd.ready { background: var(--row-icon-selected); }
  .ok { display: grid; flex: none; place-items: center; width: 32px; height: 32px; border-radius: 16px; background: var(--up); color: #fff; }
  .ok.new { background: var(--accent); }
  .upd .t { display: flex; flex: 1; flex-direction: column; gap: 2px; }
  .upd .t b { font-size: 13.5px; font-weight: 500; }
  .upd .t small { color: var(--ink-dim); font-size: 12.5px; }
  .lic { margin-left: 8px; padding: 2px 8px; border-radius: 9px; background: var(--field); color: var(--ink-faint); font-size: 12px; font-weight: 400; }
</style>
