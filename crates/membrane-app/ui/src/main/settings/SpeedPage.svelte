<!-- Settings › Speed & data: the monthly data cap with this month's use, the speed limits for
     all torrents, scheduled limits and connections. -->
<script lang="ts">
  import { call } from "../../view.svelte";
  import { Icon, LimitSlider } from "../../lib/controls";
  import { S, put, commit, type, showView } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import Sw from "./Sw.svelte";
  import Amount from "./Amount.svelte";
  import Num from "./Num.svelte";

  const capOn = $derived(!!S("cap-on"));
  const capState = $derived(Number(S("cap-state") ?? 0));
  const action = $derived(Number(S("cap-action") ?? 0));
  const pct = (x: unknown) => `${Math.min(1, Math.max(0, Number(x ?? 0))) * 100}%`;
  const dayNames = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
  const schedDays = $derived((S("sched-days") ?? []) as boolean[]);

  function toggleDay(i: number) {
    call("SettingsData.toggle-day", i);
  }
  function reset(k: string, def: number) {
    type(k, String(def));
    commit();
  }
</script>

<div class="col">
  <Sec icon="chart" title="Monthly data cap" hint="for internet plans with a monthly limit" groups={[0]}>
    {#snippet right()}<Sw k="cap-on" label="Monthly data cap" />{/snippet}
    {#if capOn}
      {#if capState === 2}
        <div class="banner">
          <Icon name="alert" size={18} />
          <div class="t">
            <b>{["The cap is reached, so every torrent is paused", "The cap is reached, so everything is slowed to 1 MB/s", "The cap is reached"][action]}</b>
            <small>{S("cap-resets") ?? ""} · {action === 2 ? "raise the cap below to stop seeing this" : "raise the cap below, or carry on for the rest of the month"}</small>
          </div>
          {#if action !== 2}
            <button class="btn" onclick={() => call("SettingsData.cap-carry-on")}><Icon name="play" size={14} />Resume anyway</button>
          {/if}
        </div>
      {:else if capState === 3}
        <div class="banner calm">
          <Icon name="info" size={18} />
          <div class="t">
            <b>The cap is reached, and Membrane carries on until the 1st</b>
            <small>{S("cap-resets") ?? ""} · you chose Resume anyway</small>
          </div>
        </div>
      {/if}
      <div class="capsum">
        <div class="l1">
          <span class="big">{S("cap-used") ?? ""}</span>
          <span class="of">{String(S("cap-of") ?? "").replace(/ used$/, "")} this month</span>
          <span class="r">
            {S("cap-resets") ?? ""} ·
            <button class="lnk" onclick={() => showView(3)}><Icon name="chart" size={14} />Statistics</button>
          </span>
        </div>
        <div class="capbar">
          <i class="dn" style:width={pct(S("cap-down-share"))}></i>
          <i class="upp" style:width={pct(S("cap-up-share"))}></i>
          {#if Number(S("cap-pace") ?? 0) > 0}<i class="pace" style:width={pct(S("cap-pace"))}></i>{/if}
        </div>
        <div class="note">
          <span><i class="sw dn"></i>{S("cap-down-label") ?? ""}</span>
          <span><i class="sw upp"></i>{S("cap-up-label") ?? ""}</span>
          {#if Number(S("cap-pace") ?? 0) > 0}<span><i class="sw pace"></i>{S("cap-pace-label") ?? ""}</span>{/if}
        </div>
      </div>
      <Row label="Cap" hint="Counted from the 1st of each month">
        <Amount k="cap-value" u="cap-unit" units={["GB", "TB"]} label="Data cap" />
      </Row>
      <Row
        label="When the cap is reached"
        hint={["Every torrent pauses until the 1st", "Everything goes on at 1 MB/s in total", "Membrane tells you and carries on"][action]}
      >
        <Choice
          label="When the cap is reached"
          current={action}
          options={[
            { icon: "pause", label: "Pause all" },
            { icon: "arrow-down-long", label: "Slow to 1 MB/s" },
            { icon: "alert", label: "Only tell me" },
          ]}
          onchange={(i) => put("cap-action", i)}
        />
      </Row>
      <Row label="Count uploads" hint="Most plans count both directions"><Sw k="cap-count-up" label="Count uploads" /></Row>
    {:else}
      <Row label="No cap" hint="Membrane still counts what moves; Statistics shows it month by month">
        <button class="lnk" onclick={() => showView(3)}><Icon name="chart" size={14} />Statistics</button>
      </Row>
    {/if}
  </Sec>

  <Sec icon="bolt" title="Speed limits" hint="for all torrents together; one torrent can have its own in Torrent settings" groups={[1, 2]}>
    {@render limit(0)}
    {@render limit(1)}
    {#if S("limits-note")}<div class="gnote"><Icon name="info" size={15} />{S("limits-note")}</div>{/if}
  </Sec>

  <Sec
    icon="clock"
    title="Scheduled limits"
    hint="other limits during these hours, for example while you work"
    groups={[3]}
    off={!S("sched-on")}
  >
    {#snippet right()}<Sw k="sched-on" label="Scheduled limits" />{/snippet}
    <Row label="Hours" hint="Outside them the limits above apply">
      <Num k="sched-from" label="From" width={64} />
      <span class="to">to</span>
      <Num k="sched-to" label="To" width={64} />
    </Row>
    <Row label="Days">
      <div class="days">
        {#each "MTWTFSS".split("") as l, i}
          <button class:on={schedDays[i]} aria-pressed={!!schedDays[i]} aria-label={dayNames[i]} title={dayNames[i]} onclick={() => toggleDay(i)}>{l}</button>
        {/each}
      </div>
    </Row>
    <Row label="Limits during these hours" hint="Download and upload">
      <span class="d2"><Icon name="arrow-down-long" size={15} /></span>
      <Amount k="sched-down" u="sched-down-unit" units={["KB/s", "MB/s"]} label="Scheduled download limit" />
      <span class="u2 gap"><Icon name="arrow-up-long" size={15} /></span>
      <Amount k="sched-up" u="sched-up-unit" units={["KB/s", "MB/s"]} label="Scheduled upload limit" />
    </Row>
  </Sec>

  <Sec icon="people" title="Connections" hint="how many peers Membrane talks to" groups={[4]}>
    {@render conn("per-torrent", "Peers per torrent", "Default 100", 100)}
    {@render conn("total", "Total connections", "Shared by all torrents · default 500", 500)}
    {@render conn("active", "Active downloads", "Others wait in the queue · 0 runs all · default 3", 3)}
  </Sec>

  <div class="foot"><Icon name="check" size={14} />Changes apply right away</div>
</div>

{#snippet limit(which: number)}
  {@const p = which === 0 ? "down" : "up"}
  {@const on = !!S(p + "-on")}
  <Row label={which === 0 ? "Download limit" : "Upload limit"}>
    {#snippet lead()}
      <span class="lead" class:d2={which === 0} class:u2={which === 1}>
        <Icon name={which === 0 ? "arrow-down-long" : "arrow-up-long"} size={16} />
      </span>
    {/snippet}
    {#snippet note()}
      now <span class={which === 0 ? "d2" : "u2"}>{S(p + "-now") ?? ""}</span>{on ? "" : " · no limit"}
    {/snippet}
    <div class="c" class:dim={!on}>
      <div class="slide">
        <LimitSlider
          pos={Number(S(p + "-pos") ?? 0)}
          tint={which === 0 ? "var(--bar-down)" : "var(--bar-done)"}
          label={which === 0 ? "Download limit" : "Upload limit"}
          onmove={(pos) => call("SettingsData.slider-moved", which, pos)}
        />
      </div>
      <Amount k={p + "-value"} u={p + "-unit"} units={["KB/s", "MB/s"]} label={which === 0 ? "Download limit" : "Upload limit"} />
    </div>
    {#snippet tail()}<Sw k={p + "-on"} label={which === 0 ? "Download limit" : "Upload limit"} />{/snippet}
  </Row>
{/snippet}

{#snippet conn(k: string, label: string, hint: string, def: number)}
  <Row {label} {hint}>
    {#if String(S(k) ?? "") !== String(def)}
      <button class="quiet" title="Back to the default, {def}" onclick={() => reset(k, def)}><Icon name="undo" size={14} />Reset to {def}</button>
    {/if}
    <Num {k} {label} width={72} />
  </Row>
{/snippet}

<style>
  .capsum { padding: 14px 0 4px; }
  .l1 { display: flex; align-items: baseline; gap: 10px; }
  .big { font-size: 26px; font-weight: 300; line-height: 1; letter-spacing: -0.3px; }
  .of { color: var(--ink-dim); }
  .r { display: flex; align-items: center; gap: 6px; margin-left: auto; color: var(--ink-faint); font-size: 12.5px; }
  .capbar { display: flex; height: 6px; margin-top: 11px; overflow: hidden; border-radius: 3px; background: var(--bar-track); }
  .capbar i { flex: none; height: 100%; }
  .dn { background: var(--bar-down); }
  .upp { background: var(--bar-done); }
  .pace { background: repeating-linear-gradient(-45deg, color-mix(in srgb, var(--ink-faint) 38%, transparent) 0 2px, transparent 2px 5px); }
  .note { display: flex; align-items: center; gap: 16px; margin-top: 8px; color: var(--ink-faint); font-size: 12px; }
  .sw { display: inline-block; width: 9px; height: 9px; margin-right: 6px; border-radius: 2px; vertical-align: -1px; }
  .sw.pace { background: repeating-linear-gradient(-45deg, var(--ink-faint) 0 1.5px, transparent 1.5px 3.5px); }
  .slide { width: 220px; }
  .gap { margin-left: 6px; }
  /* The "now" speed after a limit's name; not the icon tile, which shares the colour class. */
  .d2:not(.lead), .u2:not(.lead) { display: inline-flex; }
</style>
