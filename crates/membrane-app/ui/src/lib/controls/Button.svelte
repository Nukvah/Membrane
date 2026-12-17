<!-- 34 px button with a hairline border (DialogButton); `primary` is blue, `danger` red,
     `quiet` has no border until hovered. -->
<script lang="ts">
  import type { Snippet } from "svelte";

  let {
    variant = "normal",
    disabled = false,
    onclick,
    children,
  }: {
    variant?: "normal" | "primary" | "danger" | "quiet";
    disabled?: boolean;
    onclick?: (e: MouseEvent) => void;
    children: Snippet;
  } = $props();
</script>

<button class={variant} {disabled} {onclick}>{@render children()}</button>

<style>
  button {
    height: 34px;
    min-width: 76px;
    padding: 0 14px;
    border-radius: 8px;
    border: 1px solid var(--dialog-line);
    background: var(--surface);
    color: var(--ink);
    font-size: 13px;
    font-weight: 300;
    white-space: nowrap;
    transition: background-color var(--fast);
  }
  button:hover:not(:disabled) { background: var(--field); }
  button:disabled { color: var(--ink-faint); }

  .primary, .danger {
    --fill: var(--accent);
    border: 0;
    background: var(--fill);
    color: var(--on-accent);
    font-weight: 500;
  }
  .danger { --fill: var(--danger); }
  .primary:hover:not(:disabled), .danger:hover:not(:disabled) { background: color-mix(in srgb, var(--fill), black 8%); }
  .primary:active:not(:disabled), .danger:active:not(:disabled) { background: color-mix(in srgb, var(--fill), black 15%); }
  .primary:disabled, .danger:disabled { background: color-mix(in srgb, var(--fill) 45%, transparent); color: var(--on-accent); }

  .quiet { border-color: transparent; background: transparent; min-width: 0; }
</style>
