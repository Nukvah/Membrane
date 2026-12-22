// The Add torrent window in the demo: a page inside the demo's, on the same view model.
import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { mount } from "svelte";
import AddWindow from "../add/AddWindow.svelte";
import "../lib/tokens.css";
import "../lib/base.css";
import { nativeFeel } from "../lib/native";
import type { Demo } from "./app";
import { answer } from "./ipc";

const demo = (window.parent as unknown as { membrane: Demo }).membrane;
mockWindows("add");
mockIPC(answer(demo, () => demo.call("add-cancel", [])), { shouldMockEvents: true });
const send = (changed: Record<string, unknown>) => void emit("view", JSON.parse(JSON.stringify(changed)));
demo.listen(send);
window.addEventListener("pagehide", () => demo.unlisten(send));

nativeFeel();
mount(AddWindow, { target: document.getElementById("app")! });
