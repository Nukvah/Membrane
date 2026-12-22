// Opens the Files page of the big torrent, scrolls, closes the window to the tray, three times.
import { spawn, execFileSync } from "node:child_process";
const exe = process.argv[2], sleep = (s) => new Promise((r) => setTimeout(r, s * 1000));
const app = spawn(exe, []);
let log = ""; app.stderr.on("data", (d) => (log += d)); app.stdout.on("data", (d) => (log += d));
const mem = (l) => console.log(l.padEnd(24), (Number(execFileSync("powershell", ["-NoProfile", "-c", `(Get-Process -Id ${app.pid}).PrivateMemorySize64`])) / 1048576).toFixed(1), "MB");
async function page() {
  for (let i = 0; i < 60; i++) {
    try {
      const t = (await (await fetch("http://127.0.0.1:9222/json")).json()).find((t) => t.type === "page");
      if (t) { const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; }); return ws; }
    } catch {}
    await sleep(0.5);
  }
  throw new Error("no page\n" + log.slice(-600));
}
let n = 0;
const run = (ws, js) => new Promise((r) => { const id = ++n; const t = setTimeout(() => r("no answer"), 8000);
  ws.addEventListener("message", (m) => { const d = JSON.parse(m.data); if (d.id === id) { clearTimeout(t); r(d.result?.result?.value ?? JSON.stringify(d).slice(0, 300)); } });
  ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression: js, awaitPromise: true, returnByValue: true } })); });
const pill = (label) => `(() => { const b = [...document.querySelectorAll("button")].find((b) => b.textContent.trim() === ${JSON.stringify(label)} || b.ariaLabel === ${JSON.stringify(label)}); b?.click(); return ${JSON.stringify(label)} + (b ? " ok" : " MISSING"); })()`;
await sleep(6);
let ws = await page();
for (let i = 0; i < 30; i++) { const r = await run(ws, pill("Skip")); if (r.endsWith("ok")) { console.log(r); break; } await sleep(1); }
await sleep(3);
console.log(await run(ws, `window.__TAURI_INTERNALS__.invoke("view_all").then(async v => { const t = v["torrents"].find(t => t.name === "Moonforge Archive"); const r = await window.__TAURI_INTERNALS__.invoke("view_call", { name: "row-pressed", args: [t.id, false, false] }).catch((e) => "failed: " + e); return "torrents " + v["torrents"].length + " picked " + JSON.stringify(t).slice(0, 200) + " " + r; })`));
await sleep(2);
if (String(await run(ws, `[...document.querySelectorAll("button")].some((b) => b.textContent.trim() === "Files")`)) !== "true")
  console.log(await run(ws, `(async () => { const s = document.querySelector(".scroll") ?? document.scrollingElement; for (let k = 0; k < 40; k++) { const r = [...document.querySelectorAll(".row")].find((r) => r.textContent.includes("Moonforge Archive")); if (r) { r.click(); return "clicked the row"; } for (const e of document.querySelectorAll("*")) if (e.scrollHeight > e.clientHeight + 50 && getComputedStyle(e).overflowY === "auto") e.scrollTop += 400; await new Promise((r) => setTimeout(r, 100)); } return "row not found"; })()`));
await sleep(2);
console.log("torrents buttons:", await run(ws, `[...document.querySelectorAll("button")].map((b) => b.textContent.trim() || b.ariaLabel).join("|").slice(0, 900) + " url " + location.href`));
await sleep(2); mem("start");
const web = (l) => console.log(l.padEnd(24), execFileSync("powershell", ["-NoProfile", "-c", `[math]::Round((Get-Process msedgewebview2 | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB, 1)`]).toString().trim(), "MB in the web view");
const clickMap = `(() => { const b = [...document.querySelectorAll("button")].find((b) => (b.ariaLabel ?? "").includes("piece map")); b?.click(); return b ? "map ok" : "map MISSING"; })()`;
const facts = `(async () => { const v = await window.__TAURI_INTERNALS__.invoke("view_all"); const m = v["DetailData.piece-map"]; const c = document.querySelector("canvas"); const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data; let drawn = 0; for (let k = 3; k < d.length; k += 4) if (d[k]) drawn++; const s = document.querySelector(".scroll"); return JSON.stringify({ files: (m?.files ?? v["DetailData.piece-files"]).length, kB: Math.round(JSON.stringify(m ?? [v["DetailData.piece-files"], v["DetailData.piece-states"], v["DetailData.piece-peers"]]).length / 1024), height: s.scrollHeight, at: s.scrollTop, drawn, sum: document.querySelector(".sum")?.textContent.trim().slice(0, 60) }); })()`;
web("start");
for (let v = 1; v <= 2; v++) {
  console.log(await run(ws, pill("Files"))); await sleep(4); mem("files page " + v); web("files page " + v);
  console.log(await run(ws, pill("Info"))); await sleep(2);
  console.log(await run(ws, clickMap)); await sleep(5); mem("piece map " + v); web("piece map " + v); console.log(await run(ws, facts));
  console.log(await run(ws, `(async () => { const s = document.querySelector(".scroll"); for (let k = 0; k < 60; k++) { s.scrollTop += 700; await new Promise(r => setTimeout(r, 60)); } s.scrollTop = s.scrollHeight / 2; return "scrolled"; })()`));
  await sleep(3); mem("map scrolled " + v); web("map scrolled " + v); console.log(await run(ws, facts));
  run(ws, pill("Close")); await sleep(4); mem("closed " + v);
  ws.close?.();
  if (v < 2) { spawn(exe, [], { stdio: "ignore" }); await sleep(6); ws = await page(); mem("opened again " + v); }
}
await sleep(62); mem("a minute later");
console.log(log.split("\n").filter((l) => /WARN|ERROR|panic/.test(l)).slice(0, 8).join("\n"));
app.kill(); process.exit(0);
