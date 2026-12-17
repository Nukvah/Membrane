<!-- The one-line prompt: Rename torrent (the name in the list) and Rename file (on disk), in
     the Remove dialog's style. A file's name is picked without its extension, so typing
     replaces just that. A name that can't be used shows why under the field. -->
<script lang="ts">
  import { onMount } from "svelte";
  import { view, call } from "../../view.svelte";
  import { Icon, PillButton } from "../../lib/controls";
  import Dialog from "./Dialog.svelte";

  const title = $derived((view["prompt-title"] ?? "Rename") as string);
  const isFile = $derived(title.toLowerCase().includes("file"));
  const hint = $derived((view["prompt-hint"] ?? "") as string);
  let text = $state((view["prompt-text"] ?? "") as string);
  let input: HTMLInputElement;

  onMount(() => {
    input.focus();
    const dot = text.lastIndexOf(".");
    input.setSelectionRange(0, isFile && dot > 0 ? dot : text.length);
  });

  const confirm = () => text.trim() && call("prompt-confirm", text);
  const cancel = () => call("prompt-cancel");
</script>

<Dialog
  icon="edit"
  {title}
  text={isFile
    ? "The file is renamed on disk. The torrent pauses for a moment and carries on where it was."
    : "This is the name in the list. The files on disk keep theirs."}
  enterLabel="rename"
  onenter={confirm}
  oncancel={cancel}
>
  <label class="field" class:bad={!!hint}>
    <Icon name={isFile ? "file" : "edit"} size={16} />
    <input bind:this={input} bind:value={text} aria-label={(view["prompt-label"] as string) ?? "New name"} spellcheck="false" />
  </label>
  {#if hint}
    <div class="warn bad"><Icon name="alert" size={14} /><span>{hint}</span></div>
  {:else if isFile}
    <div class="warn"><Icon name="info" size={14} /><span>The name without its extension is picked, so typing replaces just that.</span></div>
  {/if}
  {#snippet buttons()}
    <PillButton icon="close" label="Cancel" onclick={cancel} />
    <PillButton icon="check" label="Rename" accent disabled={!text.trim()} onclick={confirm} />
  {/snippet}
</Dialog>

<style>
  .field {
    display: flex; align-items: center; gap: 8px; height: 38px; margin: 16px 0 0; padding: 0 12px;
    border-radius: 9px; background: var(--field); box-shadow: inset 0 0 0 1.5px var(--accent); color: var(--ink-faint);
  }
  .field.bad { box-shadow: inset 0 0 0 1.5px var(--destroy); }
  input { flex: 1; min-width: 0; border: 0; outline: 0; background: none; color: var(--ink); font-weight: 400; }
  input::selection { background: var(--row-selected-line); }
  .warn { display: flex; align-items: flex-start; gap: 8px; margin: 12px 0 0; color: var(--ink-faint); font-size: 12.5px; line-height: 1.45; }
  .warn.bad { color: var(--destroy); }
  .warn :global(svg) { flex: none; margin-top: 1px; }
</style>
