<!-- One-line text field. The bordered 34 px box of the dialogs (FieldBox), with an optional
     icon; or `search`: the grey 32 px search field, with a clear button. Esc in a search
     field clears it and calls `onescape`. -->
<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { IconName } from "../icons";
  import type { Snippet } from "svelte";

  let {
    value = $bindable(""),
    label,
    placeholder = "",
    icon,
    search = false,
    after,
    oninput,
    onenter,
    onescape,
    input = $bindable(),
  }: {
    value?: string;
    label: string;
    placeholder?: string;
    icon?: IconName;
    search?: boolean;
    /** Grey text or controls after the input ("3 matches"). */
    after?: Snippet;
    oninput?: (v: string) => void;
    onenter?: () => void;
    onescape?: () => void;
    input?: HTMLInputElement;
  } = $props();

  const shown = $derived(icon ?? (search ? "search" : undefined));

  function clear() {
    value = "";
    oninput?.("");
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Enter") onenter?.();
    if (e.key === "Escape") {
      if (search) clear();
      onescape?.();
    }
  }
</script>

<label class="field" class:search>
  {#if shown}<span class="icon"><Icon name={shown} size={search ? 15 : 15} /></span>{/if}
  <input
    bind:this={input}
    bind:value
    aria-label={label}
    {placeholder}
    spellcheck="false"
    autocomplete="off"
    oninput={() => oninput?.(value)}
    onkeydown={key}
  />
  {@render after?.()}
  {#if search && value}
    <button class="clear" aria-label="Clear" onclick={clear}><Icon name="close" size={13} /></button>
  {/if}
</label>

<style>
  .field {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 34px;
    padding: 0 8px 0 10px;
    border: 1px solid var(--dialog-line);
    border-radius: 8px;
    background: var(--surface);
    font-size: 13px;
    cursor: text;
  }
  .field:focus-within { border-color: var(--accent); }
  .search { height: 32px; padding-right: 6px; border-color: transparent; background: var(--field); }
  .search:focus-within { border-color: transparent; }
  .icon { color: var(--ink-faint); }
  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    background: none;
    color: var(--ink);
    font-weight: 300;
  }
  input:focus-visible { outline: none; }
  input::placeholder { color: var(--ink-faint); }
  .clear {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: 5px;
    background: none;
    color: var(--ink-dim);
  }
  .clear:hover { background: var(--line); }
</style>
