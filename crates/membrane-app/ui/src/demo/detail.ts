// The selected torrent's pages, as detail_view.rs, tree.rs and piece_map.rs fill them.
import flagsUrl from "../../../data/flags.bin?url";
import type { File, Peer, Torrent } from "./engine";
import * as f from "./format";
import { pathOf } from "./list";

/** The app's own flags (data/README.md): "MBFL1", a count, then code, place and length of each PNG. */
const flags = new Map<string, string>();
export async function loadFlags() {
  const buf = await (await fetch(flagsUrl)).arrayBuffer();
  const v = new DataView(buf);
  for (let i = 0, n = v.getUint16(5, true); i < n; i++) {
    const at = 7 + i * 10;
    const png = new Uint8Array(buf, v.getUint32(at + 2, true), v.getUint32(at + 6, true));
    flags.set(String.fromCharCode(v.getUint8(at), v.getUint8(at + 1)), "data:image/png;base64," + btoa(String.fromCharCode(...png)));
  }
}
const flag = (c: string) => flags.get(c) ?? "";

/** A line of the file tree: a file, or a folder with the files in it. */
export type Line = { path: string; name: string; depth: number; folder: boolean; files: File[] };

/** The lines of a file tree, folders first as they come, without what closed folders hold. */
export function tree(files: File[], closed: Set<string>, query: string, sort = 0, desc = false, have: (f: File) => number = () => 0): Line[] {
  const q = query.trim().toLowerCase();
  if (q || sort) {
    const by = [(x: File) => x.path.toLowerCase(), (x: File) => x.size, have, (x: File) => [1, 2, 4, 3, 0][x.priority]][sort];
    const out = files.filter((x) => x.path.toLowerCase().includes(q));
    if (sort) out.sort((a, b) => (by(a) < by(b) ? -1 : by(a) > by(b) ? 1 : 0) * (desc ? -1 : 1));
    return out.map((x) => ({ path: x.path, name: x.path.split("/").pop()!, depth: 0, folder: false, files: [x] }));
  }
  const out: Line[] = [];
  const seen = new Set<string>();
  for (const x of files) {
    const parts = x.path.split("/");
    let hidden = false;
    for (let d = 0; d < parts.length - 1; d++) {
      const path = parts.slice(0, d + 1).join("/");
      if (!hidden && !seen.has(path)) {
        seen.add(path);
        out.push({ path, name: parts[d], depth: d, folder: true, files: files.filter((y) => y.path.startsWith(path + "/")) });
      }
      hidden ||= closed.has(path);
    }
    if (!hidden) out.push({ path: x.path, name: parts[parts.length - 1], depth: parts.length - 1, folder: false, files: [x] });
  }
  return out;
}
/** 0 none, 1 all, 2 some: the checkbox of a line; and its priority, 3 for a mix. */
export function marks(l: Line): { checked: number; priority: number } {
  const on = l.files.filter((x) => x.priority !== 2).length;
  const p = l.files[0].priority;
  return { checked: on === 0 ? 0 : on === l.files.length ? 1 : 2, priority: l.files.every((x) => x.priority === p) ? p : 3 };
}
export function setPriority(files: File[], p: number) {
  for (const x of files) x.priority = p;
}

export class Pages {
  tab = 0;
  closed = new Set<string>();
  query = "";
  fileSort = 0;
  fileDesc = false;
  pickedFiles = new Set<string>();
  private fileAnchor = 0;
  peerSort = 0;
  peerDesc = true;
  country = -1;
  trackerSort = 0;
  trackerDesc = false;
  span = 60;
  folded = false;
  chart = { w: 400, h: 132 };
  window = { from: 0, span: 0, perRow: 0 };
  lines: Line[] = [];
  private of = -1;

  /** Another torrent is looked at: its pages start afresh. */
  look(t: Torrent | undefined) {
    if ((t?.id ?? -1) === this.of) return;
    this.of = t?.id ?? -1;
    this.closed.clear();
    this.pickedFiles.clear();
    this.query = "";
    this.country = -1;
  }

  pickedLines(): Line[] {
    return this.lines.filter((l) => this.pickedFiles.has(l.path));
  }
  pressFile(i: number, ctrl: boolean, shift: boolean) {
    const path = this.lines[i]?.path;
    if (path === undefined) return;
    if (shift) {
      const [a, b] = [this.fileAnchor, i].sort((x, y) => x - y);
      this.pickedFiles = new Set(this.lines.slice(a, b + 1).map((l) => l.path));
      return;
    }
    if (ctrl) {
      if (!this.pickedFiles.delete(path)) this.pickedFiles.add(path);
    } else this.pickedFiles = this.pickedFiles.size === 1 && this.pickedFiles.has(path) ? new Set() : new Set([path]);
    this.fileAnchor = i;
  }

  props(t: Torrent | undefined): Record<string, unknown> {
    this.look(t);
    if (!t) return { "DetailData.live": false };
    const out = { ...this.head(t), ...this.info(t) };
    if (this.tab === 1) Object.assign(out, this.trackers(t));
    if (this.tab === 2) Object.assign(out, this.peers(t));
    if (this.tab === 3) Object.assign(out, this.files(t));
    if (this.tab === 4) Object.assign(out, this.pieces(t));
    return Object.fromEntries(Object.entries(out).map(([k, v]) => ["DetailData." + k, v]));
  }

  private head(t: Torrent) {
    const of = `${f.size(t.done)} of ${f.size(t.size)}`;
    const [big, line] =
      t.status === 2 ? ["Seeding", `ratio ${t.ratio.toFixed(2)} · ↑ ${f.speed(t.up)}`]
      : t.finished ? ["Completed", `${f.size(t.size)} · finished ${f.stamp(t.completed)}`]
      : t.status === 1 ? [f.percent(t.progress), t.eta === null ? of : `${of} · ${f.eta(t.eta)} left`]
      : t.status === 0 ? ["Queued", `Waiting in queue · ${of}`]
      : [f.percent(t.progress), `Paused · ${of}`];
    return { live: t.running, "head-progress": t.progress, "head-tone": t.tone, "head-big": big, "head-line": line, "swarm-folded": this.folded };
  }

  private info(t: Torrent) {
    const cells = Math.min(672, t.pieces.length);
    const dots = Array.from({ length: cells }, (_, i) => {
      const from = Math.floor((i * t.pieces.length) / cells);
      const part = t.pieces.subarray(from, Math.max(from + 1, Math.floor(((i + 1) * t.pieces.length) / cells)));
      const have = part.filter((s) => s === 1).length / part.length;
      return { state: have === 1 ? 1 : part.includes(2) && t.status === 1 ? 3 : have > 0 ? 4 : 0, fill: have };
    });
    const per = t.pieces.length / cells;
    const skipped = t.files.filter((x) => x.priority === 2).length;
    const count = `${f.num(t.have)} of ${f.num(t.pieces.length)}`;
    const copies = t.peers.reduce((n, p) => n + p.has, 0);
    return {
      dots, "pieces-summary": count, "speed-span": this.span, ...this.speed(t),
      info: {
        percent: f.percent(t.progress), done: `${f.size(t.done)} of ${f.size(t.size)}`,
        down: f.speed(t.down), up: f.speed(t.up), "down-idle": t.down < 1, "up-idle": t.up < 1,
        left: t.eta !== null ? `${f.eta(t.eta)} left` : ["queued", "", "seeding", t.finished ? "completed" : "paused"][t.status],
        size: t.files.length === 1 ? f.size(t.size) : `${f.size(t.size)} · ${t.files.length} files${skipped ? `, ${skipped} skipped` : ""}`,
        uploaded: f.size(t.uploaded), ratio: t.ratio.toFixed(2),
        peers: t.running ? `${t.peers.length} connected of ${Math.max(t.seen, t.peers.length)}` : "–", "peers-live": t.running ? t.peers.length : 0,
        availability: t.running ? `${(copies + t.progress).toFixed(1)} copies` : "–",
        pieces: `${count} · ${f.size(t.pieceLen)} each`, added: f.stamp(t.added), completed: f.stamp(t.completed),
        save: pathOf(t.folder), private: t.private ? "Yes" : "No", hash: t.hash, "hash-v2": t.version === "v1" ? "" : t.hashV2,
        version: t.version, "map-note": per > 1 ? `1 square ≈ ${Math.max(1, Math.round(per))} pieces` : `${t.pieces.length} pieces`,
      },
    };
  }

  private speed(t: Torrent) {
    const { w, h } = this.chart;
    const all = t.history.slice(-this.span);
    const step = Math.max(1, Math.floor(this.span / 60));
    const points: [number, number][] = [];
    for (let i = all.length; i > 0; i -= step) {
      const part = all.slice(Math.max(0, i - step), i);
      points.unshift([0, 1].map((k) => part.reduce((n, x) => n + x[k], 0) / part.length) as [number, number]);
    }
    const peak = Math.max(2e4, ...points.flat()) * 1.15;
    const slots = Math.floor(this.span / step) - 1;
    const line = (k: 0 | 1) => points.map((p, i) => `${i ? "L" : "M"}${(w - ((points.length - 1 - i) * w) / slots).toFixed(1)} ${(h - (p[k] / peak) * h).toFixed(1)}`).join("");
    const down = line(0);
    const left = (w - ((points.length - 1) * w) / slots).toFixed(1);
    return {
      "down-line": down, "down-area": points.length ? `${down}L${w} ${h}L${left} ${h}Z` : "", "up-line": line(1),
      "down-limit-line": "", "up-limit-line": "",
    };
  }

  private trackers(t: Torrent) {
    const key = [(x: (typeof t.trackers)[0]) => x.status, (x: (typeof t.trackers)[0]) => -x.peers, (x: (typeof t.trackers)[0]) => -x.seeds, (x: (typeof t.trackers)[0]) => -x.leeches, (x: (typeof t.trackers)[0]) => x.next, (x: (typeof t.trackers)[0]) => x.url][this.trackerSort];
    const list = [...t.trackers].sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0) * (this.trackerDesc ? -1 : 1));
    const parts = (url: string) => {
      const m = /^(\w+:\/\/)([^:/]+)(.*)$/.exec(url) ?? ["", "", url, ""];
      return { url, scheme: m[1], host: m[2], rest: m[3] };
    };
    const ok = t.trackers.filter((x) => x.status === 1);
    const bad = t.trackers.filter((x) => x.status > 1).length;
    const via = (s: string) => t.peers.filter((p) => p.source === s).length;
    const source = (title: string, n: number, extra: string) => {
      const off = t.private;
      return { title, state: off ? "Off for private torrents" : t.running ? "On" : "Stopped", on: !off && t.running, found: off || !t.running ? "" : String(n * 3), connected: off || !t.running ? "" : String(n), extra: off ? "" : extra, scrape: "" };
    };
    return {
      "tracker-sort": this.trackerSort, "tracker-desc": this.trackerDesc,
      "tracker-head": f.plural(t.trackers.length, "tracker"),
      "tracker-note": !t.running ? "Torrent paused, asked again when it starts"
        : [`${ok.length} working`, bad ? `${bad} failing` : "", `${ok.reduce((n, x) => n + x.peers, 0)} peers handed out`].filter(Boolean).join(" · "),
      trackers: list.map((x) => ({
        ...parts(x.url), status: t.running ? x.status : 4, label: t.running ? x.label : "Stopped",
        seeds: x.seeds ? String(x.seeds) : "", leeches: x.leeches ? String(x.leeches) : "", peers: x.peers ? String(x.peers) : "",
        next: t.running ? f.eta(x.next) : "",
      })),
      "web-seeds": t.webSeeds.map((u) => {
        const p = t.peers.find((x) => x.web && u.includes(x.address));
        return { ...parts(u), status: !t.running || t.finished ? 4 : p ? 1 : 0, label: !t.running ? "Paused" : t.finished ? "Not needed, download done" : p ? (p.down ? "Downloading" : "Connected, idle") : "Connecting…", got: p ? f.size(p.got) : "", speed: p?.down ? f.speed(p.down) : "" };
      }),
      sources: [source("DHT", via("DHT"), "312 nodes"), source("Peer exchange", via("PEX"), ""), source("Local network", 0, "")],
    };
  }

  private peers(t: Torrent) {
    const live = t.running ? t.peers : [];
    const count = new Map<string, number>();
    for (const p of live) if (!p.web) count.set(p.country, (count.get(p.country) ?? 0) + 1);
    const chips = [...count].sort((a, b) => b[1] - a[1]).map(([code, n]) => ({ code, count: n, flag: flag(code) }));
    const by: ((p: Peer) => number | string)[] = [(p) => p.down, (p) => p.up, (p) => p.has, (p) => p.client, (p) => p.country, (p) => p.address, (p) => p.source, (p) => p.got + p.sent];
    const key = by[this.peerSort];
    const code = chips[this.country]?.code;
    const list = live.filter((p) => !code || p.country === code)
      .sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0) * (this.peerDesc ? -1 : 1));
    const sending = live.filter((p) => p.down >= 1).length;
    const seeds = live.filter((p) => p.has >= 1).length;
    return {
      "peer-sort": this.peerSort, "peer-desc": this.peerDesc, "country-filter": this.country,
      countries: chips.slice(0, 6), "more-countries": chips.slice(6), "more-count": chips.slice(6).length,
      "peer-head": f.plural(live.length, "peer"),
      "peer-note": t.running ? [`of ${Math.max(t.seen, live.length)} seen`, sending ? `${sending} sending to you` : "", seeds ? f.plural(seeds, "seed") : ""].filter(Boolean).join(" · ") : "Not running",
      peers: list.map((p) => ({
        flag: flag(p.country), country: p.country, address: p.address, transport: p.web ? "HTTPS" : `${p.utp ? "uTP" : "TCP"} · encrypted`,
        client: p.client, source: p.source, incoming: p.incoming, progress: p.has, has: f.percent(p.has), seed: p.has >= 1,
        down: f.speed(p.down), up: f.speed(p.up), "down-total": f.size(p.got), "up-total": f.size(p.sent),
        "down-idle": p.down < 1, "up-idle": p.up < 1, idle: p.down < 1 && p.up < 1, "down-rate": p.down, "up-rate": p.up,
        "response-ms": p.ms, response: `${p.ms} ms`, web: p.web,
      })),
    };
  }

  private files(t: Torrent) {
    const have = (x: File) => t.haveOf(x);
    this.lines = tree(t.files, this.closed, this.query, this.fileSort, this.fileDesc, have);
    const picked = this.pickedLines();
    const skipped = t.files.filter((x) => x.priority === 2).length;
    const max = t.files.filter((x) => x.priority === 4 && have(x) < 1).length;
    return {
      "file-head": f.plural(t.files.length, "file"),
      "file-note": [f.size(t.size), skipped ? `${skipped} skipped` : "", `${f.percent(t.progress)} done`, max ? `${max} on Max, the rest wait` : ""].filter(Boolean).join(" · "),
      "file-query": this.query, "file-matches": this.query ? f.plural(this.lines.length, "match", "matches") : "",
      "file-sort": this.fileSort, "file-desc": this.fileDesc,
      files: this.lines.map((l) => {
        const size = l.files.reduce((n, x) => n + x.size, 0);
        const done = l.files.reduce((n, x) => n + x.size * have(x), 0) / size;
        return {
          depth: l.depth, name: l.name, folder: l.folder, expanded: !this.closed.has(l.path), size: f.size(size), percent: f.percent(done),
          progress: done, complete: done >= 1, selected: this.pickedFiles.has(l.path), icon: "", "has-icon": false, from: "", ...marks(l),
        };
      }),
      "files-from": 0, "files-total": this.lines.length, "files-picked": picked.length, "file-single": picked.length === 1 && !picked[0].folder,
    };
  }

  private pieces(t: Torrent) {
    const { from, span, perRow } = this.window;
    const [HEAD, PITCH, GAP] = [36, 12, 6];
    const wanted = new Uint8Array(t.pieces.length);
    for (const x of t.files) if (x.priority !== 2) wanted.fill(1, x.first, x.last + 1);
    let y = 0;
    const files = t.files.map((x) => {
      const count = x.last - x.first + 1;
      const at = y;
      y += HEAD + GAP + Math.ceil(count / Math.max(1, perRow)) * PITCH;
      return { name: x.path, size: f.size(x.size), first: x.first, count, skipped: x.priority === 2, percent: Math.floor(t.haveOf(x) * 100), y: at, end: y };
    });
    const arriving = t.status === 1 ? t.pieces.filter((s) => s === 2).length : 0;
    const states = Array.from(t.pieces, (s, p) => (s === 1 ? "1" : !wanted[p] ? "4" : s === 2 && t.status === 1 ? "2" : "0")).join("");
    const seeds = t.running ? t.peers.filter((p) => p.has >= 1).length : 0;
    const rest = t.running ? t.peers.filter((p) => p.has < 1) : [];
    const has = Array.from(t.pieces, (_, p) => String.fromCharCode(48 + Math.min(74, seeds + rest.filter((x, i) => ((p * 7919 + i * 104729) % 1000) / 1000 < x.has).length))).join("");
    return {
      "piece-head": `${f.num(t.have)} of ${f.num(wanted.reduce((n, x) => n + x, 0))} pieces`,
      "piece-note": [`${f.size(t.pieceLen)} each`, arriving ? `${arriving} arriving now` : ""].filter(Boolean).join(" · "),
      "piece-map": perRow
        ? { files: files.filter((x) => x.end >= from && x.y <= from + span), first: 0, states, peers: has, "per-row": perRow, height: y }
        : { files: [], first: 0, states: "", peers: "", "per-row": 0, height: 0 },
    };
  }
}
