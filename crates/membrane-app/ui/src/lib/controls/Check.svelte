<!-- The 16 px box: 0 unchecked, 1 some (a folder with some files), 2 checked. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  let { state = 0 }: { state?: 0 | 1 | 2 } = $props();
</script>

<span class="box" class:on={state > 0}>
  {#if state > 0}<Icon name={state === 2 ? "check" : "dash"} size={14} weight={2.6} />{/if}
</span>

<style>
  .box {
    display: grid;
    place-items: center;
    flex: none;
    width: 16px;
    height: 16px;
    border-radius: 5px;
    border: 1.5px solid var(--box-line);
    color: var(--on-ink);
  }
  .on { border: 0; background: var(--accent); }
</style>
