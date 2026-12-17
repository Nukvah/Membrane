<!-- A choice of a few, each with an icon (Segmented with icons). -->
<script lang="ts">
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";

  let {
    options,
    current,
    label,
    onchange,
  }: {
    options: { icon?: IconName; label: string }[];
    current: number;
    label: string;
    onchange: (i: number) => void;
  } = $props();
</script>

<span class="choice" role="radiogroup" aria-label={label}>
  {#each options as o, i}
    <button role="radio" aria-checked={i === current} class:on={i === current} onclick={() => onchange(i)}>
      {#if o.icon}<Icon name={o.icon} size={14} />{/if}{o.label}
    </button>
  {/each}
</span>
