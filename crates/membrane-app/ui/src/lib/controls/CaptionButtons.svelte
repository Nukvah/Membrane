<!-- Minimize, maximize / restore and close: 30 px white circles, centred in the 52 px top
     bar after a thin divider, in line with the pills. `closeOnly` for dialogs such as Add. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import { frame, view } from "../../view.svelte";

  let { closeOnly = false }: { closeOnly?: boolean } = $props();

  const maximized = $derived(!!view["window-maximized"]);
  // Faint icons and no shadow while another window has the focus.
  let active = $state(document.hasFocus());
</script>

<svelte:window onfocus={() => (active = true)} onblur={() => (active = false)} />

<div class="captions" class:inactive={!active}>
  <span class="divider"></span>
  {#if !closeOnly}
    <button aria-label="Minimize" title="Minimize" tabindex="-1" onclick={() => frame("minimize")}>
      <Icon name="window-min" size={14} />
    </button>
    <button
      aria-label={maximized ? "Restore" : "Maximize"}
      title={maximized ? "Restore" : "Maximize"}
      tabindex="-1"
      onclick={() => frame("toggle-maximize")}
    >
      <Icon name={maximized ? "window-restore" : "window-max"} size={14} />
    </button>
  {/if}
  <button class="close" aria-label="Close" title="Close" tabindex="-1" onclick={() => frame("close")}>
    <Icon name="close" size={14} />
  </button>
</div>

<style>
  .captions {
    display: flex;
    align-items: center;
    gap: 6px;
    height: var(--bar-height);
    padding-right: 11px;
  }
  .divider { width: 1px; height: 22px; margin-right: 4px; background: var(--line); }
  button {
    display: grid;
    flex: none;
    place-items: center;
    width: 30px;
    height: 30px;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--pill);
    color: var(--ink-dim);
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--caption-shadow);
    cursor: default;
    transition: background-color var(--fast) ease, color var(--fast) ease, transform 80ms ease;
  }
  button:hover { background: var(--caption-hover); color: var(--ink); }
  button:active { background: var(--caption-down); color: var(--ink); transform: scale(0.92); }
  .close:hover { background: #DC2626; color: #FFFFFF; box-shadow: 0 1px 2px #DC262633, 0 3px 10px #DC262640; }
  .close:active { background: #B91C1C; color: #FFFFFF; }
  .inactive button { color: var(--ink-faint); box-shadow: inset 0 0 0 1px var(--pill-line); }
  @media (prefers-reduced-motion: reduce) { button:active { transform: none; } }
</style>
