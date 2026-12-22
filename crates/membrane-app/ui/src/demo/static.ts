// The demo's other pages: Statistics, Feeds, Watched folders and Settings, with made-up numbers.
import { DAY, FEEDS, FOLDERS, ITEMS } from "./content";
import type { Swarm } from "./engine";
import * as f from "./format";
import pkg from "../../package.json";

const GB = 1e9;
export const REPO = "https://github.com/Nukvah/membrane";

export function settings(): Record<string, unknown> {
  const s = {
    page: 0, search: "", hits: [], theme: 2, "interface-size": 0,
    "cap-on": true, "cap-value": "2", "cap-unit": 1, "cap-action": 0, "cap-count-up": true, "cap-state": 0,
    "down-on": false, "down-value": "20", "down-unit": 1, "down-pos": 0.825, "up-on": false, "up-value": "2", "up-unit": 1, "up-pos": 0.575,
    "limits-note": "", "sched-on": false, "sched-from": "22:00", "sched-to": "07:00", "sched-days": Array(7).fill(true),
    "sched-down": "40", "sched-down-unit": 1, "sched-up": "5", "sched-up-unit": 1, "sched-active": false, "sched-until": "",
    "per-torrent": "100", total: "500", active: "3", folder: "C:\\Downloads", separate: false, "separate-note": "",
    "start-now": true, preallocate: false, "check-both": false, port: "51413", "port-state": 1, "port-label": "Open", "port-note": "Others can reach you",
    upnp: true, discovery: true, encryption: 0, "network-note": "", "seed-ratio": "2", "seed-days": "", "seed-then": 0,
    "open-at-login": false, "close-to-tray": true, "tray-note": "", "handler-is-membrane": true, "handler-note": "Magnet links and .torrent files open in Membrane",
    "notify-finished": true, "remote-mode": 0, "web-address": "", "web-port": "8080", "web-has-password": false, "local-only": true, "web-state": 0,
    "web-state-label": "", "web-note": "", "computer-name": "Study", "system-name": "Study", "allow-control": false, "link-port": "51500", "link-address": "",
    "link-state": 0, "link-state-label": "", "link-note": "", "pairing-code": "", "pairing-note": "", controllers: [], remotes: [], "pair-address": "",
    "pair-code": "", "pair-note": "", "pair-busy": false, licenses: [
      { name: "Tauri", license: "MIT or Apache-2.0", note: "The window" },
      { name: "Svelte", license: "MIT", note: "The pages in it" },
      { name: "Funnel Sans, Roboto Mono", license: "SIL Open Font License", note: "The fonts" },
    ], favorites: FOLDERS.map(({ label, ...x }) => ({ name: label, ...x })),
    "has-kofi": false, "needs-restart": false, version: pkg.version, "settings-file": "On your computer", "state-folder": "On your computer", "licenses-file": "",
  };
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(s)) out["SettingsData." + k] = v;
  return {
    ...out,
    "UpdateData.phase": 0, "UpdateData.kind": 0, "UpdateData.check-on": true, "UpdateData.when": 0, "UpdateData.apt-source": -1,
    "UpdateData.status-title": "This is the newest version", "UpdateData.status-text": "Checked a moment ago",
  };
}

/** Bytes of a day some days ago: steady, with quieter days between. */
const dayBytes = (ago: number, month: number) => {
  const wave = 0.35 + 0.65 * Math.abs(Math.sin(ago * 1.7 + month) * Math.cos(ago * 0.6));
  const size = 0.6 + 0.55 * Math.abs(Math.sin(month * 2.3 + 1));
  return { down: size * wave * 52 * GB, up: (0.3 + 0.5 * Math.abs(Math.sin(ago * 0.9))) * 17 * GB };
};
const CAP = 2000 * GB;

export type Month = { title: string; first: Date; days: { down: number; up: number }[]; length: number };
export function months(): Month[] {
  const now = new Date();
  return Array.from({ length: 8 }, (_, i) => {
    const first = new Date(now.getFullYear(), now.getMonth() - 7 + i, 1);
    const length = new Date(first.getFullYear(), first.getMonth() + 1, 0).getDate();
    const until = i === 7 ? now.getDate() : length;
    const days = Array.from({ length: until }, (_, d) => dayBytes(d + 3, i));
    return { title: first.toLocaleDateString("en-US", { month: "long", year: "numeric" }), first, days, length };
  });
}
const total = (m: Month, k: "down" | "up") => m.days.reduce((n, d) => n + d[k], 0);

/** What this visit moved comes on top, so the totals grow while the demo runs. */
export function stats(swarm: Swarm, all: Month[], at: number, topBy: number, moved: { down: number; up: number }): Record<string, unknown> {
  const m = all[at];
  const current = at === all.length - 1;
  const down = total(m, "down") + (current ? moved.down : 0);
  const up = total(m, "up") + (current ? moved.up : 0);
  const today = new Date().getDate();
  const pace = ((down + up) / m.days.length) * m.length;
  const peak = Math.max(...m.days.map((d) => d.down + d.up));
  const top = Math.ceil(peak / GB / 20) * 20 * GB;
  const mtop = 2500 * GB;
  const busiest = m.days.findIndex((d) => d.down + d.up === peak);
  const tip = (d: number, u: number, note: string) => ({ "tip-down": f.size(d), "tip-up": f.size(u), "tip-note": note || `ratio ${(u / d).toFixed(2)}` });
  const s = {
    "month-title": m.title, "can-prev": at > 0, "can-next": !current, current,
    down: f.size(down), up: f.size(up), ratio: (up / down).toFixed(2), total: f.size(down + up), "total-note": "of 2 TB data cap",
    "cap-on": true, "cap-down": down / CAP, "cap-up": up / CAP, "cap-pace": current ? Math.max(0, pace - down - up) / CAP : 0, "cap-counts-up": true,
    pace: current ? `On pace for ${f.size(pace)}` : "", "cap-note": current ? `Resets in ${f.plural(m.length - today + 1, "day")}` : `${Math.round(((down + up) / CAP) * 100)}% of the cap`,
    busiest: f.size(peak), "busiest-sub": new Date(m.first.getFullYear(), m.first.getMonth(), busiest + 1).toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" }),
    days: Array.from({ length: m.length }, (_, i) => {
      const d = m.days[i];
      const on = current && i + 1 === today;
      return {
        down: d ? d.down / top : 0, up: d ? d.up / top : 0, "has-data": !!d, current: on, label: String(i + 1),
        "tip-title": new Date(m.first.getFullYear(), m.first.getMonth(), i + 1).toLocaleDateString("en-GB", { weekday: "long", day: "numeric", month: "long" }),
        ...(d ? tip(d.down, d.up, on ? "so far" : "") : tip(0, 1, " ")),
      };
    }),
    "day-ticks": [0, 1, 2].map((i) => f.size((top * i) / 2)),
    months: all.map((x, i) => {
      const [d, u] = [total(x, "down"), total(x, "up")];
      return { down: d / mtop, up: u / mtop, "has-data": true, current: i === at, label: x.first.toLocaleDateString("en-US", { month: "short" }), "tip-title": x.title, ...tip(d, u, i === all.length - 1 ? "so far" : "") };
    }),
    "month-ticks": ["0", "1.25 TB", "2.5 TB"], "month-cap": CAP / mtop, "month-cap-label": "2 TB cap", "not-counted": 0, range: 0, "has-past": true,
    "all-down": f.size(all.reduce((n, x) => n + total(x, "down"), moved.down)), "all-up": f.size(all.reduce((n, x) => n + total(x, "up"), moved.up)),
    "all-ratio": (all.reduce((n, x) => n + total(x, "up"), 0) / all.reduce((n, x) => n + total(x, "down"), 0)).toFixed(2),
    "all-added": "164", "all-finished": "151", "all-since": all[0].first.toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" }),
    "top-by": topBy,
  };
  const list = swarm.torrents.filter((t) => t.uploaded > 0).sort((a, b) => (topBy ? b.ratio - a.ratio : b.uploaded - a.uploaded)).slice(0, 5);
  const best = list[0] ? (topBy ? list[0].ratio : list[0].uploaded) : 1;
  const rows = list.map((t) => ({ id: t.id, name: t.name, size: f.size(t.size), folder: t.files.length > 1, uploaded: f.size(t.uploaded), ratio: t.ratio.toFixed(2), share: (topBy ? t.ratio : t.uploaded) / best }));
  const out: Record<string, unknown> = { "StatsData.top": rows };
  for (const [k, v] of Object.entries(s)) out["StatsData." + k] = v;
  if (current) {
    const S = "SettingsData.cap-";
    Object.assign(out, {
      "month-used": f.size(down + up), "month-cap": "2 TB", [S + "used"]: f.size(down + up), [S + "of"]: "of 2 TB",
      [S + "down-share"]: down / CAP, [S + "up-share"]: up / CAP, [S + "pace"]: Math.max(0, pace - down - up) / CAP,
      [S + "down-label"]: `${f.size(down)} downloaded`, [S + "up-label"]: `${f.size(up)} uploaded`,
      [S + "resets"]: `Resets in ${f.plural(m.length - today + 1, "day")}`, [S + "pace-label"]: `On pace for ${f.size(pace)}`,
    });
  }
  return out;
}

const day = (hours: number) => {
  const d = f.daysAgo(Date.now() - hours * 3_600_000);
  return d <= 0 ? "Today" : d === 1 ? "Yesterday" : f.date(Date.now() - d * DAY, { weekday: "long" });
};
export type FeedItem = { feed: number; key: string; title: string; link: string; size: string; day: string; time: string; state: number; tag: string; page: boolean };
export const feedItems = (): FeedItem[] =>
  ITEMS.map(([feed, title, size, ago, state, tag], i) => ({
    feed, key: String(i), title, link: "", size, day: day(ago), time: f.clock(Date.now() - ago * 3_600_000), state, tag, page: false,
  }));

export function feeds(items: FeedItem[]): Record<string, unknown> {
  const fresh = (id: number) => items.filter((i) => i.feed === id && i.state === 0).length;
  return {
    "FeedsData.feeds": FEEDS.map((x) => ({
      ...x, url: x.rawUrl.replace("https://", ""), fresh: fresh(x.id), items: items.filter((i) => i.feed === x.id).length,
      every: "every 30 min", everyMin: 0, ttl: 0, checked: "checked 4 min ago", error: "", busy: false,
    })),
    "FeedsData.items": items,
    "FeedsData.fresh": items.filter((i) => i.state === 0).length,
    "FeedsData.status": { next: "Next check in 26 min", checked: "All feeds checked 4 min ago", allOk: true },
    "FeedsData.settings": { on: true, every_min: 30, keep: 50, check_when_capped: false, max_per_check: 10, wait_when_capped: true, notify: true, feeds: FEEDS.length, rules: 1 },
    "FeedsData.rules": [{ id: 1, name: "Lanternwood", on: true, sub: "1 feed · 2 added" }],
    "FeedsData.editor": {
      id: 1, name: "Lanternwood", on: true, feeds: [1], must: "Lanternwood 1080p", must_not: "480p", regex: false, min_gb: 0.5, max_gb: null,
      episodes_once: true, from_episode: "S02E01", paused: false, notify: true, since: "Added 2 torrents so far", folderLabel: "Films", folderPath: "D:\\Films",
      folderFav: true, folderDefault: false, favorites: FOLDERS.map(({ label, path }) => ({ label, path })), problem: "",
    },
    "FeedsData.preview": {
      summary: "2 of 3 items match", old: 0,
      rows: items.filter((i) => i.feed === 1).map((i) => ({ title: i.title, take: i.state === 1, why: i.state === 1 ? "Already added" : "Smaller than 0.5 GB", hits: i.state === 1 ? [[0, 11]] : [] })),
    },
  };
}

export function watched(folder: number): Record<string, unknown> {
  const folders = [{ id: 1, name: "Downloads", path: "C:\\Downloads", state: 0, sub: "Watching · 23 added", added: 23, problems: 0 }];
  const seen = [
    { folder: 1, key: "a", file: "mirelle-linux-12.4.torrent", name: "mirelle-linux-12.4-amd64.iso", magnet: false, size: "3.4 GB", ago: 1, state: 0, tag: "Added", after: "Moved to the Recycle Bin" },
    { folder: 1, key: "b", file: "tidewater.torrent", name: "Tidewater field recordings", magnet: false, size: "186 MB", ago: 30, state: 1, tag: "Already in your list", after: "Left where it is" },
  ].map(({ ago, ...s }) => ({ ...s, day: day(ago), time: f.clock(Date.now() - ago * 3_600_000) }));
  return {
    "WatchData.folders": folders, "WatchData.seen": seen, "WatchData.problems": 0, "WatchData.folder": folder,
    "WatchData.status": "Files are added the moment they arrive", "WatchData.summary": "All folders are being watched",
    "WatchData.settings": { on: true, ask_above: 20, network_secs: 60, notify: true, folders: 1 },
    "WatchData.editor": folder < 0 ? null : {
      ...folders[0], on: true, since: "", subfolders: false, magnets: true, folderLabel: "Films", folderPath: "D:\\Films", folderFav: true, folderDefault: false,
      paused: false, after: 2, existing: 0, how: "added the moment they arrive", favorites: FOLDERS.map(({ label, path }) => ({ label, path })), held: 0,
    },
  };
}
