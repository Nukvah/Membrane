<!-- A menu over the window: under `anchor` (a dropdown) or at `at` (a context menu, where
     the pointer is). Closes on a pick, Esc, a click outside, or the window losing focus.
     Arrow keys move, Enter picks. -->
<script lang="ts" module>
  import type { IconName } from "../icons";

  export type MenuItem = {
    label: string;
    icon?: IconName;
    /** The current choice, in medium weight. */
    strong?: boolean;
    danger?: boolean;
    disabled?: boolean;
    /** A hairline above this item. */
    separator?: boolean;
  };
</script>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import Icon from "./Icon.svelte";

  let {
    items,
    anchor,
    at,
    width,
    onpick,
    onclose,
  }: {
    items: MenuItem[];
    anchor?: HTMLElement;
    at?: { x: number; y: number };
    width?: number;
    onpick: (i: number) => void;
    onclose: () => void;
  } = $props();

  let menu: HTMLDivElement;
  let x = $state(0);
  let y = $state(0);

  async function place() {
    await tick();
    const m = menu.getBoundingClientRect();
    let px: number, py: number;
    if (anchor) {
      const a = anchor.getBoundingClientRect();
      px = a.left;
      py = a.bottom + 4;
      if (py + m.height > window.innerHeight - 6) py = a.top - m.height - 4;
    } else {
      px = at?.x ?? 0;
      py = at?.y ?? 0;
      if (py + m.height > window.innerHeight - 6) py -= m.height;
    }
    x = Math.max(6, Math.min(px, window.innerWidth - m.width - 6));
    y = Math.max(6, py);
    // Keys work at once; the first arrow press picks the first item.
    menu.focus();
  }

  onMount(() => {
    place();
    const outside = (e: PointerEvent) => {
      if (!menu.contains(e.target as Node) && !anchor?.contains(e.target as Node)) onclose();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("blur", onclose);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("blur", onclose);
    };
  });

  function key(e: KeyboardEvent) {
    const buttons = [...menu.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    const i = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape") {
      e.preventDefault();
      onclose();
      anchor?.focus();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = buttons.length;
      buttons[(i + (e.key === "ArrowDown" ? 1 : n - 1)) % n]?.focus();
    } else if (e.key === "Tab") {
      onclose();
    }
  }
</script>

<!-- svelte-ignore a11y_interactive_supports_focus -->
<div
  bind:this={menu}
  class="menu"
  role="menu"
  tabindex="-1"
  style:left="{x}px"
  style:top="{y}px"
  style:width={width ? `${width}px` : undefined}
  onkeydown={key}
>
  {#each items as item, i}
    {#if item.separator}<div class="sep"></div>{/if}
    <button
      role="menuitem"
      class:strong={item.strong}
      class:danger={item.danger}
      disabled={item.disabled}
      onclick={() => {
        onpick(i);
        onclose();
      }}
    >
      {#if item.icon}<Icon name={item.icon} size={15} />{/if}
      {item.label}
    </button>
  {/each}
</div>

<style>
  .menu:focus-visible { outline: none; }
  .menu {
    position: fixed;
    z-index: 900;
    min-width: 96px;
    padding: 4px;
    border: 1px solid var(--dialog-line);
    border-radius: 8px;
    background: var(--glass);
    -webkit-backdrop-filter: blur(20px) saturate(1.5);
    backdrop-filter: blur(20px) saturate(1.5);
    box-shadow: 0 4px 14px var(--shadow);
  }
  button {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 100%;
    height: 28px;
    padding: 0 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--ink);
    font-size: 13px;
    font-weight: 300;
    text-align: left;
    white-space: nowrap;
  }
  button :global(svg) { color: var(--icon); }
  button:hover:not(:disabled), button:focus-visible { background: var(--field); outline: none; }
  button:disabled { color: var(--ink-faint); }
  .strong { font-weight: 500; }
  .danger, .danger :global(svg) { color: var(--danger); }
  .sep { height: 1px; margin: 4px 6px; background: var(--line); }
</style>
