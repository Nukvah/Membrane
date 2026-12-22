// The demo: the app's own window in a web page, on made-up torrents (npm run demo). The page
// takes the place of the Rust side by answering the window's calls (Tauri's mocks).
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { mount } from "svelte";
import "../lib/tokens.css";
import "../lib/base.css";
import "./demo.css";
import { nativeFeel } from "../lib/native";
import { Demo } from "./app";
import { loadFlags } from "./detail";
import { answer } from "./ipc";

mockWindows("main");
const demo = new Demo();
(window as { membrane?: Demo }).membrane = demo;

const add = document.getElementById("add")!;
let open = false;
demo.listen((changed) => {
  emit("view", changed);
  const want = "add-open" in changed ? !!changed["add-open"] : open;
  if (want !== open) {
    open = want;
    // A window of its own in the app; here a page inside this one.
    add.replaceChildren(...(want ? [Object.assign(document.createElement("iframe"), { src: "add.html", title: "Add torrent" })] : []));
    add.hidden = !want;
  }
});
mockIPC(answer(demo, () => {}), { shouldMockEvents: true });

nativeFeel();
await Promise.all([loadFlags().catch(() => {}), document.fonts.ready]);
const { default: App } = await import("../App.svelte");
mount(App, { target: document.getElementById("app")! });
