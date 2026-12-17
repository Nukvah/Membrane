<!-- A stroke icon from icons.ts, drawn in the text colour (`currentColor`). -->
<script lang="ts">
  import { icons, type IconName } from "../icons";
  import { snap } from "./snap";

  let {
    name,
    size = 17,
    // Stroke width on the 24-unit grid, so it scales with the icon. 2.2 draws about 1.4 px at
    // the usual 15-17 px: thinner strokes land between pixels and look faint and grey on Windows.
    weight = 2.2,
    filled = false,
  }: { name: IconName; size?: number; weight?: number; filled?: boolean } = $props();
</script>

<svg
  use:snap
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill={filled ? "currentColor" : "none"}
  stroke="currentColor"
  stroke-width={weight}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={icons[name]} /></svg>

<style>
  svg { display: block; flex: none; }
</style>
