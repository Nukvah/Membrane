// Shared by the Settings pages: the values live in SettingsData on the Rust side
// (settings_view.rs reads and applies them).
import { view, call, set } from "../../view.svelte";

/** A SettingsData property. */
export const S = (k: string): any => view["SettingsData." + k];

/** A switch or a choice: applies at once. */
export function put(k: string, v: unknown) {
  set("SettingsData." + k, v);
  call("SettingsData.changed");
}

/** Typing in a field: kept until the field is done. */
export function type(k: string, v: unknown) {
  set("SettingsData." + k, v);
}

/** A field is done: apply it and show every value cleaned up. */
export function commit() {
  call("SettingsData.commit");
}

/** Whether a group (settings_view.rs TILE_WORDS) answers the search, or there is none. */
export function shown(groups: number[]): boolean {
  if (!String(S("search") ?? "").trim()) return true;
  const hits = (S("hits") ?? []) as boolean[];
  return groups.some((g) => hits[g]);
}

/** Open another view of the window (0 the list, 1 settings, 3 statistics). */
export function showView(v: number) {
  set("view", v);
  call("view-changed", v);
}
