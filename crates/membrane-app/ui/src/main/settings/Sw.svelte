<!-- A switch bound to a SettingsData property: applies at once. -->
<script lang="ts">
  import { Toggle } from "../../lib/controls";
  import { S, put } from "./settings";

  let { k, label, disabled = false }: { k: string; label: string; disabled?: boolean } = $props();
</script>

<Toggle on={!!S(k)} {label} {disabled} onchange={(on) => put(k, on)} />
