<!-- Feeds (RSS / Atom), docs/design/feeds: a page in the main area like Statistics, opened from
     the sidebar. A glass top bar with Items and Rules, a search, and Add feed (New rule on
     Rules). Items: the feeds on the left, the items of the picked feed (or all) on the right,
     by day. Rules: the rules on the left, the picked rule's editor and a live preview. -->
<script lang="ts">
  import "../settings/settings.css";
  import { view, call, set } from "../../view.svelte";
  import { CaptionButtons, Icon, Menu, PillButton, Toggle, dragWindow, type MenuItem } from "../../lib/controls";
  import FeedDialog from "./FeedDialog.svelte";
  import RuleEditor from "./RuleEditor.svelte";
  import { tint, type Feed, type Item, type RuleRow } from "./feeds";

  const feeds = $derived((view["FeedsData.feeds"] ?? []) as Feed[]);
  const allItems = $derived((view["FeedsData.items"] ?? []) as Item[]);
  const rules = $derived((view["FeedsData.rules"] ?? []) as RuleRow[]);
  const status = $derived((view["FeedsData.status"] ?? {}) as { next?: string; checked?: string; allOk?: boolean });
  const tab = $derived(Number(view["FeedsData.tab"] ?? 0));
  const feedId = $derived(Number(view["FeedsData.feed"] ?? -1));
  const show = $derived(Number(view["FeedsData.show"] ?? 0));
  const ruleId = $derived(Number(view["FeedsData.rule"] ?? 0));
  const fresh = $derived(Number(view["FeedsData.fresh"] ?? 0));

  const feed = $derived(feeds.find((f) => f.id === feedId));
  const byId = $derived(new Map(feeds.map((f) => [f.id, f])));

  let query = $state("");
  const q = $derived(query.trim().toLowerCase());
  const inFeed = $derived(allItems.filter((i) => !feed || i.feed === feed.id));
  const shows = [
    (_: Item) => true,
    (i: Item) => i.state === 0,
    (i: Item) => i.state === 1 || i.state === 2,
    (i: Item) => i.state === 3,
  ];
  const counts = $derived(shows.map((f) => inFeed.filter(f).length));
  const items = $derived(inFeed.filter(shows[show] ?? shows[0]).filter((i) => !q || i.title.toLowerCase().includes(q)));
  const shownRules = $derived(rules.filter((r) => !q || r.name.toLowerCase().includes(q)));

  function put(key: string, v: unknown) {
    set("FeedsData." + key, v);
    call("FeedsData.changed");
  }
  const mono = (n: string) => (n.trim()[0] ?? "?").toUpperCase();

  // The Add feed / Edit feed card.
  let dialog: { edit?: Feed } | null = $state(null);

  // The right-click menu of an item.
  type ItemMenu = { at: { x: number; y: number }; it: Item };
  let menu = $state<ItemMenu | null>(null);
  const menuItems = $derived.by((): MenuItem[] => {
    const m = menu as ItemMenu | null;
    return m
      ? [
          { label: "Download", icon: "download", strong: true },
          { label: "Download to…", icon: "folder" },
          { label: "Make a rule like this", icon: "funnel", separator: true },
          { label: "Open the item's page", icon: "globe", separator: true, disabled: !m.it.page },
          { label: "Copy link", icon: "link" },
          { label: "Mark as seen", icon: "check", separator: true, disabled: m.it.state !== 0 },
        ]
      : [];
  });
  function pickMenu(i: number) {
    if (!menu) return;
    const it = menu.it;
    menu = null;
    const a = [it.feed, it.key];
    if (i === 0) call("FeedsData.download", ...a);
    else if (i === 1) call("FeedsData.download-to", ...a);
    else if (i === 2) call("FeedsData.make-rule", ...a);
    else if (i === 3) call("FeedsData.open-page", ...a);
    else if (i === 4) navigator.clipboard?.writeText(it.link);
    else if (i === 5) call("FeedsData.seen", ...a);
  }

  function act(it: Item) {
    if (it.state === 1 || it.state === 2) call("FeedsData.show-in-list", it.feed, it.key);
    else call("FeedsData.download", it.feed, it.key);
  }
</script>

<section class="page feeds">
  <div class="body">
    {#if !feeds.length}
      <div class="first">
        <div class="ic"><Icon name="rss" size={23} /></div>
        <h2>No feeds yet</h2>
        <p>Add the RSS or Atom feed of a site that posts torrents. Membrane checks it now and then and lists what is new; rules can download matches on their own.</p>
        <div class="acts">
          <PillButton icon="plus" label="Add feed" accent onclick={() => (dialog = {})} />
        </div>
        <div class="where"><Icon name="info" size={14} />Nothing runs while there are no feeds</div>
      </div>
    {:else if tab === 0}
      <nav class="rail" aria-label="Feeds">
        <button class="feed" class:on={!feed} onclick={() => put("feed", -1)}>
          <span class="mono all"><Icon name="rss" size={13} weight={2.4} /></span>
          <span class="fn">All feeds</span>
          {#if fresh}<span class="n new">{fresh} new</span>{/if}
        </button>
        <h6>Feeds</h6>
        {#each feeds as f (f.id)}
          <button class="feed" class:on={feed?.id === f.id} class:err={!!f.error} onclick={() => put("feed", f.id)}
            ondblclick={() => (dialog = { edit: f })}>
            <span class="mono" style:--h={tint(f)}>{mono(f.name)}</span>
            <span class="fn">{f.name}{#if f.error}<small>{f.error}</small>{:else if f.busy}<small>Reading…</small>{/if}</span>
            {#if f.error}<span class="n bad"><Icon name="alert" size={14} /></span>
            {:else if f.fresh}<span class="n new">{f.fresh}</span>
            {:else}<span class="n">{f.items}</span>{/if}
          </button>
        {/each}
        <button class="feed add" onclick={() => (dialog = {})}><span class="pi"><Icon name="plus" size={15} /></span>Add feed</button>
        <span class="grow"></span>
        <div class="next">
          <Icon name="clock" size={14} />
          <span>{status.next ?? ""}</span>
          <button class="rf" title="Check all feeds now" aria-label="Check all feeds now" onclick={() => call("FeedsData.check", -1)}><Icon name="refresh" size={14} /></button>
        </div>
      </nav>

      <div class="list" role="list">
        <div class="strip">
          {#if feed}
            <span class="mono big" style:--h={tint(feed)}>{mono(feed.name)}</span>
            <div class="fh">
              <b>{feed.name}</b>
              <small>{feed.url} · {feed.every} · {feed.checked}</small>
            </div>
            <span class="grow"></span>
            <button class="quiet" disabled={feed.busy} onclick={() => call("FeedsData.check", feed.id)}><Icon name="refresh" size={14} />{feed.busy ? "Reading…" : "Check now"}</button>
            <button class="quiet" onclick={() => (dialog = { edit: feed })}><Icon name="edit" size={14} />Edit</button>
          {:else}
            <span class="seg" role="radiogroup" aria-label="Show">
              {#each ["All", "New", "Added", "Skipped"] as s, i}
                <button role="radio" aria-checked={show === i} class:on={show === i} onclick={() => put("show", i)}>{s}<small>{counts[i]}</small></button>
              {/each}
            </span>
            <span class="grow"></span>
            {#if status.checked}<span class="hint" class:warn={!status.allOk}><Icon name={status.allOk ? "check" : "alert"} size={14} />{status.checked}</span>{/if}
          {/if}
        </div>
        {#each items as it, i (it.feed + ":" + it.key)}
          {#if it.day !== items[i - 1]?.day}
            <div class="label"><Icon name="calendar" size={13} />{it.day}</div>
          {/if}
          {@const f = byId.get(it.feed)}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div class="item s{it.state}" class:menu={menu?.it === it} role="listitem"
            ondblclick={() => act(it)}
            oncontextmenu={(e) => { e.preventDefault(); menu = { at: { x: e.clientX + 2, y: e.clientY + 2 }, it }; }}>
            <span class="mono" style:--h={f ? tint(f) : "var(--ink-faint)"}>{mono(f?.name ?? "")}{#if it.state === 0}<i class="dot"></i>{/if}</span>
            <div class="tx">
              <span class="name" title={it.title}>{it.title}</span>
              <span class="meta">
                <span>{[feed ? "" : f?.name ?? "", it.size, it.time].filter(Boolean).join(" · ")}</span>
                {#if it.tag}
                  <span class="tag t{it.state}">
                    <Icon name={it.state === 1 ? "bolt" : it.state === 2 ? "check" : it.state === 3 ? "funnel" : it.state === 6 ? "clock" : it.state === 5 ? "alert" : "info"} size={12} weight={2.2} />{it.tag}
                  </span>
                {/if}
              </span>
            </div>
            <span class="act">
              {#if it.state === 0 || it.state === 4}
                <button class="dl" onclick={() => call("FeedsData.download", it.feed, it.key)}><Icon name="download" size={14} />Download</button>
              {:else if it.state === 3}
                <button class="dl soft" onclick={() => call("FeedsData.download", it.feed, it.key)}><Icon name="download" size={14} />Download anyway</button>
              {:else if it.state === 5}
                <button class="dl" onclick={() => call("FeedsData.download", it.feed, it.key)}><Icon name="refresh" size={14} />Try again</button>
              {:else if it.state === 1 || it.state === 2}
                <button class="lnk" onclick={() => call("FeedsData.show-in-list", it.feed, it.key)}><Icon name="list" size={14} />Show in list</button>
              {/if}
            </span>
          </div>
        {/each}
        {#if !items.length}
          <p class="none">{q ? "No item matches" : feed?.error ? feed.error : feed?.busy ? "Reading the feed…" : "Nothing here yet"}</p>
        {:else}
          <p class="end">Older items are forgotten after {view["FeedsData.settings"]?.keep ?? 50} per feed. Rules remember what they added.</p>
        {/if}
      </div>
    {:else}
      <nav class="rail" aria-label="Rules">
        <h6 class="first-h">Rules</h6>
        {#each shownRules as r (r.id)}
          <div class="feed rule" class:on={ruleId === r.id} class:paused={!r.on}>
            <button class="pickr" onclick={() => put("rule", r.id)}>
              <span class="fn">{r.name}<small>{r.sub}</small></span>
            </button>
            <Toggle on={r.on} label="Rule on" onchange={(on) => call("FeedsData.rule-toggle", r.id, on)} />
          </div>
        {/each}
        <button class="feed add" onclick={() => call("FeedsData.rule-new")}><span class="pi"><Icon name="plus" size={15} /></span>New rule</button>
        <span class="grow"></span>
        <div class="next"><Icon name="info" size={14} /><span>Rules run on new items as each check comes in</span></div>
      </nav>

      <div class="list settings">
        {#if view["FeedsData.editor"]}
          <RuleEditor {feeds} />
        {:else}
          <div class="first slim">
            <div class="ic"><Icon name="funnel" size={22} /></div>
            <h2>No rules yet</h2>
            <p>A rule downloads new items whose titles match it, from the feeds you pick. Right-click an item and choose Make a rule like this, or start from scratch.</p>
            <div class="acts"><PillButton icon="plus" label="New rule" accent onclick={() => call("FeedsData.rule-new")} /></div>
          </div>
        {/if}
      </div>
    {/if}
  </div>

  <header class="glass top" use:dragWindow>
    <h1>Feeds</h1>
    {#if feeds.length}
      <div class="pages" role="tablist">
        <button role="tab" aria-selected={tab === 0} class:on={tab === 0} onclick={() => put("tab", 0)}><Icon name="rss" size={15} />Items{#if fresh}<small>{fresh} new</small>{/if}</button>
        <button role="tab" aria-selected={tab === 1} class:on={tab === 1} onclick={() => put("tab", 1)}><Icon name="funnel" size={15} />Rules<small>{rules.length}</small></button>
      </div>
    {/if}
    <span class="grow"></span>
    {#if feeds.length}
      <label class="search">
        <Icon name="search" size={15} />
        <input bind:value={query} placeholder={tab === 0 ? "Search items" : "Search rules"} aria-label="Search"
          onkeydown={(e) => e.key === "Escape" && (query = "")} />
      </label>
      {#if tab === 0}
        <PillButton icon="plus" label="Add feed" accent onclick={() => (dialog = {})} />
      {:else}
        <PillButton icon="plus" label="New rule" accent onclick={() => call("FeedsData.rule-new")} />
      {/if}
    {/if}
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

{#if menu}
  <Menu at={menu.at} width={236} items={menuItems} onpick={pickMenu} onclose={() => (menu = null)} />
{/if}

{#if dialog}<FeedDialog edit={dialog.edit} onclose={() => (dialog = null)} />{/if}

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
  .search:focus-within { box-shadow: inset 0 0 0 1px var(--accent), var(--pill-shadow); }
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
  .rule { padding: 4px 8px 4px 4px; }
  .pickr { display: flex; flex: 1; min-width: 0; padding: 2px 8px; border: 0; background: none; color: inherit; font: inherit; text-align: left; }
  .rule :global(.switch) { transform: scale(0.85); }

  /* Feed monogram: the first letter on a soft tint of its colour (no site icons are fetched). */
  .mono {
    position: relative; display: grid; flex: none; place-items: center; width: 24px; height: 24px;
    border-radius: 7px; background: color-mix(in srgb, var(--h) 14%, var(--surface)); color: var(--h);
    font-size: 12.5px; font-weight: 600;
  }
  .mono.all { background: var(--row-icon-selected); color: var(--accent); }
  .mono.big { width: 34px; height: 34px; border-radius: 9px; font-size: 15px; }
  .dot { position: absolute; top: -3px; right: -3px; width: 9px; height: 9px; border-radius: 5px; background: var(--accent); box-shadow: 0 0 0 2px var(--surface); }

  .list { flex: 1; min-width: 0; overflow-x: hidden; overflow-y: auto; }
  .strip { display: flex; align-items: center; gap: 10px; min-height: 58px; padding: 10px 24px; border-bottom: 1px solid var(--line); }
  .fh { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .fh b { font-size: 14px; font-weight: 500; }
  .fh small { overflow: hidden; color: var(--ink-faint); font-size: 12px; text-overflow: ellipsis; white-space: nowrap; }
  .quiet {
    display: inline-flex; align-items: center; gap: 5px; height: 28px; padding: 0 10px 0 8px; border: 0; border-radius: 14px;
    background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; white-space: nowrap;
  }
  .quiet:hover:not(:disabled) { background: var(--field); color: var(--ink); }
  .quiet:disabled { opacity: 0.6; }
  .seg { display: inline-flex; height: 30px; padding: 2px; border-radius: 8px; background: var(--field); }
  .seg button { display: inline-flex; align-items: center; gap: 6px; padding: 0 11px; border: 1px solid transparent; border-radius: 6px; background: none; color: var(--ink-dim); font-size: 12.5px; font-weight: 400; }
  .seg button.on { border-color: var(--line); background: var(--surface); color: var(--ink); font-weight: 500; }
  .seg small { color: var(--ink-faint); font-size: 11.5px; font-weight: 400; }
  .hint { display: flex; align-items: center; gap: 6px; color: var(--ink-faint); font-size: 12.5px; }
  .hint :global(svg) { color: var(--up); }
  .hint.warn :global(svg) { color: var(--warn); }
  .label { display: flex; align-items: flex-end; gap: 7px; height: 36px; padding: 0 24px 7px; border-bottom: 1px solid var(--line-soft); color: var(--ink-faint); font-size: 12px; }

  /* An item: the feed's monogram (a blue dot while new), the title, then the feed, size, time
     and what a rule did; on the right its one action. */
  .item { display: flex; align-items: center; gap: 14px; padding: 10px 24px; border-bottom: 1px solid var(--line-soft); cursor: default; }
  .item:hover { background: var(--surface-soft); }
  .item.menu { box-shadow: inset 3px 0 0 var(--accent); background: var(--surface-soft); }
  .tx { display: flex; flex: 1; flex-direction: column; gap: 3px; min-width: 0; }
  .name { overflow: hidden; font-size: 13.5px; font-weight: 400; text-overflow: ellipsis; white-space: nowrap; }
  .s0 .name { font-weight: 500; }
  .s3 .name, .s4 .name { color: var(--ink-dim); }
  .s3 .mono, .s4 .mono { opacity: 0.55; }
  .meta { display: flex; align-items: center; gap: 8px; height: 20px; color: var(--ink-faint); font-size: 12px; white-space: nowrap; min-width: 0; }
  .tag { display: inline-flex; align-items: center; gap: 4px; height: 20px; padding: 0 8px 0 6px; border-radius: 10px; font-size: 11.5px; overflow: hidden; text-overflow: ellipsis; }
  .tag.t0, .tag.t4 { background: var(--peach-strong); color: var(--warn); }
  .tag.t1 { background: var(--pill-ok); color: var(--up); font-weight: 500; }
  .tag.t2 { background: var(--field); color: var(--ink-dim); }
  .tag.t3 { background: var(--field); color: var(--ink-faint); }
  .tag.t5 { background: var(--pill-error); color: var(--danger); }
  .tag.t6 { background: var(--field); color: var(--ink-dim); }
  .act { flex: none; display: flex; justify-content: flex-end; width: 150px; }
  .dl {
    display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 12px 0 10px; border: 0; border-radius: 14px;
    background: var(--pill); color: var(--ink); font-size: 12.5px; font-weight: 400;
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000000f;
  }
  .dl:hover { background: var(--pill-hover); }
  .dl :global(svg) { color: var(--accent); }
  .s4 .dl, .dl.soft { opacity: 0; }
  .item:hover .dl, .dl:focus-visible { opacity: 1; }
  .lnk { display: inline-flex; align-items: center; gap: 5px; padding: 0; border: 0; background: none; color: var(--accent); font-size: 12.5px; font-weight: 400; }
  .lnk:hover { text-decoration: underline; }
  .end { margin: 18px 24px 30px; color: var(--ink-faint); font-size: 12px; text-align: center; }
  .none { margin: 70px 24px; color: var(--ink-faint); text-align: center; }

  /* No feeds yet, no rules yet */
  .first {
    display: flex; flex-direction: column; align-items: center; gap: 10px; max-width: 520px; margin: 110px auto 0; padding: 34px 28px 28px;
    border: 1.5px dashed color-mix(in srgb, var(--ink-faint) 40%, transparent); border-radius: 16px; text-align: center; height: fit-content;
  }
  .first.slim { margin-top: 80px; }
  .first .ic { display: grid; place-items: center; width: 48px; height: 48px; margin-bottom: 2px; border-radius: 13px; background: var(--row-icon-selected); color: var(--accent); }
  .first h2 { margin: 0; font-size: 16px; font-weight: 500; }
  .first p { max-width: 420px; margin: 0; color: var(--ink-dim); line-height: 1.5; }
  .first .acts { display: flex; gap: 10px; margin-top: 10px; }
  .first .where { display: flex; align-items: center; gap: 7px; margin-top: 10px; color: var(--ink-faint); font-size: 12.5px; }
</style>
