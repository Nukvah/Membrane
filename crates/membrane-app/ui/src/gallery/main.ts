// The control gallery: every shared control, light and dark side by side, to hold against
// the mockups in docs/design. Only served by `npm run gallery` (not in the built app).
import { mount } from "svelte";
import Gallery from "./Gallery.svelte";
import "../lib/tokens.css";
import "../lib/base.css";

// A long page that scrolls, unlike the app's window.
for (const el of [document.documentElement, document.body, document.getElementById("app")!]) {
  el.style.height = "auto";
  el.style.overflow = "visible";
}

mount(Gallery, { target: document.getElementById("app")! });
