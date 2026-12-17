<!-- A number (or a time) bound to a SettingsData property, applied when done. -->
<script lang="ts">
  import { NumberBox } from "../../lib/controls";
  import { S, type, commit } from "./settings";

  let {
    k,
    label,
    width = 72,
    suffix = "",
    placeholder = "",
  }: { k: string; label: string; width?: number; suffix?: string; placeholder?: string } = $props();

  let value = $state("");
  $effect.pre(() => {
    value = String(S(k) ?? "");
  });
</script>

<NumberBox bind:value {label} {width} {suffix} {placeholder} oninput={(v) => type(k, v)} ondone={commit} />
