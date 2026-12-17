<!-- An amount with its unit, bound to two SettingsData properties. -->
<script lang="ts">
  import { AmountBox } from "../../lib/controls";
  import { S, type, commit } from "./settings";

  let { k, u, units, label }: { k: string; u: string; units: string[]; label: string } = $props();

  let value = $state("");
  let unit = $state(0);
  $effect.pre(() => {
    value = String(S(k) ?? "");
  });
  $effect.pre(() => {
    unit = Number(S(u) ?? 0);
  });

  function done() {
    type(k, value);
    type(u, unit);
    commit();
  }
</script>

<AmountBox bind:value bind:unit {units} {label} oninput={(v) => type(k, v)} ondone={done} />
