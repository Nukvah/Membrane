// The Add torrent window: a floating window of its own (view/mod.rs, ADD), on the same view
// model as the main window.
import { mount } from "svelte";
import AddWindow from "./add/AddWindow.svelte";
import "./lib/tokens.css";
import "./lib/base.css";
import { nativeFeel } from "./lib/native";

nativeFeel();
mount(AddWindow, { target: document.getElementById("app")! });
