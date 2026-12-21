<!-- Feeds (RSS / Atom), DESIGN MOCKUP: a page in the main area like Statistics, opened from
     the sidebar. A glass top bar with Items and Rules, Search and Add feed (New rule on Rules).
     Items: a rail of feeds on the left, the items of the picked feed (or all) on the right,
     by day. Rules: the rules on the left, the picked rule's editor and a live preview. -->
<script lang="ts">
  import "../settings/settings.css";
  import { view } from "../../view.svelte";
  import { CaptionButtons, Icon, Menu, NumberBox, PillButton, Toggle, dragWindow } from "../../lib/controls";
  import { FEEDS, ITEMS, RULES, PREVIEW, type Item } from "./mock";
  import AddFeedDialog from "./AddFeedDialog.svelte";

  const tab = $derived(Number(view["FeedsData.tab"] ?? 0));
  const feed = $derived(Number(view["FeedsData.feed"] ?? -1));
  const empty = $derived(!!view["FeedsData.empty"]);
  const menuAt = $derived(view["FeedsData.menu"] as number | undefined);
  const hover = $derived(view["FeedsData.hover"] as number | undefined);
  const show = $derived(Number(view["FeedsData.show"] ?? 0));

  const items = $derived(ITEMS.filter((i) => feed < 0 || i.feed === feed));
  const fresh = FEEDS.reduce((n, f) => n + f.fresh, 0);
  const counts = $derived([items.length, items.filter((i) => i.state === 0).length, items.filter((i) => i.state === 1 || i.state === 2).length, items.filter((i) => i.state === 3).length]);

  const tint = (h: number) => (h === 0 ? "var(--ink-faint)" : `hsl(${h} 62% 46%)`);
  const mono = (n: string) => n.slice(0, 1);

  function why(i: Item): string {
    switch (i.state) {
      case 1: return `Added by ${i.note}`;
      case 2: return "Added";
      case 3: return `Skipped by Moonforge 1080p · ${i.note}`;
      case 5: return `Couldn't add · ${i.note}`;
      default: return "";
    }
  }

  // Highlights the words a rule matched in an item's title.
  function marked(t: string, hits: string[]): { s: string; hit: boolean }[] {
    const re = new RegExp(`(${hits.map((h) => h.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`, "gi");
    return t.split(re).filter(Boolean).map((s) => ({ s, hit: hits.some((h) => h.toLowerCase() === s.toLowerCase()) }));
  }

  let rowEls: HTMLElement[] = $state([]);
  const menuPos = $derived.by(() => {
    if (menuAt === undefined || !rowEls[menuAt]) return undefined;
    const r = rowEls[menuAt].getBoundingClientRect();
    return { x: r.left + 260, y: r.top + 30 };
  });
</script>

<section class="page feeds">
  <div class="body">
    {#if empty}
      <div class="first">
        <div class="ic"><Icon name="rss" size={23} /></div>
        <h2>No feeds yet</h2>
        <p>Add the RSS or Atom feed of a site that posts torrents. Membrane checks it now and then and lists what is new; rules can download matches on their own.</p>
        <div class="acts">
          <PillButton icon="plus" label="Add feed" accent />
        </div>
        <div class="where"><Icon name="info" size={14} />Nothing runs while there are no feeds</div>
      </div>
    {:else if tab === 0}
      <!-- The feeds -->
      <nav class="rail">
        <button class="feed" class:on={feed < 0}>
          <span class="mono all"><Icon name="rss" size={13} weight={2.4} /></span>
          <span class="fn">All feeds</span>
          {#if fresh}<span class="n new">{fresh} new</span>{/if}
        </button>
        <h6>Feeds</h6>
        {#each FEEDS as f, i}
          <button class="feed" class:on={feed === i} class:err={!!f.error}>
            <span class="mono" style:--h={tint(f.hue)}>{mono(f.name)}</span>
            <span class="fn">{f.name}{#if f.error}<small>{f.error}</small>{/if}</span>
            {#if f.error}<span class="n bad"><Icon name="alert" size={14} /></span>
            {:else if f.fresh}<span class="n new">{f.fresh}</span>
            {:else}<span class="n">{f.items}</span>{/if}
          </button>
        {/each}
        <button class="feed add"><span class="pi"><Icon name="plus" size={15} /></span>Add feed</button>
        <span class="grow"></span>
        <div class="next">
          <Icon name="clock" size={14} />
          <span>Next check 16:51</span>
          <button class="rf" title="Check all feeds now"><Icon name="refresh" size={14} /></button>
        </div>
      </nav>

      <!-- The items -->
      <div class="list">
        <div class="strip">
          {#if feed >= 0}
            {@const f = FEEDS[feed]}
            <span class="mono big" style:--h={tint(f.hue)}>{mono(f.name)}</span>
            <div class="fh">
              <b>{f.name}</b>
              <small>{f.url} · {f.every} · {f.checked}</small>
            </div>
            <span class="grow"></span>
            <button class="quiet"><Icon name="refresh" size={14} />Check now</button>
            <button class="quiet"><Icon name="edit" size={14} />Edit</button>
          {:else}
            <span class="seg">
              {#each ["All", "New", "Added", "Skipped"] as s, i}
                <button class:on={show === i}>{s}<small>{counts[i]}</small></button>
              {/each}
            </span>
            <span class="grow"></span>
            <span class="hint"><Icon name="check" size={14} />Checked 16:21 · 4 of 5 feeds OK</span>
          {/if}
        </div>
        {#each items as it, i}
          {#if it.day !== items[i - 1]?.day}
            <div class="label"><Icon name="calendar" size={13} />{it.day}</div>
          {/if}
          {@const f = FEEDS[it.feed]}
          <div class="item s{it.state}" class:hover={hover === i} class:menu={menuAt === i} bind:this={rowEls[i]}>
            <span class="mono" style:--h={tint(f.hue)}>{mono(f.name)}{#if it.state === 0}<i class="dot"></i>{/if}</span>
            <div class="tx">
              <span class="name">{it.title}</span>
              <span class="meta">
                <span>{[feed < 0 ? f.name : "", it.size, it.time].filter(Boolean).join(" · ")}</span>
                {#if why(it)}
                  <span class="tag t{it.state}">
                    <Icon name={it.state === 1 ? "bolt" : it.state === 2 ? "check" : it.state === 3 ? "funnel" : "alert"} size={12} weight={2.2} />{why(it)}
                  </span>
                {/if}
              </span>
            </div>
            <span class="act">
              {#if it.state === 0 || it.state === 4}
                <button class="dl"><Icon name="download" size={14} />Download</button>
              {:else if it.state === 3}
                <button class="dl soft"><Icon name="download" size={14} />Download anyway</button>
              {:else if it.state === 5}
                <button class="dl"><Icon name="refresh" size={14} />Try again</button>
              {:else}
                <button class="lnk"><Icon name="list" size={14} />Show in list</button>
              {/if}
            </span>
          </div>
        {/each}
        <p class="end">Older items are forgotten after 200 per feed. Rules remember what they added.</p>
      </div>
    {:else}
      <!-- The rules -->
      <nav class="rail">
        <h6 class="first-h">Rules</h6>
        {#each RULES as r, i}
          <button class="feed rule" class:on={i === 0} class:paused={!r.on}>
            <span class="fn">{r.name}<small>{r.added} · {r.feeds}</small></span>
            <Toggle on={r.on} label="Rule on" />
          </button>
        {/each}
        <button class="feed add"><span class="pi"><Icon name="plus" size={15} /></span>New rule</button>
        <span class="grow"></span>
        <div class="next"><Icon name="info" size={14} /><span>Rules run on new items as each check comes in</span></div>
      </nav>

      <div class="list settings">
        <div class="col">
          <div class="rhead">
            <span class="mono fun big"><Icon name="funnel" size={17} weight={2.1} /></span>
            <div class="fh"><b>Moonforge 1080p</b><small>12 added since Nov 2 · last at 16:12</small></div>
            <span class="grow"></span>
            <button class="quiet"><Icon name="copy" size={14} />Duplicate</button>
            <button class="ibtn" title="Delete rule"><Icon name="trash" size={15} /></button>
            <Toggle on label="Rule on" />
          </div>

          <section class="sec">
            <h3><span class="hi"><Icon name="funnel" size={16} /></span>Match<span class="h">every field must agree</span></h3>
            <div class="row">
              <div class="t"><b>Name</b></div>
              <div class="c"><label class="field w"><Icon name="edit" size={15} /><input value="Moonforge 1080p" /></label></div>
            </div>
            <div class="row">
              <div class="t"><b>In feeds</b><small>Or All feeds, also ones added later</small></div>
              <div class="c">
                <span class="fchip on"><span class="mono s" style:--h={tint(222)}>M</span>Moonforge Releases<Icon name="close" size={12} weight={2} /></span>
                <button class="quiet"><Icon name="plus" size={14} />Feed</button>
              </div>
            </div>
            <div class="row">
              <div class="t"><b>Must contain</b><small>Every word · <code>a | b</code> either · <code>*</code> any text</small></div>
              <div class="c"><label class="field w focus"><Icon name="check" size={15} /><input value="moonforge 1080p" /></label></div>
            </div>
            <div class="row">
              <div class="t"><b>Must not contain</b><small>Any one of these skips the item</small></div>
              <div class="c"><label class="field w"><Icon name="close" size={15} /><input value="720p | 2160p | cam" /></label></div>
            </div>
            <div class="row">
              <div class="t"><b>Size</b><small>Empty for any</small></div>
              <div class="c">
                <NumberBox label="At least" value="" placeholder="–" suffix="GB" width={92} />
                <span class="to">to</span>
                <NumberBox label="At most" value="4" suffix="GB" width={92} />
              </div>
            </div>
            <div class="row">
              <div class="t"><b>Use regular expressions</b><small>For the two text fields; for experts</small></div>
              <div class="c"><Toggle on={false} label="Use regular expressions" /></div>
            </div>
          </section>

          <section class="sec">
            <h3><span class="hi"><Icon name="list" size={16} /></span>Episodes</h3>
            <div class="row">
              <div class="t"><b>Download each episode once</b><small>Knows S02E06, 2x06 and dates like 2026-12-21; the first release wins</small></div>
              <div class="c"><Toggle on label="Download each episode once" /></div>
            </div>
            <div class="row">
              <div class="t"><b>Starting from</b><small>Older episodes are left alone</small></div>
              <div class="c"><label class="field s"><input value="S02E01" /></label></div>
            </div>
          </section>

          <section class="sec">
            <h3><span class="hi"><Icon name="download" size={16} /></span>Then</h3>
            <div class="row">
              <div class="t"><b>Save to</b><small>A favourite folder, or any other</small></div>
              <div class="c">
                <span class="folderbox"><Icon name="heart" size={15} filled />Shows<small>D:\Media\Shows</small></span>
                <button class="btn">Change…</button>
              </div>
            </div>
            <div class="row">
              <div class="t"><b>Start</b></div>
              <div class="c">
                <span class="choice"><button class="on"><Icon name="play" size={14} />Right away</button><button><Icon name="pause" size={14} />Paused</button></span>
              </div>
            </div>
            <div class="row">
              <div class="t"><b>Notify when it adds something</b></div>
              <div class="c"><Toggle on label="Notify" /></div>
            </div>
          </section>

          <section class="sec">
            <h3><span class="hi"><Icon name="search" size={16} /></span>In the feed now<span class="h">3 of 48 items match · follows what you type</span></h3>
            <div class="prev">
              {#each PREVIEW as p}
                <div class="pv" class:take={p.take}>
                  <span class="pk"><Icon name={p.take ? "check" : "dash"} size={14} weight={2.4} /></span>
                  <span class="pt">{#each marked(p.title, p.hits) as m}{#if m.hit}<mark>{m.s}</mark>{:else}{m.s}{/if}{/each}</span>
                  <span class="pw">{p.why}</span>
                </div>
              {/each}
            </div>
            <div class="gnote"><Icon name="info" size={15} />A new rule only takes items that arrive after it is made. The preview then offers "Download the 3 matches already here".</div>
          </section>
        </div>
      </div>
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <h1>Feeds</h1>
    {#if !empty}
      <div class="pages" role="tablist">
        <button role="tab" class:on={tab === 0}><Icon name="rss" size={15} />Items<small>{fresh} new</small></button>
        <button role="tab" class:on={tab === 1}><Icon name="funnel" size={15} />Rules<small>{RULES.length}</small></button>
      </div>
    {/if}
    <span class="grow"></span>
    {#if !empty}
      <label class="search"><Icon name="search" size={15} /><input placeholder={tab === 0 ? "Search items" : "Search rules"} /></label>
      {#if tab === 0}
        <PillButton icon="plus" label="Add feed" accent />
      {:else}
        <PillButton icon="plus" label="New rule" accent />
      {/if}
    {/if}
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

{#if menuPos}
  <Menu
    at={menuPos}
    width={236}
    items={[
      { label: "Download", icon: "download", strong: true },
      { label: "Download to…", icon: "folder" },
      { label: "Make a rule like this", icon: "funnel", separator: true },
      { label: "Open the item's page", icon: "globe", separator: true },
      { label: "Copy link", icon: "link" },
      { label: "Mark as seen", icon: "check", separator: true },
    ]}
    onpick={() => {}}
    onclose={() => {}}
  />
{/if}

{#if view["FeedsData.add"]}<AddFeedDialog />{/if}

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
  .pages { display: flex; gap: 2px; padding: 3px; border-radius: 999px; background: var(--field); }
  .pages button {
    display: inline-flex; align-items: center; gap: 7px; height: 28px; padding: 0 12px 0 10px;
    border: 0; border-radius: 999px; background: none; color: var(--ink-dim); font-weight: 400; white-space: nowrap;
  }
  .pages button.on { background: var(--pill); color: var(--ink); font-weight: 500; box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000000f; }
  .pages small { color: var(--ink-faint); font-size: 12px; font-weight: 400; }
  .search {
    display: flex; align-items: center; gap: 8px; width: 200px; height: 34px; padding: 0 11px;
    border-radius: 999px; background: var(--pill); color: var(--ink-faint);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .search input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); }
  .search input::placeholder { color: var(--ink-faint); font-weight: 300; }

  /* The rail: the feeds (or rules), like the sidebar's views. */
  .rail {
    display: flex; flex: none; flex-direction: column; width: 248px; padding: 12px 10px;
    border-right: 1px solid var(--line); background: var(--surface); overflow-y: auto;
  }
  .rail h6 { margin: 14px 10px 6px; color: var(--ink-faint); font: 400 12px var(--font); }
  .rail h6.first-h { margin-top: 2px; }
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
  .n.new { padding: 1px 7px; border-radius: 9px; background: var(--row-icon-selected); color: var(--accent); font-weight: 500; }
  .n.bad { display: flex; color: var(--warn); }
  .feed.add { color: var(--accent); margin-top: 4px; }
  .pi { display: grid; place-items: center; width: 22px; }
  .next { display: flex; align-items: center; gap: 7px; padding: 10px 8px 2px; border-top: 1px solid var(--line); color: var(--ink-faint); font-size: 12px; line-height: 1.4; }
  .next span { flex: 1; }
  .rf { display: grid; place-items: center; width: 26px; height: 26px; padding: 0; border: 0; border-radius: 13px; background: none; color: var(--ink-dim); }
  .rf:hover { background: var(--field); }

  /* Feed monogram: the first letter on a soft tint of its colour (no site icons are fetched). */
  .mono {
    position: relative; display: grid; flex: none; place-items: center; width: 24px; height: 24px;
    border-radius: 7px; background: color-mix(in srgb, var(--h) 14%, var(--surface)); color: var(--h);
    font-size: 12.5px; font-weight: 600;
  }
  .mono.all { background: var(--row-icon-selected); color: var(--accent); }
  .mono.fun { background: var(--field); color: var(--ink-dim); }
  .mono.big { width: 34px; height: 34px; border-radius: 9px; font-size: 15px; }
  .mono.s { width: 18px; height: 18px; border-radius: 5px; font-size: 10.5px; }
  .dot { position: absolute; top: -3px; right: -3px; width: 9px; height: 9px; border-radius: 5px; background: var(--accent); box-shadow: 0 0 0 2px var(--surface); }

  .list { flex: 1; min-width: 0; overflow-y: auto; }
  .strip { display: flex; align-items: center; gap: 10px; min-height: 58px; padding: 10px 24px; border-bottom: 1px solid var(--line); }
  .fh { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .fh b { font-size: 14px; font-weight: 500; }
  .fh small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .quiet {
    display: inline-flex; align-items: center; gap: 5px; height: 28px; padding: 0 10px 0 8px; border: 0; border-radius: 14px;
    background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; white-space: nowrap;
  }
  .quiet:hover { background: var(--field); color: var(--ink); }
  .seg { display: inline-flex; height: 30px; padding: 2px; border-radius: 8px; background: var(--field); }
  .seg button { display: inline-flex; align-items: center; gap: 6px; padding: 0 11px; border: 1px solid transparent; border-radius: 6px; background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; }
  .seg button.on { border-color: var(--line); background: var(--surface); color: var(--ink); font-weight: 500; }
  .seg small { color: var(--ink-faint); font-size: 11.5px; font-weight: 400; }
  .hint { display: flex; align-items: center; gap: 6px; color: var(--ink-faint); font-size: 12.5px; }
  .hint :global(svg) { color: var(--up); }
  .label { display: flex; align-items: flex-end; gap: 7px; height: 36px; padding: 0 24px 7px; border-bottom: 1px solid var(--line-soft); color: var(--ink-faint); font-size: 12px; }

  /* An item: the feed's monogram (a blue dot while new), the title, then the feed, size, time
     and what a rule did; on the right its one action. */
  .item { display: flex; align-items: center; gap: 14px; padding: 10px 24px; border-bottom: 1px solid var(--line-soft); }
  .item:hover, .item.hover { background: var(--surface-soft); }
  .item.menu { box-shadow: inset 3px 0 0 var(--accent); background: var(--surface-soft); }
  .tx { display: flex; flex: 1; flex-direction: column; gap: 3px; min-width: 0; }
  .name { overflow: hidden; font-size: 13.5px; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .s0 .name { font-weight: 500; }
  .s3 .name, .s4 .name { color: var(--ink-dim); }
  .s3 .mono, .s4 .mono { opacity: 0.55; }
  .meta { display: flex; align-items: center; gap: 8px; height: 20px; color: var(--ink-faint); font-size: 12px; white-space: nowrap; }
  .tag { display: inline-flex; align-items: center; gap: 4px; height: 20px; padding: 0 8px 0 6px; border-radius: 10px; font-size: 11.5px; }
  .tag.t1 { background: var(--pill-ok); color: var(--up); font-weight: 500; }
  .tag.t2 { background: var(--field); color: var(--ink-dim); }
  .tag.t3 { background: var(--field); color: var(--ink-faint); }
  .tag.t5 { background: var(--pill-error); color: var(--danger); }
  .act { flex: none; display: flex; justify-content: flex-end; width: 150px; }
  .dl {
    display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 12px 0 10px; border: 0; border-radius: 14px;
    background: var(--pill); color: var(--ink); font-size: 12.5px; font-weight: 400;
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000000f;
  }
  .dl :global(svg) { color: var(--accent); }
  .s4 .dl, .dl.soft { opacity: 0; }
  .item:hover .dl, .item.hover .dl { opacity: 1; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .end { margin: 18px 24px 30px; color: var(--ink-faint); font-size: 12px; text-align: center; }

  /* Rules */
  .rule { padding-left: 12px; }
  .rule :global(.switch) { transform: scale(0.85); }
  .settings .col { padding-top: 18px; }
  .rhead { display: flex; align-items: center; gap: 12px; padding-bottom: 6px; }
  .field.w { width: 300px; }
  .field.s { width: 110px; }
  .field.focus { border-color: var(--accent); box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent); }
  code { padding: 0 4px; border-radius: 4px; background: var(--field); font: 400 11.5px "Roboto Mono", monospace; }
  .fchip { display: inline-flex; align-items: center; gap: 7px; height: 30px; padding: 0 9px 0 6px; border-radius: 15px; background: var(--row-icon-selected); font-weight: 400; }
  .fchip > :global(svg) { color: var(--ink-faint); }
  .folderbox { display: inline-flex; align-items: center; gap: 8px; height: 32px; padding: 0 12px 0 10px; border-radius: 8px; background: var(--field); font-weight: 400; }
  .folderbox :global(svg) { color: var(--fav); }
  .folderbox small { color: var(--ink-faint); font-size: 12px; }
  .prev { margin: 10px 0 4px; padding: 4px; border-radius: 10px; box-shadow: inset 0 0 0 1px var(--line); }
  .pv { display: flex; align-items: center; gap: 10px; height: 34px; padding: 0 10px; border-radius: 7px; color: var(--ink-faint); }
  .pv.take { color: var(--ink); }
  .pk { display: grid; place-items: center; width: 20px; height: 20px; border-radius: 10px; background: var(--field); color: var(--ink-faint); }
  .take .pk { background: var(--pill-ok); color: var(--up); }
  .pt { flex: 1; min-width: 0; overflow: hidden; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  mark { padding: 0 2px; border-radius: 3px; background: var(--hit); color: inherit; }
  .pv:not(.take) mark { background: color-mix(in srgb, var(--hit) 45%, transparent); }
  .pw { flex: none; font-size: 12px; }
  .take .pw { color: var(--up); }

  /* No feeds yet */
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
