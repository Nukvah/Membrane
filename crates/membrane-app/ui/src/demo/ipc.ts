// The commands the window sends to the Rust side (view.svelte.ts), answered by the demo.
import type { Demo } from "./app";

export function answer(demo: Demo, close: () => void) {
  return (cmd: string, payload?: unknown): unknown => {
    const p = (payload ?? {}) as { name: string; args: unknown[]; key: string; value: unknown; action: string };
    // Copies, as between the app's processes: neither side sees the other's objects change.
    const copy = (v: unknown) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
    if (cmd === "view_all") return demo.all();
    if (cmd === "view_call") return copy(demo.call(p.name, copy(p.args)));
    if (cmd === "view_set") return demo.set(p.key, copy(p.value));
    if (cmd === "window_frame" && p.action === "close") close();
    return null;
  };
}
