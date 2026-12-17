// Empty parts of the title bar: `use:dragWindow` on the bar. A press that travels 3 px moves
// the window; a double-click maximizes or restores. Clicks on buttons and fields inside the
// bar are left alone.
import { frame } from "../../view.svelte";

const own = "button, input, textarea, select, a, [role=slider], [data-no-drag]";

export function dragWindow(node: HTMLElement) {
  let start: { x: number; y: number } | null = null;
  const down = (e: PointerEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest(own)) return;
    start = { x: e.clientX, y: e.clientY };
  };
  const move = (e: PointerEvent) => {
    if (!start || !(e.buttons & 1)) return;
    if (Math.abs(e.clientX - start.x) > 3 || Math.abs(e.clientY - start.y) > 3) {
      start = null;
      frame("drag");
    }
  };
  const up = () => (start = null);
  const dbl = (e: MouseEvent) => {
    if (e.button === 0 && !(e.target as HTMLElement).closest(own)) frame("toggle-maximize");
  };
  node.addEventListener("pointerdown", down);
  node.addEventListener("pointermove", move);
  node.addEventListener("pointerup", up);
  node.addEventListener("dblclick", dbl);
  return {
    destroy() {
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("pointermove", move);
      node.removeEventListener("pointerup", up);
      node.removeEventListener("dblclick", dbl);
    },
  };
}
