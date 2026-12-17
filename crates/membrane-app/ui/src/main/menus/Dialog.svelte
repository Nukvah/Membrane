<!-- A small dialog in the window: a card on a dim scrim, an icon tile and a title, the body,
     then a footer with the keys and the buttons. Enter does the main action, Esc cancels,
     and so does a click on the scrim. -->
<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import { Icon } from "../../lib/controls";
  import type { IconName } from "../../lib/icons";

  let {
    icon,
    image,
    bare = false,
    tone = "accent",
    title,
    text = "",
    width = 520,
    enterLabel = "",
    escLabel = "cancel",
    onenter,
    oncancel,
    children,
    buttons,
  }: {
    icon: IconName;
    /** A picture (the app icon) instead of the icon tile. */
    image?: string;
    /** No footer, and neither Esc nor the scrim closes it (Updating). */
    bare?: boolean;
    tone?: "accent" | "danger";
    title: string;
    text?: string;
    width?: number;
    /** What Enter does, for the hint in the footer. */
    enterLabel?: string;
    /** What Esc does, for the hint in the footer. */
    escLabel?: string;
    onenter?: () => void;
    oncancel?: () => void;
    children?: Snippet;
    buttons?: Snippet;
  } = $props();

  let card: HTMLDivElement;

  function key(e: KeyboardEvent) {
    if (bare) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      oncancel?.();
    } else if (e.key === "Enter" && !(e.target as Element).closest("button, textarea")) {
      e.preventDefault();
      e.stopPropagation();
      onenter?.();
    }
  }

  onMount(() => {
    if (!card.querySelector("input")) card.focus();
  });
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="scrim" onclick={(e) => !bare && e.target === e.currentTarget && oncancel?.()}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div class="dlg" role="dialog" aria-modal="true" aria-label={title} tabindex="-1"
    style:width="{width}px" bind:this={card} onkeydown={key}>
    <div class="bd">
      <div class="tt">
        {#if image}<img class="pic" src={image} alt="" />{:else}<div class="tile {tone}"><Icon name={icon} size={20} /></div>{/if}
        <div class="tx">
          <h2>{title}</h2>
          {#if text}<p>{text}</p>{/if}
        </div>
      </div>
      {#if children}{@render children()}{/if}
    </div>
    {#if !bare}
      <div class="ft">
        <span class="keys"><span class="kbd">Enter</span>{enterLabel}<span class="kbd">Esc</span>{escLabel}</span>
        <span class="grow"></span>
        {@render buttons?.()}
      </div>
    {:else}
      <div class="end"></div>
    {/if}
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: grid;
    place-items: center;
    background: var(--scrim);
    animation: fade 0.14s ease-out;
  }
  @keyframes fade { from { opacity: 0; } }
  .dlg {
    max-width: calc(100vw - 40px);
    max-height: calc(100vh - 40px);
    overflow: auto;
    border-radius: 14px;
    outline: none;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 24px 60px #00000040;
    animation: pop 0.14s ease-out;
  }
  :global([data-theme="dark"]) .dlg {
    box-shadow: inset 0 0 0 1px var(--pill-line), 0 24px 60px #000000c0;
  }
  @keyframes pop { from { opacity: 0; transform: scale(0.97); } }
  @media (prefers-reduced-motion: reduce) { .scrim, .dlg { animation: none; } }
  .bd { padding: 22px 22px 6px; }
  .tt { display: flex; align-items: flex-start; gap: 14px; }
  .tx { min-width: 0; }
  .pic { flex: none; width: 44px; height: 44px; filter: drop-shadow(0 3px 8px #00000026); }
  .end { height: 16px; }
  .tile { display: grid; flex: none; place-items: center; width: 40px; height: 40px; border-radius: 11px; }
  .tile.accent { background: var(--row-icon-selected); color: var(--accent); }
  .tile.danger { background: var(--destroy-tile); color: var(--destroy); }
  h2 { margin: 1px 0 4px; font-size: 15.5px; font-weight: 500; line-height: 1.35; overflow-wrap: anywhere; }
  p { margin: 0; color: var(--ink-dim); line-height: 1.5; }
  .ft {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 16px;
    padding: 16px 16px 16px 22px;
    border-top: 1px solid var(--line);
    background: var(--glass);
  }
  .keys { display: flex; align-items: center; gap: 6px; color: var(--ink-faint); font-size: 12px; }
  .kbd { padding: 1px 6px; border-radius: 5px; box-shadow: inset 0 0 0 1px var(--line); font-size: 11px; }
  .grow { flex: 1; }
</style>
