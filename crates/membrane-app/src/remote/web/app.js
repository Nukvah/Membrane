// Membrane web interface: signs in, shows the torrent list every two seconds, and sends
// what is pressed. Every POST carries X-Membrane: 1 (the server refuses it otherwise).
"use strict";

const $ = (id) => document.getElementById(id);
let torrents = [];
let selected = new Set();
let filter = "all";
let timer = null;

function api(path, body, raw) {
  const opts = { method: "POST", headers: { "X-Membrane": "1" }, credentials: "same-origin" };
  if (raw) {
    opts.headers["Content-Type"] = "application/x-bittorrent";
    opts.body = raw;
  } else {
    opts.headers["Content-Type"] = "application/json";
    opts.body = JSON.stringify(body || {});
  }
  return fetch(path, opts);
}

// ---- Formatting, as in the window (decimal units) ----

function size(b) {
  if (b < 1e3) return b + " B";
  const units = ["kB", "MB", "GB", "TB"];
  let i = -1;
  do { b /= 1e3; i++; } while (b >= 1e3 && i < units.length - 1);
  return b.toFixed(b < 10 ? 1 : 0) + " " + units[i];
}
const speed = (b) => size(b) + "/s";
function eta(s) {
  if (s == null) return "";
  if (s < 60) return s + " s";
  if (s < 3600) return Math.round(s / 60) + " min";
  if (s < 86400) return Math.floor(s / 3600) + " h " + Math.round((s % 3600) / 60) + " min";
  return Math.floor(s / 86400) + " d " + Math.round((s % 86400) / 3600) + " h";
}
const LABELS = {
  queued: "Queued", checking: "Checking", fetching: "Getting info", downloading: "Downloading",
  seeding: "Seeding", paused: "Paused", stalled: "Stalled", error: "Error",
};

// ---- Signing in ----

function showLogin() {
  stop();
  $("app").hidden = true;
  $("login").hidden = false;
  $("password").focus();
}

$("login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("login-error").textContent = "";
  const res = await api("/api/login", { password: $("password").value }).catch(() => null);
  if (res && res.ok) {
    $("password").value = "";
    start();
  } else {
    $("login-error").textContent = res ? await res.text() : "Can't reach Membrane.";
  }
});

$("logout").addEventListener("click", async () => {
  await api("/api/logout").catch(() => null);
  showLogin();
});

// ---- The list ----

function stop() {
  if (timer) clearInterval(timer);
  timer = null;
}

function start() {
  $("login").hidden = true;
  $("app").hidden = false;
  load();
  stop();
  timer = setInterval(load, 2000);
}

async function load() {
  let res;
  try {
    res = await fetch("/api/state", { credentials: "same-origin", cache: "no-store" });
  } catch {
    $("offline").hidden = false;
    return;
  }
  if (res.status === 401) return showLogin();
  if (!res.ok) { $("offline").hidden = false; return; }
  $("offline").hidden = true;
  const s = await res.json();
  torrents = s.torrents;
  const ids = new Set(torrents.map((t) => t.id));
  selected = new Set([...selected].filter((id) => ids.has(id)));
  $("total-down").textContent = "↓ " + speed(s.down);
  $("total-up").textContent = "↑ " + speed(s.up);
  $("count").textContent = torrents.length === 1 ? "1 torrent" : torrents.length + " torrents";
  $("month").textContent = s.month_cap
    ? size(s.month_used) + " of " + size(s.month_cap) + " this month"
    : size(s.month_used) + " this month";
  $("free").textContent = s.free_space != null ? size(s.free_space) + " free" : "";
  render();
}

function matches(t) {
  switch (filter) {
    case "active": return ["downloading", "seeding", "checking", "fetching", "stalled"].includes(t.status) && (t.down > 0 || t.up > 0 || t.status !== "seeding");
    case "done": return t.size > 0 && t.done >= t.size;
    case "paused": return t.status === "paused" || t.status === "queued";
    default: return true;
  }
}

function render() {
  const list = $("list");
  const shown = torrents.filter(matches);
  // Newest first, like a fresh window.
  shown.sort((a, b) => (b.added || 0) - (a.added || 0) || b.id - a.id);
  const items = shown.map((t) => {
    const li = document.createElement("li");
    li.dataset.id = t.id;
    if (selected.has(t.id)) li.className = "sel";
    const box = document.createElement("input");
    box.type = "checkbox";
    box.checked = selected.has(t.id);
    box.setAttribute("aria-label", "Select " + t.name);
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = t.name;
    name.title = t.name;
    const pill = document.createElement("span");
    pill.className = "pill " + t.status;
    pill.textContent = LABELS[t.status] || t.status;
    const track = document.createElement("div");
    track.className = "bar-track";
    const fill = document.createElement("div");
    const p = t.size > 0 ? t.done / t.size : 0;
    fill.className = "bar-fill" + (p < 1 ? "" : t.status === "seeding" ? " full" : " completed");
    fill.style.width = (p * 100).toFixed(1) + "%";
    track.append(fill);
    const meta = document.createElement("div");
    meta.className = "meta";
    const bits = [];
    if (t.size > 0) bits.push(p >= 1 ? size(t.size) : size(t.done) + " of " + size(t.size) + " · " + Math.floor(p * 100) + "%");
    if (t.down > 0) bits.push("↓ " + speed(t.down));
    if (t.up > 0) bits.push("↑ " + speed(t.up));
    if (t.eta != null && p < 1 && t.status === "downloading") bits.push(eta(t.eta) + " left");
    if (t.peers > 0) bits.push(t.peers + (t.peers === 1 ? " peer" : " peers"));
    for (const b of bits) {
      const span = document.createElement("span");
      span.textContent = b;
      meta.append(span);
    }
    if (t.error) {
      const err = document.createElement("span");
      err.className = "err";
      err.textContent = t.error;
      meta.append(err);
    }
    li.append(box, name, pill, track, meta);
    return li;
  });
  list.replaceChildren(...items);
  $("empty").hidden = torrents.length > 0;
  const picked = torrents.filter((t) => selected.has(t.id));
  $("resume").disabled = !picked.some((t) => t.status === "paused" || t.status === "queued" || t.status === "error");
  $("pause").disabled = !picked.some((t) => t.status !== "paused");
  $("remove").disabled = picked.length === 0;
}

$("list").addEventListener("click", (e) => {
  const li = e.target.closest("li");
  if (!li) return;
  const id = Number(li.dataset.id);
  if (selected.has(id)) selected.delete(id); else selected.add(id);
  render();
});

document.querySelectorAll(".filters button").forEach((b) =>
  b.addEventListener("click", () => {
    filter = b.dataset.filter;
    document.querySelectorAll(".filters button").forEach((x) => x.classList.toggle("on", x === b));
    render();
  })
);

async function command(path, body) {
  await api(path, body).catch(() => null);
  setTimeout(load, 300);
}

$("resume").addEventListener("click", () => command("/api/resume", { ids: [...selected] }));
$("pause").addEventListener("click", () => command("/api/pause", { ids: [...selected] }));

$("remove").addEventListener("click", () => {
  const picked = torrents.filter((t) => selected.has(t.id));
  $("remove-title").textContent = picked.length === 1 ? "Remove “" + picked[0].name + "”?" : "Remove " + picked.length + " torrents?";
  $("remove-files").checked = false;
  $("remove-dialog").showModal();
});
$("remove-dialog").addEventListener("close", () => {
  if ($("remove-dialog").returnValue !== "remove") return;
  const ids = [...selected];
  selected.clear();
  command("/api/remove", { ids, delete_files: $("remove-files").checked });
});

// ---- Adding ----

$("add-open").addEventListener("click", () => {
  $("link").value = "";
  $("file").value = "";
  $("add-error").textContent = "";
  $("add-dialog").showModal();
  $("link").focus();
});
$("add-cancel").addEventListener("click", () => $("add-dialog").close());

$("add-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("add-error").textContent = "";
  const link = $("link").value.trim();
  const files = [...$("file").files];
  if (!link && files.length === 0) {
    $("add-error").textContent = "Paste a link or choose a file.";
    return;
  }
  const failed = [];
  if (link) {
    const res = await api("/api/add", { link }).catch(() => null);
    if (!res || !res.ok) failed.push(res ? await res.text() : "Can't reach Membrane.");
  }
  for (const f of files) {
    const res = await api("/api/add-file", null, await f.arrayBuffer()).catch(() => null);
    if (!res || !res.ok) failed.push(f.name + ": " + (res ? await res.text() : "can't reach Membrane."));
  }
  if (failed.length) {
    $("add-error").textContent = failed.join(" ");
  } else {
    $("add-dialog").close();
  }
  setTimeout(load, 500);
});

// Pause polling while the tab is hidden; catch up when it's back.
document.addEventListener("visibilitychange", () => {
  if ($("app").hidden) return;
  if (document.hidden) stop(); else start();
});

start();
