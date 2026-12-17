<!-- Minimize, maximize / restore and close: 46 × 36 each, at the window's top right. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import { frame, view } from "../../view.svelte";

  const maximized = $derived(!!view["window-maximized"]);
</script>

<div class="captions">
  <button aria-label="Minimize" tabindex="-1" onclick={() => frame("minimize")}>
    <Icon name="window-min" size={15} />
  </button>
  <button
    aria-label={maximized ? "Restore" : "Maximize"}
    tabindex="-1"
    onclick={() => frame("toggle-maximize")}
  >
    <Icon name={maximized ? "window-restore" : "window-max"} size={15} />
  </button>
  <button class="close" aria-label="Close" tabindex="-1" onclick={() => frame("close")}>
    <Icon name="close" size={15} />
  </button>
</div>

<style>
  .captions { display: flex; width: var(--caption-width); height: var(--caption-height); }
  button {
    display: grid;
    place-items: center;
    width: 46px;
    height: 100%;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--ink-dim);
    cursor: default;
  }
  button:hover { background: var(--field); }
  button:active { background: var(--line); }
  .close:hover { background: #C42B1C; color: #FFFFFF; }
  .close:active { background: #A52A1E; color: #FFFFFF; }
</style>
