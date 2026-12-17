// Light, dark or the system's: `Tokens.theme` from Settings › App › Theme
// (0 light, 1 dark, 2 follow the system). Sets data-theme on <html> for tokens.css.
import { view } from "../view.svelte";

const system = window.matchMedia("(prefers-color-scheme: dark)");
let systemDark = $state(system.matches);
system.addEventListener("change", (e) => (systemDark = e.matches));

export function isDark(): boolean {
  const t = view["Tokens.theme"] ?? 2;
  return t === 1 || (t === 2 && systemDark);
}

/** Keeps <html data-theme> in step; call once from the root component. */
export function followTheme() {
  $effect(() => {
    document.documentElement.dataset.theme = isDark() ? "dark" : "light";
  });
}
