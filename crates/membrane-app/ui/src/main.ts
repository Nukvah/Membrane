import { mount } from "svelte";
import App from "./App.svelte";
import "./lib/tokens.css";
import "./lib/base.css";
import { nativeFeel } from "./lib/native";

nativeFeel();
mount(App, { target: document.getElementById("app")! });
