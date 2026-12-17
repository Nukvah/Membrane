<script lang="ts">
  import {
    AmountBox, Button, CaptionButtons, Check, CheckLine, Field, GroupHead, GroupNote, Icon,
    IconButton, LimitSlider, Menu, NumberBox, Pill, Segmented, SettingRow, TileTitle, Toggle,
    tooltip,
  } from "../lib/controls";
  import { icons, type IconName } from "../lib/icons";

  let { theme }: { theme: "light" | "dark" } = $props();

  let search = $state("Moonforge");
  let path = $state("");
  let ratio = $state("2.0");
  let amount = $state("25");
  let unit = $state(1);
  let on = $state(true);
  let off = $state(false);
  let seg = $state(1);
  let pos = $state(0.4);
  let a = $state(true);
  let b = $state(false);
  let menuAnchor = $state<HTMLElement>();
  let menuOpen = $state(false);
  let context = $state<{ x: number; y: number } | null>(null);
  let picked = $state("");
</script>

<section data-theme={theme}>
  <div class="bar">
    <span class="title">Title bar · {theme}</span>
    <div class="captions"><CaptionButtons /></div>
  </div>

  <div class="body">
    <h2>Buttons</h2>
    <div class="row">
      <Button variant="primary">Add</Button>
      <Button>Cancel</Button>
      <Button variant="danger">Remove</Button>
      <Button variant="quiet">Details</Button>
      <Button variant="primary" disabled>Add</Button>
      <Button disabled>Cancel</Button>
    </div>
    <div class="row">
      <IconButton icon="play" label="Resume" />
      <IconButton icon="pause" label="Pause" />
      <IconButton icon="trash" label="Remove" />
      <IconButton icon="trash" label="Remove" disabled />
      <IconButton icon="star" label="Star" soft />
      <IconButton icon="folder" label="Open folder" soft />
    </div>

    <h2>Fields</h2>
    <div class="col">
      <Field label="Search" search bind:value={search} placeholder="Search" />
      <Field label="Save to" icon="folder" bind:value={path} placeholder="Choose a folder" />
      <Field label="Magnet link" icon="link" placeholder="Magnet link or .torrent file">
        {#snippet after()}<span class="faint">3 matches</span>{/snippet}
      </Field>
    </div>
    <div class="row">
      <NumberBox label="Ratio" bind:value={ratio} suffix="ratio" width={120} />
      <NumberBox label="Days" value="" placeholder="Never" suffix="days" width={120} />
      <AmountBox label="Download limit" bind:value={amount} bind:unit units={["KB/s", "MB/s"]} />
    </div>

    <h2>Choices</h2>
    <div class="row">
      <Check state={0} /><Check state={1} /><Check state={2} />
      <CheckLine label="Start the download" bind:checked={a} />
      <CheckLine label="Skip the hash check" note="coming later" bind:checked={b} />
    </div>
    <div class="row">
      <CheckLine option label="Sequential download" checked />
      <CheckLine option label="Add to the top of the queue" note="coming later" disabled />
    </div>
    <div class="row">
      <Toggle label="On" bind:on />
      <Toggle label="Off" bind:on={off} />
      <Toggle label="Disabled" on disabled />
      <Segmented label="Theme" options={["Light", "Dark", "System"]} bind:current={seg} />
    </div>
    <div class="row">
      <div class="slider"><LimitSlider label="Download limit" {pos} onmove={(p) => (pos = p)} /></div>
      <div class="slider"><LimitSlider label="Upload limit" pos={0.7} tint="var(--up)" onmove={() => {}} /></div>
      <div class="slider"><LimitSlider label="Off" pos={0.3} disabled onmove={() => {}} /></div>
    </div>

    <h2>Menus and hints</h2>
    <div class="row">
      <span bind:this={menuAnchor}><Button onclick={() => (menuOpen = !menuOpen)}>Sort: Size</Button></span>
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="target"
        oncontextmenu={(e) => {
          e.preventDefault();
          context = { x: e.clientX, y: e.clientY };
        }}
      >Right-click here</div>
      <span class="target" use:tooltip={"A tooltip after a moment"}>Hover here</span>
      {#if picked}<span class="faint">Picked: {picked}</span>{/if}
    </div>
    {#if menuOpen}
      <Menu
        anchor={menuAnchor!}
        items={[{ label: "Size", strong: true }, { label: "Progress" }, { label: "Status" }, { label: "Added" }]}
        onpick={(i) => (picked = ["Size", "Progress", "Status", "Added"][i])}
        onclose={() => (menuOpen = false)}
      />
    {/if}
    {#if context}
      <Menu
        at={context}
        items={[
          { label: "Resume", icon: "play" },
          { label: "Pause", icon: "pause" },
          { label: "Open folder", icon: "folder" },
          { label: "Copy magnet link", icon: "link", disabled: true },
          { label: "Remove", icon: "trash", danger: true, separator: true },
        ]}
        onpick={(i) => (picked = `menu item ${i + 1}`)}
        onclose={() => (context = null)}
      />
    {/if}
    <div class="row">
      <Pill>Open</Pill>
      <Pill ink="var(--ink-seeding)" fill="var(--pill-ok)">Working</Pill>
      <Pill ink="var(--ink-downloading)" fill="var(--pill-busy)">Updating</Pill>
      <Pill ink="var(--danger)" fill="var(--pill-error)">Not available</Pill>
    </div>

    <h2>Settings layout</h2>
    <div class="group">
      <GroupHead title="Speed limits" hint="Applies to all torrents.">
        <Toggle label="Speed limits" on />
      </GroupHead>
      <SettingRow label="Download" hint="0 means no limit" inset={18}>
        <AmountBox label="Download" value="8" units={["KB/s", "MB/s"]} unit={1} />
      </SettingRow>
      <SettingRow label="Upload" inset={18} last>
        <AmountBox label="Upload" value="500" units={["KB/s", "MB/s"]} />
      </SettingRow>
      <GroupNote>Limits pause while nothing else is using the network.</GroupNote>
    </div>
    <div class="row"><TileTitle text="DOWNLOAD LIMIT" icon="arrow-down-long" tint="var(--down)" /></div>

    <h2>Icons</h2>
    <div class="icons">
      {#each Object.keys(icons) as name}
        <span class="icon" use:tooltip={name}><Icon name={name as IconName} /></span>
      {/each}
    </div>

    <h2>Text</h2>
    <p class="type">
      <span style="font-weight:300">Light 300: Starfall.Placeholder</span>
      <span style="font-weight:500">Medium 500: 63 % · 8.4 MB/s · 3 min left</span>
      <span style="font-weight:600">SemiBold 600: All torrents</span>
      <span class="mono selectable">c0ffee11deadbeef22c0ffee33deadbeef44c0ffee</span>
    </p>
  </div>
</section>

<style>
  section { background: var(--surface); color: var(--ink); min-height: 100vh; }
  .bar {
    position: relative;
    display: flex;
    align-items: center;
    height: var(--bar-height);
    padding-left: 18px;
    border-bottom: 1px solid var(--line);
  }
  .title { font-size: 15px; font-weight: 600; }
  .captions { position: absolute; top: 0; right: 0; }
  .body { padding: 4px 24px 40px; }
  h2 { margin: 22px 0 10px; color: var(--ink-faint); font-size: 11px; font-weight: 600; letter-spacing: 0.9px; text-transform: uppercase; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; margin-bottom: 10px; }
  .col { display: flex; flex-direction: column; gap: 10px; max-width: 420px; margin-bottom: 10px; }
  .faint { color: var(--ink-faint); font-size: 12px; white-space: nowrap; }
  .slider { width: 150px; }
  .target { padding: 6px 10px; border: 1px dashed var(--cap-dash); border-radius: 6px; color: var(--ink-dim); }
  .group { max-width: 520px; border: 1px solid var(--line); border-radius: 12px; background: var(--raised); }
  .icons { display: flex; flex-wrap: wrap; gap: 6px; color: var(--ink-dim); }
  .icon { display: grid; place-items: center; width: 34px; height: 34px; border-radius: 8px; background: var(--surface-soft); }
  .type { display: flex; flex-direction: column; gap: 6px; margin: 0; font-size: 13px; }
  .mono { font-family: var(--mono); font-size: 12px; color: var(--ink-dim); }
</style>
