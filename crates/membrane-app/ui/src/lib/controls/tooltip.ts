// A small tooltip after the pointer rests on an element for a moment: `use:tooltip={"Pause"}`.
// One shared bubble, placed under the element (above it near the window's bottom).

let bubble: HTMLDivElement | null = null;

function show(anchor: HTMLElement, text: string) {
  if (!bubble) {
    bubble = document.createElement("div");
    bubble.className = "tooltip";
    bubble.setAttribute("role", "tooltip");
    document.body.append(bubble);
  }
  bubble.textContent = text;
  bubble.style.display = "block";
  const a = anchor.getBoundingClientRect();
  const b = bubble.getBoundingClientRect();
  let x = a.left + a.width / 2 - b.width / 2;
  x = Math.max(6, Math.min(x, window.innerWidth - b.width - 6));
  let y = a.bottom + 6;
  if (y + b.height > window.innerHeight - 6) y = a.top - b.height - 6;
  bubble.style.left = `${x}px`;
  bubble.style.top = `${y}px`;
}

function hide() {
  if (bubble) bubble.style.display = "none";
}

export function tooltip(node: HTMLElement, text: string | undefined) {
  let current = text;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const enter = () => {
    if (!current) return;
    timer = setTimeout(() => show(node, current!), 600);
  };
  const leave = () => {
    clearTimeout(timer);
    hide();
  };
  node.addEventListener("pointerenter", enter);
  node.addEventListener("pointerleave", leave);
  node.addEventListener("pointerdown", leave);
  return {
    update(t: string | undefined) {
      current = t;
    },
    destroy() {
      leave();
      node.removeEventListener("pointerenter", enter);
      node.removeEventListener("pointerleave", leave);
      node.removeEventListener("pointerdown", leave);
    },
  };
}
