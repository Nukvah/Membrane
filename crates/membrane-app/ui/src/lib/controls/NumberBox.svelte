<!-- A bordered 32 px number box; a grey suffix ("ratio", "days") after a hairline.
     `ondone` runs on Enter and when the box loses focus. -->
<script lang="ts">
  let {
    value = $bindable(""),
    label,
    suffix = "",
    placeholder = "",
    width = 104,
    oninput,
    ondone,
  }: {
    value?: string;
    label: string;
    suffix?: string;
    placeholder?: string;
    width?: number;
    oninput?: (v: string) => void;
    ondone?: () => void;
  } = $props();
</script>

<label class="box" style:width="{width}px">
  <input
    bind:value
    aria-label={label}
    {placeholder}
    inputmode="decimal"
    spellcheck="false"
    autocomplete="off"
    oninput={() => oninput?.(value)}
    onkeydown={(e) => e.key === "Enter" && ondone?.()}
    onblur={() => ondone?.()}
  />
  {#if suffix}<span class="suffix">{suffix}</span>{/if}
</label>

<style>
  .box {
    display: flex;
    height: 32px;
    border: 1px solid var(--dialog-line);
    border-radius: 8px;
    background: var(--surface);
    overflow: hidden;
    cursor: text;
  }
  .box:focus-within { border-color: var(--accent); }
  input {
    flex: 1;
    min-width: 0;
    padding: 0 8px 0 10px;
    border: 0;
    background: none;
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 500;
  }
  input:focus-visible { outline: none; }
  input::placeholder { color: var(--ink-faint); font-weight: 300; }
  .suffix {
    display: grid;
    place-items: center;
    padding: 0 10px;
    border-left: 1px solid var(--line);
    color: var(--ink-dim);
    font-size: 12.5px;
  }
</style>
