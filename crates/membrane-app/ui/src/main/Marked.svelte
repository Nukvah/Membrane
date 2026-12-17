<!-- Text with the first match of `q` marked, case ignored. -->
<script lang="ts">
  let { text, q = "" }: { text: string; q?: string } = $props();
  const at = $derived(q ? text.toLowerCase().indexOf(q.toLowerCase()) : -1);
</script>

{#if at < 0}{text}{:else}{text.slice(0, at)}<mark>{text.slice(at, at + q.length)}</mark>{text.slice(at + q.length)}{/if}
