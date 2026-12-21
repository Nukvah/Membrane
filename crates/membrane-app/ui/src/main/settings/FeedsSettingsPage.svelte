<!-- Settings › Feeds, DESIGN MOCKUP: whether feeds are checked at all, how often by default,
     how much of each feed is kept, and the guards on what rules may add. -->
<script lang="ts">
  import { Icon } from "../../lib/controls";
  import { S, put } from "./settings";
  import Sec from "./Sec.svelte";
  import Row from "./Row.svelte";
  import Choice from "./Choice.svelte";
  import Sw from "./Sw.svelte";
  import Num from "./Num.svelte";
</script>

<div class="col">
  <Sec icon="rss" title="Feeds" hint="5 feeds, 3 rules">
    {#snippet right()}<Sw k="feeds-on" label="Check feeds" />{/snippet}
    <Row label="Check every" hint="For feeds left on Default; a feed that asks for less often gets its way">
      <Choice label="Check every" current={Number(S("feeds-every") ?? 1)} options={[{ label: "15 min" }, { label: "30 min" }, { label: "1 h" }, { label: "3 h" }]} onchange={(i) => put("feeds-every", i)} />
    </Row>
    <Row label="Keep items" hint="Per feed; older ones are forgotten, rules still remember what they added">
      <Choice label="Keep items" current={Number(S("feeds-keep") ?? 1)} options={[{ label: "100" }, { label: "200" }, { label: "500" }]} onchange={(i) => put("feeds-keep", i)} />
    </Row>
    <Row label="Check while the data cap is reached" hint="Off: checks wait until next month too"><Sw k="feeds-capped" label="Check while the data cap is reached" /></Row>
  </Sec>

  <Sec icon="funnel" title="Rule downloads" hint="what rules may add on their own">
    <Row label="At most per check" hint="A rule that matches more stops and asks; guards against a rule that is too wide">
      <Num k="feeds-max" label="At most per check" width={124} suffix="torrents" />
    </Row>
    <Row label="When the data cap is reached" hint={Number(S("feeds-cap-then") ?? 0) ? "Matches wait in Feeds, marked, until next month" : "Added paused; they start when the month turns"}>
      <Choice label="When the data cap is reached" current={Number(S("feeds-cap-then") ?? 0)} options={[{ icon: "pause", label: "Add paused" }, { icon: "clock", label: "Wait" }]} onchange={(i) => put("feeds-cap-then", i)} />
    </Row>
    <Row label="Notify when a rule adds a torrent"><Sw k="feeds-notify" label="Notify when a rule adds a torrent" /></Row>
    <Row label="Skip torrents already in the list" hint="Same info hash, also across feeds"><Sw k="feeds-dedupe" label="Skip torrents already in the list" /></Row>
  </Sec>

  <div class="gnote"><Icon name="info" size={15} />A check that finds nothing new costs about 1 KB: Membrane asks the site whether the feed changed since last time. With no feeds, nothing runs at all.</div>
  <div class="foot"><Icon name="check" size={14} />Changes apply right away</div>
</div>
