<!-- Settings › Feeds: whether feeds are read at all, how often by default, how much of each
     feed is kept, and the guards on what rules may add on their own. -->
<script lang="ts">
  import { view, call } from "../../view.svelte";
  import { Icon, NumberBox, Toggle } from "../../lib/controls";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import { showView } from "./settings";

  type FeedSettings = {
    on: boolean; every_min: number; keep: number; check_when_capped: boolean; max_per_check: number;
    wait_when_capped: boolean; notify: boolean; feeds: number; rules: number;
  };
  const s = $derived((view["FeedsData.settings"] ?? {}) as FeedSettings);

  const EVERY = [15, 30, 60, 180];
  const KEEP = [50, 200, 500];

  function put(k: keyof FeedSettings, v: unknown) {
    call("FeedsData.settings-set", { ...$state.snapshot(s), [k]: v });
  }
  let max = $state("");
  $effect.pre(() => {
    max = String(s.max_per_check ?? 10);
  });
  const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? "" : "s"}`;
</script>

<div class="col">
  <Sec icon="rss" title="Feeds" hint={s.feeds ? `${plural(s.feeds, "feed")}, ${plural(s.rules, "rule")}` : "none yet"} groups={[13]}>
    {#snippet right()}<Toggle on={!!s.on} label="Check feeds" onchange={(on) => put("on", on)} />{/snippet}
    <Row label="Check every" hint="For feeds left on Default; a feed that asks for less often gets its way">
      <Choice label="Check every" current={EVERY.indexOf(s.every_min)} options={EVERY.map((m) => ({ label: m % 60 ? `${m} min` : `${m / 60} h` }))} onchange={(i) => put("every_min", EVERY[i])} />
    </Row>
    <Row label="Keep items" hint="Per feed; older ones are forgotten, rules still remember what they added">
      <Choice label="Keep items" current={KEEP.indexOf(s.keep)} options={KEEP.map((k) => ({ label: String(k) }))} onchange={(i) => put("keep", KEEP[i])} />
    </Row>
    <Row label="Check while the data cap is reached" hint="Off: checks wait until next month too">
      <Toggle on={!!s.check_when_capped} label="Check while the data cap is reached" onchange={(on) => put("check_when_capped", on)} />
    </Row>
  </Sec>

  <Sec icon="funnel" title="Rule downloads" hint="what rules may add on their own" groups={[13]}>
    <Row label="At most per check" hint="A rule that matches more adds none and says so; guards against a rule that is too wide">
      <NumberBox label="At most per check" bind:value={max} width={124} suffix="torrents"
        ondone={() => { const n = parseInt(max, 10); if (n > 0 && n !== s.max_per_check) put("max_per_check", n); else max = String(s.max_per_check); }} />
    </Row>
    <Row label="When the data cap is reached" hint={s.wait_when_capped ? "Matches wait in Feeds, marked, until next month" : "Added paused; start them when you like"}>
      <Choice label="When the data cap is reached" current={s.wait_when_capped ? 1 : 0} options={[{ icon: "pause", label: "Add paused" }, { icon: "clock", label: "Wait" }]} onchange={(i) => put("wait_when_capped", i === 1)} />
    </Row>
    <Row label="Notify when a rule adds a torrent">
      <Toggle on={!!s.notify} label="Notify when a rule adds a torrent" onchange={(on) => put("notify", on)} />
    </Row>
  </Sec>

  <div class="gnote"><Icon name="info" size={15} />A check that finds nothing new costs about 1 KB: Membrane asks the site whether the feed changed since last time. With no feeds, nothing runs at all.</div>
  <div class="foot">
    <Icon name="check" size={14} />Changes apply right away ·
    <button class="lnk" onclick={() => showView(4)}><Icon name="rss" size={14} />Open Feeds</button>
  </div>
</div>
