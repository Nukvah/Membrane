<script lang="ts">
  import Panel from "./Panel.svelte";
</script>

<div class="both">
  <Panel theme="light" />
  <Panel theme="dark" />
</div>

<style>
  .both { display: grid; grid-template-columns: 1fr 1fr; min-width: 1200px; }
</style>
