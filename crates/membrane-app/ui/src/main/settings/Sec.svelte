<!-- One flat section of a Settings page: a heading with an icon and a faint hint, a control
     on the right of the heading (a switch), then rows. Hidden when the search misses it. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";
  import { shown } from "./settings";

  let {
    icon,
    title,
    hint = "",
    groups = [],
    off = false,
    fav = false,
    right,
    children,
  }: {
    icon: IconName;
    title: string;
    hint?: string;
    groups?: number[];
    off?: boolean;
    fav?: boolean;
    right?: Snippet;
    children?: Snippet;
  } = $props();
</script>

{#if shown(groups)}
  <section class="sec" class:off>
    <h3>
      <span class="hi" class:fav><Icon name={icon} size={16} /></span>{title}
      {#if hint}<span class="h">{hint}</span>{/if}
      {#if right}<span class="r">{@render right()}</span>{/if}
    </h3>
    {@render children?.()}
  </section>
{/if}
