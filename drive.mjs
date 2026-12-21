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
for (let v = 1; v <= 3; v++) {
  const pick = (name) => run(ws, `window.__TAURI_INTERNALS__.invoke("view_all").then((v) => window.__TAURI_INTERNALS__.invoke("view_call", { name: "row-pressed", args: [v["torrents"].find((t) => t.name === "${name}").id, false, false] })).then(() => "picked ok")`);
  if (v === 2) { console.log(await pick("Starfall 05")); await sleep(2); mem("other torrent picked"); console.log(await pick("Moonforge Archive")); await sleep(2); mem("picked again"); }
  console.log(await run(ws, pill("Files"))); await sleep(4); mem("files page " + v);
  console.log(await run(ws, `(async () => { const f = [...document.querySelectorAll(".row .chev[aria-label=Expand]")].slice(0, 3); f.forEach((b, i) => setTimeout(() => document.querySelectorAll(".row .chev[aria-label=Expand]")[0]?.click(), i * 400)); await new Promise(r => setTimeout(r, 2000)); const s = document.querySelector(".scroll"); for (let k = 0; k < 60; k++) { s.scrollTop += 400; await new Promise(r => setTimeout(r, 60)); } return document.querySelector(".sum")?.textContent.trim() + " / " + document.querySelectorAll(".row").length + " rows, scrolled to " + s.scrollTop; })()`));
  mem("scrolled " + v);
  if (v === 3) { console.log(await run(ws, pill("Info"))); await sleep(2);
    console.log(await run(ws, `(() => { const b = [...document.querySelectorAll("button, [role=button]")].find((b) => (b.textContent + b.ariaLabel + b.title).includes("iece map")); b?.click(); return b ? "map ok" : "map MISSING"; })()`)); await sleep(6); mem("piece map"); }
  run(ws, pill("Close")); await sleep(4); mem("closed " + v);
  ws.close?.();
  if (v < 3) { spawn(exe, [], { stdio: "ignore" }); await sleep(6); ws = await page(); mem("opened again " + v); }
}
await sleep(62); mem("a minute later");
console.log(log.split("\n").filter((l) => /WARN|ERROR|panic/.test(l)).slice(0, 8).join("\n"));
app.kill(); process.exit(0);
