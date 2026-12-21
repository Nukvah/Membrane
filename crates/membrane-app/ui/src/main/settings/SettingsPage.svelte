<!-- Settings (docs/design/source/settings-page): the app's sidebar stays, the page fills the
     main area under a glass top bar with one pill to switch pages (Speed & data, General,
     Remote, Feeds, Import, About) and a search. Every change applies at once. -->
<script lang="ts">
  import "./settings.css";
  import { tick } from "svelte";
  import { call, set } from "../../view.svelte";
  import { CaptionButtons, Icon, dragWindow } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import { S } from "./settings";
  import SpeedPage from "./SpeedPage.svelte";
  import GeneralPage from "./GeneralPage.svelte";
  import RemotePage from "./RemotePage.svelte";
  import ImportPage from "./ImportPage.svelte";
  import FeedsSettingsPage from "./FeedsSettingsPage.svelte";
  import AboutPage from "./AboutPage.svelte";

  const pages: [IconName, string][] = [
    ["bolt", "Speed & data"],
    ["gear", "General"],
    ["monitor", "Remote"],
    ["rss", "Feeds"],
    ["download", "Import"],
    ["info", "About"],
  ];
  const page = $derived(Number(S("page") ?? 0));

  // Import reads the other apps' folders when it opens.
  let opened = -1;
  $effect(() => {
    if (page === 4 && opened !== 4) call("ImportData.opened");
    opened = page;
  });

  function go(p: number) {
    set("SettingsData.page", p);
    scroller?.scrollTo(0, 0);
  }

  let scroller: HTMLElement | undefined = $state();
  let searching = $state(false);
  let query = $state("");
  let field: HTMLInputElement | undefined = $state();
  $effect.pre(() => {
    query = String(S("search") ?? "");
  });
  async function openSearch() {
    searching = true;
    await tick();
    field?.focus();
  }
  function search(text: string) {
    set("SettingsData.search", text);
    call("SettingsData.search-edited", text);
  }
  function closeSearch() {
    if (query) search("");
    searching = false;
  }
</script>

<section class="page settings">
  <div class="scroll" bind:this={scroller}>
    {#if page === 0}<SpeedPage />
    {:else if page === 1}<GeneralPage />
    {:else if page === 2}<RemotePage />
    {:else if page === 3}<FeedsSettingsPage />
    {:else if page === 4}<ImportPage />
    {:else}<AboutPage />{/if}
  </div>

  <header class="glass top" use:dragWindow>
    <h1>Settings</h1>
    <div class="pages" role="tablist">
      {#each pages as [icon, label], i}
        <button role="tab" aria-selected={page === i} class:on={page === i} onclick={() => go(i)}>
          <Icon name={icon} size={15} />{label}
        </button>
      {/each}
    </div>
    <span class="grow"></span>
    {#if searching || query}
      <label class="find">
        <Icon name="search" size={15} />
        <input
          bind:this={field}
          bind:value={query}
          placeholder="Search settings"
          aria-label="Search settings"
          spellcheck="false"
          oninput={() => search(query)}
          onkeydown={(e) => e.key === "Escape" && closeSearch()}
          onblur={() => !query && (searching = false)}
        />
        {#if query}<button aria-label="Clear" onclick={closeSearch}><Icon name="close" size={13} /></button>{/if}
      </label>
    {:else}
      <button class="pill" onclick={openSearch}><Icon name="search" size={16} />Search</button>
    {/if}
    <div class="captions"><CaptionButtons /></div>
  </header>
</section>

<style>
  .page { position: relative; flex: 1; min-width: 0; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding-top: var(--bar-height); }
  .scroll::-webkit-scrollbar-track { margin-top: var(--bar-height); }
  .glass {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 10px;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 10px) 0 22px;
    border-bottom: 1px solid var(--line);
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
  }
  .captions { position: absolute; top: 0; right: 0; }
  h1 { margin: 0 8px 0 0; font-size: 15px; font-weight: 500; }
  .grow { flex: 1; }
  .pages, .pill, .find {
    display: flex;
    flex: none;
    align-items: center;
    height: 34px;
    border-radius: 17px;
    background: var(--pill);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
  }
  .pages { gap: 1px; padding: 0 3px; }
  .pages button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px 0 9px;
    border: 0;
    border-radius: 14px;
    background: none;
    color: var(--ink-dim);
    font-weight: 400;
    white-space: nowrap;
  }
  .pages button:hover:not(.on) { background: var(--field); color: var(--ink); }
  .pages button.on { background: var(--row-icon-selected); color: var(--accent); font-weight: 500; }
  .pill { gap: 7px; padding: 0 15px 0 12px; border: 0; color: var(--ink); font-weight: 500; }
  .pill:hover { background: var(--pill-hover); }
  .find { gap: 8px; width: 220px; padding: 0 8px 0 12px; color: var(--ink-faint); }
  .find input { flex: 1; min-width: 0; padding: 0; border: 0; outline: 0; background: none; color: var(--ink); font: inherit; font-weight: 400; }
  .find button { display: grid; place-items: center; width: 22px; height: 22px; padding: 0; border: 0; border-radius: 11px; background: none; color: var(--ink-faint); }
  .find button:hover { background: var(--field); color: var(--ink); }
</style>
