import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// Built into dist/, which the Rust build embeds in the program (tauri.conf.json).
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  build: {
    target: ["es2022", "chrome110", "safari16"],
    outDir: "dist",
    emptyOutDir: true,
    // The main window and the floating Add torrent window.
    rollupOptions: { input: { main: "index.html", add: "add.html" } },
  },
});
