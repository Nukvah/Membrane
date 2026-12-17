<!-- The main window's pill: fully rounded, white (dark: near black), a hairline and a soft
     shadow. `count` sits after the label in grey; `accent` is the blue Add pill; `on` marks
     the page that is showing (the torrent bar's Files, Peers, Trackers, Info); with no
     label it is a round 34 px icon pill, and `label` names it for screen readers. -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import Icon from "./Icon.svelte";
  import { tooltip } from "./tooltip";
  import type { IconName } from "../icons";

  let {
    icon,
    label,
    count,
    accent = false,
    on = false,
    danger = false,
    round = false,
    disabled = false,
    el = $bindable(),
    onclick,
    children,
  }: {
    icon?: IconName;
    label: string;
    count?: string | number;
    accent?: boolean;
    /** The page this pill opens is the one showing. */
    on?: boolean;
    /** Red, for a button that deletes. */
    danger?: boolean;
    round?: boolean;
    disabled?: boolean;
    el?: HTMLButtonElement;
    onclick?: (e: MouseEvent) => void;
    children?: Snippet;
  } = $props();
</script>

{#if round}
  <button bind:this={el} class="pill round" aria-label={label} {disabled} {onclick} use:tooltip={label}>
    {#if icon}<Icon name={icon} size={16} />{/if}
  </button>
{:else}
  <button bind:this={el} class="pill" class:accent class:on class:danger aria-current={on ? "page" : undefined} {disabled} {onclick}>
    {#if icon}<Icon name={icon} size={15} />{/if}
    {#if children}{@render children()}{:else}{label}{/if}
    {#if count !== undefined && count !== ""}<span class="count">{count}</span>{/if}
  </button>
{/if}

<style>
  .pill {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 7px;
    height: 34px;
    padding: 0 13px 0 11px;
    border: 0;
    border-radius: 999px;
    background: var(--pill);
    color: var(--ink);
    font-weight: 500;
    white-space: nowrap;
    box-shadow: inset 0 0 0 1px var(--pill-line), var(--pill-shadow);
    transition: background var(--fast);
  }
  .pill :global(svg) { color: var(--ink-dim); }
  .pill:hover:not(:disabled) { background: var(--pill-hover); }
  .pill:disabled { opacity: 0.5; }
  .count { color: var(--ink-dim); font-size: 12px; font-weight: 400; }
  .on { color: var(--accent); box-shadow: inset 0 0 0 1.5px var(--accent), var(--pill-shadow); }
  .on :global(svg) { color: var(--accent); }
  .round { width: 34px; padding: 0; justify-content: center; }
  .accent { background: var(--accent); color: var(--on-accent); box-shadow: var(--accent-glow); }
  .accent :global(svg) { color: var(--on-accent); }
  .accent:hover:not(:disabled) { background: var(--accent-hover); }
  .danger { background: #DC2626; color: #FFFFFF; box-shadow: 0 1px 2px #DC262633, 0 4px 14px #DC262640; }
  .danger :global(svg) { color: #FFFFFF; }
  .danger:hover:not(:disabled) { background: #B91C1C; }
  :global([data-theme="dark"]) .accent { color: #0B0B0C; }
  :global([data-theme="dark"]) .accent :global(svg) { color: #0B0B0C; }
</style>
