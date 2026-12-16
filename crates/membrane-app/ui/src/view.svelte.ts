// The app's view model, as the Rust side keeps it (src/view in the crate).
//
// On start the window asks for every property (`view_all`), then gets only the ones that
// changed (`view` events). Actions go back with `call`, typed text and toggles with `set`.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** Property name (kebab-case, globals as "SettingsData.port") to its value. */
export const view: Record<string, any> = $state({});

/** Runs an action on the app's side ("pause-selected", "SettingsData.commit"…). */
export function call(name: string, ...args: unknown[]): Promise<unknown> {
  return invoke("view_call", { name, args });
}

/** The window changed a two-way property. */
export function set(key: string, value: unknown): Promise<void> {
  view[key] = value;
  return invoke("view_set", { key, value });
}

/** Title bar buttons: "minimize", "toggle-maximize", "close", "drag". */
export function frame(action: string): Promise<void> {
  return invoke("window_frame", { action });
}

/** Requests from the app that only the window can carry out ("focus-list"). */
const asked: Record<string, () => void> = {};
export function onAsk(what: string, f: () => void) {
  asked[what] = f;
}

export async function start(): Promise<void> {
  await listen<Record<string, unknown>>("view", (e) => Object.assign(view, e.payload));
  await listen<string>("view-do", (e) => asked[e.payload]?.());
  Object.assign(view, await invoke<Record<string, unknown>>("view_all"));
}
