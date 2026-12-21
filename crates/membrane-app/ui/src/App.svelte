<script lang="ts">
  // The main window: the sidebar on the left, and on the right either the torrent list or a
  // page for the selected torrent (Files, Peers with its swarm map, Trackers, Info and its Piece map),
  // Statistics, Create torrent or Settings.
  import { onMount, tick } from "svelte";
  import { view, call, set, frame, start } from "./view.svelte";
  import { followTheme } from "./lib/theme.svelte";
  import { CaptionButtons, PillButton, dragWindow } from "./lib/controls";
  import Sidebar from "./main/Sidebar.svelte";
  import TorrentsView from "./main/TorrentsView.svelte";
  import TorrentBar, { type TorrentPage } from "./main/TorrentBar.svelte";
  import FilesPage from "./main/FilesPage.svelte";
  import PeersPage from "./main/PeersPage.svelte";
  import StatisticsPage from "./main/StatisticsPage.svelte";
  import CreatePage from "./main/CreatePage.svelte";
  import TrackersPage from "./main/TrackersPage.svelte";
  import InfoPage from "./main/InfoPage.svelte";
  import PieceMapPage from "./main/PieceMapPage.svelte";
  import FeedsPage from "./main/feeds/FeedsPage.svelte";
  import WatchPage from "./main/watch/WatchPage.svelte";
  import SettingsPage from "./main/settings/SettingsPage.svelte";
  import RemoveDialog from "./main/menus/RemoveDialog.svelte";
  import PromptDialog from "./main/menus/PromptDialog.svelte";
  import OptionsDialog from "./main/menus/OptionsDialog.svelte";
  import UpdateDialogs from "./main/menus/UpdateDialogs.svelte";
  import WelcomePage from "./main/WelcomePage.svelte";

  followTheme();

  type Page = "list" | "files" | "peers" | "trackers" | "info" | "pieces";
  const titles: Record<Page, string> = {
    list: "", files: "Files", peers: "Peers", trackers: "Trackers", info: "Info",
    pieces: "Piece map",
  };
  // Detail tabs on the Rust side (detail_view.rs): files are only worked out on tab 3, every
  // piece only on tab 4.
  const tabs: Record<Page, number> = {
    list: 0, info: 0, trackers: 1, peers: 2, files: 3, pieces: 4,
  };

  let page: Page = $state("list");

  const selected = $derived(((view["torrents"] ?? []) as { name: string; selected: boolean }[])
    .find((t) => t.selected));
  const other = $derived((view["view"] ?? 0) as number);
  // The torrent bar stays at the foot of a torrent's pages (the Piece map counts as Info).
  const barPage = $derived<TorrentPage | undefined>(
    other === 0 && page !== "list" ? (page === "pieces" ? "info" : page) : undefined,
  );

  function home() {
    set("view", 0);
    call("view-changed", 0);
  }

  function open(p: Page) {
    page = p;
    call("DetailData.tab-changed", tabs[p]);
  }

  // Set while Statistics waits for the torrent it opened to show up as selected.
  let waiting = $state(false);

  /** From Statistics: select that torrent alone and show its Info. */
  function openInfo(id: number) {
    waiting = true;
    setTimeout(() => (waiting = false), 1500);
    call("row-pressed", id, false, false);
    home();
    open("info");
  }

  // A page belongs to one torrent: back to the list once nothing is selected.
  $effect(() => {
    if (selected) waiting = false;
    else if (page !== "list" && !waiting) page = "list";
  });

  onMount(async () => {
    await start();
    await tick();
    // Made hidden, shown once the first state is drawn: no blank flash.
    await frame("shown");
  });
</script>

{#if view["WelcomeData.open"]}
  <!-- The first start: the welcome page fills the window, no sidebar yet. -->
  <WelcomePage />
{:else}
<Sidebar onopen={openInfo} onlist={() => page !== "list" && open("list")} />

<div class="main">
  <div class="page">
  {#if other === 5}
    <WatchPage />
  {:else if other === 4}
    <FeedsPage />
  {:else if other === 3}
    <StatisticsPage onopen={openInfo} />
  {:else if other === 2}
    <CreatePage onopen={openInfo} />
  {:else if other === 1}
    <SettingsPage />
  {:else if page === "files"}
    <FilesPage title={selected?.name ?? ""} onback={() => open("list")} />
  {:else if page === "peers"}
    <PeersPage title={selected?.name ?? ""} onback={() => open("list")} />
  {:else if page === "trackers"}
    <TrackersPage title={selected?.name ?? ""} onback={() => open("list")} />
  {:else if page === "info"}
    <InfoPage title={selected?.name ?? ""} onback={() => open("list")} onpieces={() => open("pieces")} />
  {:else if page === "pieces"}
    <PieceMapPage title={selected?.name ?? ""} onback={() => open("info")} />
  {:else if page !== "list"}
    {@render later(titles[page], () => open("list"))}
  {:else}
    <TorrentsView onpage={open} />
  {/if}
  </div>
  {#if barPage}<TorrentBar current={barPage} onpage={(p) => open(p === barPage ? "list" : p)} />{/if}
</div>
{/if}

{#if view["notice"]}<p class="notice">{view["notice"]}</p>{/if}

<!-- Dialogs the list and the Files page open: Remove, Rename (torrent or file), Torrent settings. -->
{#if view["remove-open"]}<RemoveDialog />{/if}
{#if view["prompt-open"]}<PromptDialog />{/if}
{#if view["options-open"]}<OptionsDialog />{/if}
<UpdateDialogs />

{#snippet later(title: string, back: () => void)}
  <header class="bar" use:dragWindow>
    <PillButton icon="chevron-left" label="Back" onclick={back} />
    <span class="title">{title}</span>
    <div class="captions"><CaptionButtons /></div>
  </header>
  <p class="soon">{title} moves to the new window in a later step.</p>
{/snippet}

<style>
  :global(#app) { display: flex; }
  .main {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--surface);
  }
  /* The page, list or view above the torrent bar. */
  .page { position: relative; display: flex; flex: 1; flex-direction: column; min-height: 0; }
  .bar {
    position: relative;
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
    height: var(--bar-height);
    padding: 0 calc(var(--caption-width) + 8px) 0 14px;
  }
  .title { font-size: 15px; font-weight: 600; }
  .captions { position: absolute; top: 0; right: 0; }
  .soon { margin: 40px auto; color: var(--ink-faint); }
  .notice {
    position: fixed;
    bottom: 70px;
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: 8px 14px;
    border-radius: 8px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    color: var(--notice-ink);
    box-shadow: 0 4px 14px var(--shadow);
  }
</style>
