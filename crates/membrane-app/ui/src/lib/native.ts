// Makes the web view behave like a desktop window rather than a browser page.

export function nativeFeel() {
  // No browser menu: Membrane shows its own where it has one. Text fields keep theirs, for
  // cut, copy and paste.
  window.addEventListener("contextmenu", (e) => {
    const t = e.target as HTMLElement | null;
    if (!t?.closest("input, textarea")) e.preventDefault();
  });
  // No page zoom: the app sets the zoom from the display scale (scale.rs).
  window.addEventListener("wheel", (e) => e.ctrlKey && e.preventDefault(), { passive: false });
  window.addEventListener("keydown", (e) => {
    const ctrl = e.ctrlKey || e.metaKey;
    if (ctrl && ["+", "-", "=", "0", "p", "f", "g", "j", "u"].includes(e.key.toLowerCase())) {
      e.preventDefault();
    }
    // No reload or browser find.
    if (e.key === "F5" || e.key === "F3" || e.key === "F7" || (ctrl && e.key.toLowerCase() === "r")) {
      e.preventDefault();
    }
  });
  // Links, images and selections don't drag out of the window.
  window.addEventListener("dragstart", (e) => e.preventDefault());
}
