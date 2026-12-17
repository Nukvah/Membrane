<!-- A stroke icon from icons.ts, drawn in the text colour (`currentColor`). -->
<script lang="ts">
  import { icons, type IconName } from "../icons";
  import { snap } from "./snap";

  let {
    name,
    size = 16,
    // Stroke width on the 24-unit grid. Left out, the stroke is exactly 2 px at any size: a
    // stroke of a fraction of a pixel is grey at both edges, and WebView2 on Windows draws it
    // soft and faint. At 16 px the 24 grid's lines at 0, 3, 6 … 24 fall on whole pixels too.
    weight,
    filled = false,
  }: { name: IconName; size?: number; weight?: number; filled?: boolean } = $props();
  const stroke = $derived(weight ?? 48 / size);
</script>

<svg
  use:snap
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill={filled ? "currentColor" : "none"}
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={icons[name]} /></svg>

<style>
  svg { display: block; flex: none; }
</style>
