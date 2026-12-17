<!-- Settings › Remote: how Membrane runs (standalone, linked with other Membranes, or a web
     interface), then what the chosen way needs. -->
<script lang="ts">
  import { call } from "../../view.svelte";
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import { S, put, type, commit } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Sw from "./Sw.svelte";
  import Num from "./Num.svelte";

  type Computer = { name: string; note: string };
  const mode = $derived(Number(S("remote-mode") ?? 0));
  const controllers = $derived((S("controllers") ?? []) as Computer[]);
  const remotes = $derived((S("remotes") ?? []) as Computer[]);
  const code = $derived(String(S("pairing-code") ?? ""));

  const modes: [IconName, string, string, string][] = [
    ["monitor", "Standalone", "Membrane runs only on this computer", "Default"],
    ["link", "Linked", "Pair with Membrane on another computer: control it from here, or let it control this one", ""],
    ["globe", "Web interface", "Serve a page any browser on your network can open, for a phone or a computer without Membrane", ""],
  ];

  let name = $state("");
  let pairAddress = $state("");
  let pairCode = $state("");
  let password = $state("");
  $effect.pre(() => {
    name = String(S("computer-name") ?? "");
  });
  $effect.pre(() => {
    pairAddress = String(S("pair-address") ?? "");
  });
  $effect.pre(() => {
    pairCode = String(S("pair-code") ?? "");
  });

  function copy(text: string) {
    navigator.clipboard?.writeText(text);
  }
  function pair() {
    if (pairAddress && pairCode && !S("pair-busy")) call("SettingsData.pair-remote");
  }
  function savePassword() {
    if (password) call("SettingsData.set-web-password", password);
    password = "";
  }
  const chip = (state: number) => (state === 0 ? "ok" : state === 2 ? "bad" : "idle");
</script>

<div class="col">
  <Sec icon="link" title="How Membrane runs" hint="use Membrane on another computer from here, or from a browser" groups={[9]}>
    <div class="modes" role="radiogroup" aria-label="How Membrane runs">
      {#each modes as [icon, title, hint, badge], i}
        <button class="mode" class:on={mode === i} role="radio" aria-checked={mode === i} onclick={() => put("remote-mode", i)}>
          <span class="radio"></span>
          <span class="mt"><Icon name={icon} size={17} /></span>
          <span class="t"><b>{title}</b><small>{hint}</small></span>
          {#if badge}<span class="badge">{badge}</span>{/if}
        </button>
      {/each}
    </div>
  </Sec>

  {#if mode === 1}
    <Sec icon="monitor" title="This computer" hint="each pairing is approved once, here" groups={[10]}>
      <Row label="Name of this computer" hint="How other Membranes see it">
        <label class="field" style:width="200px">
          <Icon name="monitor" size={15} />
          <input
            bind:value={name}
            placeholder={S("system-name") ?? ""}
            aria-label="Name of this computer"
            oninput={() => type("computer-name", name)}
            onblur={commit}
            onkeydown={(e) => e.key === "Enter" && commit()}
          />
        </label>
      </Row>
      <Row label="Let other Membranes control this one" hint="Only the ones paired with a code shown here">
        <Sw k="allow-control" label="Let other Membranes control this one" />
      </Row>
      {#if S("allow-control")}
        <Row label="Address" hint={S("link-note") || "Type it into Pair on the other computer"}>
          <span class="chip {chip(Number(S('link-state') ?? 1))}">
            <Icon name={Number(S("link-state")) === 0 ? "check" : Number(S("link-state")) === 2 ? "alert" : "dash"} size={13} />{S("link-state-label") ?? ""}
          </span>
          {#if S("link-address")}
            <span class="addr"><Icon name="link" size={15} />{S("link-address")}</span>
            <button class="ibtn" title="Copy" aria-label="Copy the address" onclick={() => copy(S("link-address"))}><Icon name="copy" size={15} /></button>
          {/if}
        </Row>
        <Row label="Port" hint="1024 to 65535"><Num k="link-port" label="Linked port" width={72} /></Row>
        {#if code}
          <Row label="Pairing code" hint={S("pairing-note") || "Type it on the other computer"}>
            <span class="code">{code}</span>
            <button class="btn" onclick={() => call("SettingsData.cancel-pairing")}><Icon name="close" size={15} />Cancel</button>
          </Row>
        {:else}
          <Row label="Pair another Membrane" hint="Shows a code to type on the other computer">
            <button class="btn" disabled={Number(S("link-state")) !== 0} onclick={() => call("SettingsData.show-pairing-code")}>
              <Icon name="shield" size={15} />Show pairing code
            </button>
          </Row>
        {/if}
        <div class="sub">{controllers.length ? "Paired to control this one" : "None paired to control this one yet"}</div>
        {#each controllers as c, i}
          <div class="peer">
            <span class="tile"><Icon name="monitor" size={16} /></span>
            <div class="t"><b>{c.name}</b><small>{c.note}</small></div>
            <button class="btn del" onclick={() => call("SettingsData.forget-controller", i)}><Icon name="trash" size={15} />Remove</button>
          </div>
        {/each}
      {/if}
    </Sec>

    <Sec icon="people" title="Membranes you control" hint="pick one in the sidebar to see its torrents and pause, resume, remove or add" groups={[10]}>
      {#each remotes as m, i}
        <div class="peer">
          <span class="tile"><Icon name="monitor" size={16} /></span>
          <div class="t"><b>{m.name}</b><small>{m.note}</small></div>
          <button class="btn" onclick={() => call("pick-computer", i)}><Icon name="arrow-right-long" size={15} />Open</button>
          <button class="btn del" onclick={() => call("SettingsData.forget-remote", i)}><Icon name="trash" size={15} />Remove</button>
        </div>
      {/each}
      <Row
        label="Pair with another Membrane"
        hint={S("pair-note") || "On the other computer, turn on Let other Membranes control this one and show a code"}
      >
        <label class="field" style:width="170px">
          <Icon name="link" size={15} />
          <input bind:value={pairAddress} placeholder="192.168.1.20:8081" aria-label="Address" oninput={() => type("pair-address", pairAddress)} />
        </label>
        <label class="field" style:width="96px">
          <Icon name="shield" size={15} />
          <input
            bind:value={pairCode}
            placeholder="Code"
            aria-label="Code"
            oninput={() => type("pair-code", pairCode)}
            onkeydown={(e) => e.key === "Enter" && pair()}
          />
        </label>
        <button class="btn acc" disabled={!!S("pair-busy") || !pairAddress || !pairCode} onclick={pair}>
          <Icon name="link" size={15} />{S("pair-busy") ? "Pairing…" : "Pair"}
        </button>
      </Row>
    </Sec>
  {:else if mode === 2}
    <Sec icon="globe" title="Web interface" hint="Membrane keeps running here; the page shows the list and controls it" groups={[10]}>
      <Row label="Address" hint={S("web-note") || "Open it on a phone or another computer on this network"}>
        <span class="chip {chip(Number(S('web-state') ?? 1))}">
          <Icon name={Number(S("web-state")) === 0 ? "check" : Number(S("web-state")) === 2 ? "alert" : "dash"} size={13} />{S("web-state-label") ?? ""}
        </span>
        {#if S("web-address")}
          <span class="addr"><Icon name="globe" size={15} />{S("web-address")}</span>
          <button class="ibtn" title="Copy" aria-label="Copy the address" onclick={() => copy(S("web-address"))}><Icon name="copy" size={15} /></button>
          {#if Number(S("web-state")) === 0}
            <button class="ibtn" title="Open in browser" aria-label="Open in browser" onclick={() => call("SettingsData.open-web")}><Icon name="open" size={15} /></button>
          {/if}
        {/if}
      </Row>
      <Row label="Port" hint="1024 to 65535"><Num k="web-port" label="Web interface port" width={72} /></Row>
      <Row
        label="Password"
        hint={S("web-has-password") ? "Asked when the page opens. Type a new one to change it." : "Asked when the page opens. Needed to turn the page on."}
      >
        <label class="field" style:width="190px">
          <Icon name="lock" size={15} />
          <input
            type="password"
            bind:value={password}
            placeholder={S("web-has-password") ? "••••••••  (set)" : "Set a password"}
            aria-label="Password"
            onkeydown={(e) => e.key === "Enter" && savePassword()}
          />
        </label>
        <button class="btn" disabled={!password} onclick={savePassword}>
          <Icon name="edit" size={15} />{S("web-has-password") ? "Change" : "Set"}
        </button>
      </Row>
      <Row label="Only from this network" hint="Refuse browsers from the internet"><Sw k="local-only" label="Only from this network" /></Row>
      <div class="gnote"><Icon name="info" size={15} />The page travels unencrypted, like most home devices' pages: use it on a network you trust.</div>
    </Sec>
  {/if}

  <div class="foot"><Icon name="check" size={14} />Changes apply right away</div>
</div>

<style>
  .modes { margin: 12px 0 4px; padding: 4px; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .mode { display: flex; align-items: center; gap: 12px; width: 100%; padding: 10px 12px; border: 0; border-radius: 7px; background: none; color: var(--ink); text-align: left; }
  .mode:hover { background: var(--surface-soft); }
  .mode.on { background: color-mix(in srgb, var(--row-icon-selected) 60%, transparent); }
  .mt { display: grid; flex: none; place-items: center; width: 34px; height: 34px; border-radius: 9px; background: var(--field); color: var(--ink-dim); }
  .mode.on .mt { background: var(--row-icon-selected); color: var(--accent); }
  .mode .t { display: flex; flex: 1; flex-direction: column; gap: 2px; }
  .mode .t b { font-size: 13.5px; font-weight: 500; }
  .mode.on .t b { color: var(--accent); }
  .mode .t small { color: var(--ink-dim); font-size: 12.5px; }
  .badge { padding: 3px 8px; border-radius: 10px; background: var(--field); color: var(--ink-faint); font-size: 11.5px; }
  .code { display: inline-flex; align-items: center; height: 40px; padding: 0 16px; border-radius: 9px; background: var(--row-icon-selected); color: var(--ink); font: 400 21px var(--mono); letter-spacing: 3px; }
  .sub { padding: 14px 0 4px; color: var(--ink-dim); font-size: 13px; }
  .peer { display: flex; align-items: center; gap: 12px; min-height: 52px; padding: 8px 0; border-bottom: 1px solid var(--line-soft); }
  .peer .t { display: flex; flex: 1; flex-direction: column; gap: 2px; min-width: 0; }
  .peer .t b { font-weight: 500; }
  .peer .t small { color: var(--ink-dim); font-size: 12.5px; }
</style>
