<!-- A settings row: what it is on the left, its controls on the right. -->
<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    label,
    hint = "",
    lead,
    note,
    tail,
    children,
  }: {
    label: string;
    hint?: string;
    /** A tile before the text. */
    lead?: Snippet;
    /** Instead of the plain hint. */
    note?: Snippet;
    /** After the controls (a switch that turns the row on). */
    tail?: Snippet;
    children?: Snippet;
  } = $props();
</script>

<div class="row">
  {@render lead?.()}
  <div class="t">
    <b>{label}</b>
    {#if note}<small>{@render note()}</small>{:else if hint}<small>{hint}</small>{/if}
  </div>
  {#if children}<div class="c">{@render children()}</div>{/if}
  {@render tail?.()}
</div>
