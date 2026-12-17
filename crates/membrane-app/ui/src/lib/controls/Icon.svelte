<!-- A stroke icon from icons.ts, drawn in the text colour (`currentColor`). -->
<script lang="ts">
  import { icons, type IconName } from "../icons";

  let {
    name,
    size = 17,
    // Stroke width on the 24-unit grid, so it scales with the icon.
    weight = 1.8,
    filled = false,
  }: { name: IconName; size?: number; weight?: number; filled?: boolean } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill={filled ? "currentColor" : "none"}
  stroke="currentColor"
  style:stroke-width="calc({weight} * var(--stroke-k, 1))"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={icons[name]} /></svg>

<style>
  svg { display: block; flex: none; }
  /* At 125-175 % display scaling a 1.1 px stroke lands between device pixels and looks thin
     and grey; a little more weight there keeps icons as crisp as at 100 % and 200 %. */
  @media (min-resolution: 1.1dppx) and (max-resolution: 1.9dppx) {
    :global(:root) { --stroke-k: 1.2; }
  }
</style>
