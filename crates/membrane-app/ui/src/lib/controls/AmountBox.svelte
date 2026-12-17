<!-- Number and unit in one bordered box ("25 | MB/s ⌄"). -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import Menu from "./Menu.svelte";

  let {
    value = $bindable(""),
    unit = $bindable(0),
    units,
    label,
    oninput,
    ondone,
  }: {
    value?: string;
    unit?: number;
    units: string[];
    label: string;
    oninput?: (v: string) => void;
    ondone?: () => void;
  } = $props();

  let picker = $state<HTMLButtonElement>();
  let open = $state(false);
</script>

<div class="box">
  <input
    bind:value
    aria-label={label}
    inputmode="decimal"
    spellcheck="false"
    autocomplete="off"
    oninput={() => oninput?.(value)}
    onkeydown={(e) => e.key === "Enter" && ondone?.()}
    onblur={() => ondone?.()}
  />
  <button
    bind:this={picker}
    class="unit"
    aria-haspopup="menu"
    aria-expanded={open}
    aria-label="{label} unit: {units[unit]}"
    onclick={() => (open = !open)}
  >
    {units[unit]}<Icon name="chevron-down" size={12} weight={2} />
  </button>
</div>
{#if open}
  <Menu
    anchor={picker!}
    width={96}
    items={units.map((u, i) => ({ label: u, strong: i === unit }))}
    onpick={(i) => {
      unit = i;
      ondone?.();
    }}
    onclose={() => (open = false)}
  />
{/if}

<style>
  .box {
    display: flex;
    width: 104px;
    height: 32px;
    border: 1px solid var(--dialog-line);
    border-radius: 8px;
    background: var(--surface);
    overflow: hidden;
  }
  .box:focus-within { border-color: var(--accent); }
  input {
    flex: 1;
    min-width: 0;
    padding: 0 0 0 10px;
    border: 0;
    background: none;
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 500;
  }
  input:focus-visible { outline: none; }
  .unit {
    display: flex;
    align-items: center;
    gap: 3px;
    padding: 0 7px 0 9px;
    border: 0;
    border-left: 1px solid var(--line);
    background: transparent;
    color: var(--ink-dim);
    font-size: 12.5px;
  }
  .unit :global(svg) { color: var(--ink-faint); }
  .unit:hover { background: var(--field); }
  .unit:focus-visible { outline-offset: -2px; }
</style>
