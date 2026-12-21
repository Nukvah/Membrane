// Opens the Files page of the big torrent, scrolls, closes the window to the tray, three times.
import { spawn, execFileSync } from "node:child_process";
const exe = process.argv[2], sleep = (s) => new Promise((r) => setTimeout(r, s * 1000));
const app = spawn(exe, [], { env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9222" } });
let log = ""; app.stderr.on("data", (d) => (log += d)); app.stdout.on("data", (d) => (log += d));
const mem = (l) => console.log(l.padEnd(24), (Number(execFileSync("powershell", ["-NoProfile", "-c", `(Get-Process -Id ${app.pid}).PrivateMemorySize64`])) / 1048576).toFixed(1), "MB");
async function page() {
  for (let i = 0; i < 40; i++) {
    try {
      const t = (await (await fetch("http://127.0.0.1:9222/json")).json()).find((t) => t.type === "page");
      if (t) { const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; }); return ws; }
    } catch {}
    await sleep(0.5);
  }
  throw new Error("no page\n" + log.slice(-3000));
}
let n = 0;
const run = (ws, js) => new Promise((r) => { const id = ++n; const t = setTimeout(() => r("no answer"), 8000);
  ws.addEventListener("message", (m) => { const d = JSON.parse(m.data); if (d.id === id) { clearTimeout(t); r(d.result?.result?.value ?? JSON.stringify(d).slice(0, 300)); } });
  ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression: js, awaitPromise: true, returnByValue: true } })); });
const pill = (label) => `(() => { const b = [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)} || b.ariaLabel === ${JSON.stringify(label)}); b?.click(); return ${JSON.stringify(label)} + (b ? " ok" : " MISSING"); })()`;
await sleep(6);
let ws = await page();
console.log(await run(ws, pill("Skip"))); await sleep(2);
console.log(await run(ws, `window.__TAURI_INTERNALS__.invoke("view_all").then(v => { const i = v["torrents"].findIndex(t => t.name === "Moonforge Archive"); window.__TAURI_INTERNALS__.invoke("view_call", { name: "row-pressed", args: [v["torrents"][i].id, false, false] }); return "torrents " + v["torrents"].length + " picked " + i; })`));
await sleep(2); mem("start");
for (let v = 1; v <= 3; v++) {
  console.log(await run(ws, pill("Files"))); await sleep(4); mem("files page " + v);
  console.log(await run(ws, `(async () => { const f = [...document.querySelectorAll(".row .chev[aria-label=Expand]")].slice(0, 3); f.forEach((b, i) => setTimeout(() => document.querySelectorAll(".row .chev[aria-label=Expand]")[0]?.click(), i * 400)); await new Promise(r => setTimeout(r, 2000)); const s = document.querySelector(".scroll"); for (let k = 0; k < 60; k++) { s.scrollTop += 400; await new Promise(r => setTimeout(r, 60)); } return document.querySelector(".sum")?.textContent.trim() + " / " + document.querySelectorAll(".row").length + " rows, scrolled to " + s.scrollTop; })()`));
  mem("scrolled " + v);
  run(ws, pill("Close")); await sleep(4); mem("closed " + v);
  ws.close?.();
  if (v < 3) { spawn(exe, [], { stdio: "ignore" }); await sleep(6); ws = await page(); mem("opened again " + v); }
}
await sleep(62); mem("a minute later");
console.log(log.split("\n").filter((l) => /WARN|ERROR|panic/.test(l)).slice(0, 8).join("\n"));
app.kill(); process.exit(0);
