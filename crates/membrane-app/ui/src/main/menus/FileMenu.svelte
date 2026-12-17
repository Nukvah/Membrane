<!-- The Files page's right-click menu: the file (or folder, or how many are picked) with its
     size and how far it is; Open and Show in folder; the download priority as one segmented
     row (Max, High, Normal, Skip) that stays open to show it took; Rename and Copy path;
     for a folder, Expand and Collapse all inside. -->
<script lang="ts" module>
  export type FileMenuInfo = {
    lines: number;
    files: number;
    size: string;
    "on-disk": boolean;
    done: boolean;
    /** 0 High, 1 Normal, 2 Skip, 3 mixed, 4 Max. */
    priority: number;
    remote: boolean;
  };
  export type FileLine = { name: string; folder: boolean; percent: string; size: string; priority: number };
</script>

<script lang="ts">
  import { call } from "../../view.svelte";
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import ContextMenu from "./ContextMenu.svelte";

  let {
    at,
    info,
    line,
    one,
    onclose,
  }: {
    at: { x: number; y: number };
    info: FileMenuInfo;
    /** The line right-clicked. */
    line: number;
    /** That line, when it is the only one picked. */
    one?: FileLine;
    onclose: () => void;
  } = $props();

  // What was just picked here, until the app's answer comes back with the menu closed.
  let picked: number | undefined = $state();
  const priority = $derived(picked ?? info.priority);

  const LEVELS: { p: number; icon: IconName; label: string }[] = [
    { p: 4, icon: "bolt", label: "Max" },
    { p: 0, icon: "arrow-up-long", label: "High" },
    { p: 1, icon: "dash", label: "Normal" },
    { p: 2, icon: "close", label: "Skip" },
  ];

  function act(name: string, ...args: unknown[]) {
    onclose();
    call(name, ...args);
  }
  function pick(p: number) {
    picked = p;
    call("DetailData.files-priority", p);
  }
  async function copyPaths() {
    onclose();
    const text = (await call("DetailData.file-paths")) as string;
    if (text) await navigator.clipboard?.writeText(text);
  }

  const status = $derived.by(() => {
    if (!one) return `${info.files} file${info.files === 1 ? "" : "s"} · ${info.size}`;
    const how = priority === 2 ? "skipped" : info.done ? "done" : `${one.percent} done`;
    return one.folder ? `${info.files} files · ${info.size} · ${how}` : `${info.size} · ${how}`;
  });
  const several = $derived(info.files > 1);
</script>

<ContextMenu {at} {onclose}>
  <div class="hd">
    {#if one}
      <span class="tile" class:blue={one.folder}><Icon name={one.folder ? "folder" : "file"} size={16} /></span>
    {:else}
      <span class="tile blue">{info.lines}</span>
    {/if}
    <div class="tl">
      <div class="t">{one ? one.name : `${info.lines} selected`}</div>
      <div class="s">{status}</div>
    </div>
  </div>
  <hr />
  {#if one && !one.folder}
    <button class="mi" class:lead={info.done} data-mi disabled={!info.done} onclick={() => act("DetailData.files-open")}>
      <Icon name="open" size={16} /><span class="lb">Open</span>
      {#if info.done}<span class="kbd">Enter</span>{:else}<span class="h">{info["on-disk"] ? "once it's done" : "not on disk yet"}</span>{/if}
    </button>
  {/if}
  {#if one}
    <button class="mi" data-mi disabled={!info["on-disk"]} onclick={() => act("DetailData.files-reveal")}>
      <Icon name="folder" size={16} /><span class="lb">Show in folder</span>
      {#if !info["on-disk"]}<span class="h">nothing on disk yet</span>{/if}
    </button>
    <hr />
  {/if}

  <div class="sub">
    <Icon name="arrow-down-long" size={14} />Download
    {#if priority === 3}<small>mixed now</small>{:else if one?.folder}<small>everything inside</small>{:else if !one}<small>all {info.files} files</small>{/if}
  </div>
  <div class="prio" role="radiogroup" aria-label="Download priority">
    {#each LEVELS as l}
      <button role="radio" aria-checked={priority === l.p} data-mi class:on={priority === l.p}
        class:max={l.p === 4} class:high={l.p === 0} onclick={() => pick(l.p)}>
        <Icon name={l.icon} size={14} />{l.label}
      </button>
    {/each}
  </div>
  {#if priority === 4}
    <div class="note"><Icon name="bolt" size={14} /><span>Max downloads {several ? "these files" : "this file"} before anything else: the other files wait until {several ? "they are" : "it is"} done, then carry on.</span></div>
  {:else if priority === 0}
    <div class="note"><Icon name="info" size={14} /><span>High comes first: Membrane asks peers for its pieces before the others.</span></div>
  {:else if priority === 2}
    <div class="note"><Icon name="info" size={14} /><span>Skipped files aren't downloaded. Pieces they share with the files next to them still are, and what is already on disk stays.</span></div>
  {/if}
  <hr />
  {#if one && !one.folder}
    <button class="mi" data-mi onclick={() => act("DetailData.files-rename")}>
      <Icon name="edit" size={16} /><span class="lb">Rename…</span><span class="kbd">F2</span>
    </button>
  {/if}
  <button class="mi" data-mi disabled={!info["on-disk"] && !one} onclick={copyPaths}>
    <Icon name="copy" size={16} /><span class="lb">{info.lines > 1 ? `Copy ${info.lines} paths` : "Copy path"}</span>
    <span class="kbd">Ctrl C</span>
  </button>
  {#if one?.folder}
    <button class="mi" data-mi onclick={() => act("DetailData.file-expand-all", line, true)}>
      <Icon name="chevron-down" size={16} /><span class="lb">Expand all inside</span>
    </button>
    <button class="mi" data-mi onclick={() => act("DetailData.file-expand-all", line, false)}>
      <Icon name="chevron-up" size={16} /><span class="lb">Collapse all inside</span>
    </button>
  {/if}
</ContextMenu>

<style>
  .prio { display: flex; gap: 2px; margin: 2px 4px 4px; padding: 3px; border-radius: 9px; background: var(--field); }
  .prio button {
    display: flex; flex: 1; align-items: center; justify-content: center; gap: 6px; height: 28px;
    border: 0; border-radius: 7px; outline: none; background: none; color: var(--ink-dim); font-weight: 400;
  }
  .prio button:focus-visible { box-shadow: inset 0 0 0 1.5px var(--accent); }
  .prio button.on {
    background: var(--pill); color: var(--ink); font-weight: 500;
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 1px 2px #0000001a;
  }
  .prio button.on.high { color: var(--pri-high); }
  .prio button.on.max { color: var(--pri-max); }
</style>
