<!-- A stroke icon from icons.ts, drawn in the text colour (`currentColor`). -->
<script lang="ts">
  import { icons, type IconName } from "../icons";
  import { snap } from "./snap";

  let {
    name,
    size = 16,
    // Stroke width on the 24-unit grid. Left out, the stroke is 1.5 px at any size: thinner
    // strokes come out faint and grey in WebView2 on Windows, 2 px looks heavy.
    weight,
    filled = false,
  }: { name: IconName; size?: number; weight?: number; filled?: boolean } = $props();
  const stroke = $derived(weight ?? 36 / size);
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
