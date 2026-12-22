// The torrent list as list.rs and main.rs make it: filters, sorting, labels and words.
import { FOLDERS } from "./content";
import type { Swarm, Torrent } from "./engine";
import * as f from "./format";

export const host = (url: string) => new URL(url.replace(/^udp:/, "http:")).hostname;
export const pathOf = (folder: string) => FOLDERS.find((x) => x.label === folder)?.path ?? folder;

type Chip = { kind: string; value: string; label: string; private: boolean };

const STATUSES = ["All torrents", "Downloading", "Seeding", "Paused", "Finished"];
const inStatus = (t: Torrent, key: number) =>
  key === 0 || (key === 1 && !t.finished && !t.paused) || (key === 2 && t.status === 2) ||
  (key === 3 && t.paused && !t.finished) || (key === 4 && t.finished) || (key >= 10 && FOLDERS[key - 10]?.label === t.folder);

export class List {
  filter = 0;
  search = "";
  sort = 0;
  rev = false;
  chips: Chip[] = [];
  selected = new Set<number>();
  private anchor = -1;
  shown: Torrent[] = [];

  constructor(private swarm: Swarm) {}

  picked(): Torrent[] {
    return this.shown.filter((t) => this.selected.has(t.id));
  }

  private passes(t: Torrent): boolean {
    const q = this.search.trim().toLowerCase();
    if (q && !t.name.toLowerCase().includes(q)) return false;
    return ["folder", "tracker", "added", "name"].every((kind) => {
      const of = this.chips.filter((c) => c.kind === kind);
      return !of.length || of.some((c) => {
        if (kind === "folder") return t.folder === c.value;
        if (kind === "tracker") return t.trackers.some((x) => host(x.url) === c.value);
        if (kind === "added") return f.daysAgo(t.added) <= [0, 6, 30][Number(c.value)];
        return t.name.toLowerCase().includes(c.value.toLowerCase());
      });
    });
  }

  chip(what: string, value: string) {
    if (what === "clear") this.chips = [];
    else if (what === "remove") this.chips.splice(Number(value), 1);
    else if (what === "chip") {
      const at = value.indexOf(":");
      const [kind, v] = [value.slice(0, at), value.slice(at + 1)];
      const old = this.chips.findIndex((c) => c.kind === kind && c.value === v);
      if (kind === "added") this.chips = this.chips.filter((c) => c.kind !== "added");
      if (old >= 0) this.chips = this.chips.filter((c) => !(c.kind === kind && c.value === v));
      else this.chips.push({
        kind, value: v,
        label: kind === "added" ? ["Added today", "Added this week", "Added this month"][Number(v)] : v,
        private: this.swarm.torrents.some((t) => t.private && kind === "tracker" && host(t.trackers[0]?.url ?? "http://x") === v),
      });
    }
  }

  press(id: number, ctrl: boolean, shift: boolean) {
    const ids = this.shown.map((t) => t.id);
    if (shift && ids.includes(this.anchor)) {
      const [a, b] = [ids.indexOf(this.anchor), ids.indexOf(id)].sort((x, y) => x - y);
      this.selected = new Set(ids.slice(a, b + 1));
      return;
    }
    if (ctrl) {
      if (!this.selected.delete(id)) this.selected.add(id);
    } else this.selected = new Set([id]);
    this.anchor = id;
  }

  private band(t: Torrent): number {
    switch (this.sort) {
      case 0: return t.finished ? 6 : t.status === 1 ? 0 : t.status === 0 ? 4 : 5;
      case 5: return t.finished ? 2 : t.eta !== null ? 0 : 1;
      case 6: return t.down < 1 ? 1 : 0;
      case 7: return t.up < 1 ? 1 : 0;
      case 9: return t.running ? 0 : 1;
    }
    return 0;
  }
  private group(t: Torrent): string {
    const b = this.band(t);
    switch (this.sort) {
      case 0: return b === 6 ? "Finished" : "";
      case 2: {
        const d = f.daysAgo(t.added);
        return d <= 0 ? "Today" : d === 1 ? "Yesterday" : d < 7 ? "Past 7 days" : f.date(t.added, { month: "long", year: "numeric" });
      }
      case 5: return ["", "Not moving: stuck, waiting or paused", "Done"][b];
      case 6: return b ? "Not downloading" : "";
      case 7: return b ? "Not uploading" : "";
      case 9: return b ? "No peers" : "";
    }
    return "";
  }
  private value(t: Torrent): number | string {
    return [-t.up, t.name.toLowerCase(), -t.added, -t.size, -t.progress, t.finished ? -(t.completed ?? 0) : t.eta ?? 1e12, -t.down, -t.up, -t.ratio, -t.peers.length][this.sort];
  }
  private context(t: Torrent): string {
    switch (this.sort) {
      case 2: return `added ${f.stamp(t.added)}`;
      case 3: return f.size(t.size);
      case 4: return t.finished ? `${f.size(t.size)} done` : `${f.size(t.done)} of ${f.size(t.size)}`;
      case 5: return t.finished ? `done ${f.stamp(t.completed)}` : t.eta !== null ? `${f.eta(t.eta)} left` : "";
      case 6: return t.down >= 1 ? `↓ ${f.speed(t.down)}` : "";
      case 7: return t.up >= 1 ? `↑ ${f.speed(t.up)}` : "";
      case 8: return `ratio ${t.ratio.toFixed(2)} · ${f.size(t.uploaded)} sent`;
      case 9: return t.running ? `${t.peers.length} of ${f.plural(Math.max(t.seen, t.peers.length), "peer")}` : "";
    }
    return "";
  }
  private line(t: Torrent): string {
    const skipped = t.files.filter((x) => x.priority === 2).length;
    switch (t.status) {
      case 1: return t.eta === null ? f.speed(t.down) : `${f.speed(t.down)} · ${f.eta(t.eta)} left`;
      case 2: return `Seeding${skipped ? ` ${t.files.length - skipped} of ${t.files.length} files` : ""} · ↑ ${f.speed(t.up)}`;
      case 3: return t.finished ? "Completed" : `Paused · ${f.plural(Math.round(t.seen / 3), "seed")} · ${f.plural(t.seen, "peer")}`;
    }
    return `Waiting in queue · ${f.plural(Math.round(t.seen / 3), "seed")} · ${f.plural(t.seen, "peer")}`;
  }

  props(): Record<string, unknown> {
    const all = this.swarm.torrents;
    const passing = all.filter((t) => this.passes(t));
    this.shown = passing.filter((t) => inStatus(t, this.filter));
    const cmp = (a: Torrent, b: Torrent) => {
      const [x, y] = [this.value(a), this.value(b)];
      return x < y ? -1 : x > y ? 1 : 0;
    };
    // Activity keeps the added order inside a group, so rows don't jump every second.
    this.shown.sort((a, b) => this.band(a) - this.band(b) || (this.sort ? cmp(a, b) * (this.rev ? -1 : 1) : 0) || a.id - b.id);
    for (const id of this.selected) if (!this.shown.some((t) => t.id === id)) this.selected.delete(id);
    const picked = this.picked();
    const view = all.filter((t) => inStatus(t, this.filter));
    const side = (key: number, label: string) => ({ key, label, count: passing.filter((t) => inStatus(t, key)).length });
    const hosts = [...new Set(all.flatMap((t) => t.trackers.map((x) => host(x.url))))];
    const on = (kind: string, value: string) => this.chips.some((c) => c.kind === kind && c.value === value);
    return {
      torrents: this.shown.map((t) => ({
        id: t.id, name: t.name, size: f.size(t.size), progress: t.progress, percent: f.percent(t.progress),
        status: t.status, line: this.line(t), context: this.context(t), group: this.group(t), tone: t.tone,
        eta: t.eta === null ? "" : f.eta(t.eta), peers: t.running ? f.plural(t.peers.length, "peer") : "",
        ratio: t.ratio.toFixed(2), error: "", folder: t.files.length > 1,
        file: t.files.length > 1 ? "" : t.files[0].path, selected: this.selected.has(t.id),
      })),
      "torrent-count": this.shown.length,
      "side-statuses": [...STATUSES.map((l, i) => side(i, l)), side(5, "Errors")].map((s) => (s.key === 5 ? { ...s, count: 0 } : s)),
      "side-folders": FOLDERS.map((x, i) => side(10 + i, x.label)),
      "list-title": this.filter >= 10 ? FOLDERS[this.filter - 10].label : STATUSES[this.filter],
      "list-filters": {
        chips: this.chips.map(({ kind, label, private: p }) => ({ kind, label, private: p })),
        folders: FOLDERS.map((x) => ({ value: x.label, label: x.label, detail: x.path, count: view.filter((t) => t.folder === x.label).length, on: on("folder", x.label), flag: true })),
        trackers: hosts.map((h) => {
          const of = view.filter((t) => t.trackers.some((x) => host(x.url) === h));
          return { value: h, label: h, detail: "", count: of.length, on: on("tracker", h), flag: of.some((t) => t.private) };
        }),
        added: Number(this.chips.find((c) => c.kind === "added")?.value ?? -1),
        "view-count": view.length,
      },
      filter: this.filter, search: this.search, "sort-column": this.sort, "sort-desc": this.rev,
      "one-selected": picked.length === 1,
      "can-resume": picked.some((t) => !t.running), "can-pause": picked.some((t) => !t.paused),
      "can-remove": picked.length > 0, "can-recheck": false, "can-reannounce": picked.some((t) => t.running),
      "total-down": f.speed(all.reduce((n, t) => n + t.down, 0)), "total-up": f.speed(all.reduce((n, t) => n + t.up, 0)),
    };
  }
}
