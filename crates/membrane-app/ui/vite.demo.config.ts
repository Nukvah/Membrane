import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

const at = (p: string) => fileURLToPath(new URL(p, import.meta.url));

// The demo page (README.md links it): the app's window on made-up torrents, built into
// demo-dist/ for GitHub Pages. Not part of the program.
export default defineConfig({
  root: "demo",
  base: "./",
  publicDir: at("public"),
  resolve: { alias: { "/src": at("src") } },
  plugins: [svelte({ configFile: at("svelte.config.js") })],
  server: { fs: { allow: [at("../../..")] } },
  build: {
    target: ["es2022", "chrome110", "safari16"],
    outDir: at("demo-dist"),
    emptyOutDir: true,
    rollupOptions: { input: { index: at("demo/index.html"), add: at("demo/add.html") } },
  },
});
