// The demo's stand-in for the Rust side (src/view/mod.rs): keeps the view model, carries out
// the window's actions on made-up torrents and sends what changed, as the app does.
import { FOLDERS, SAMPLE, SAMPLE_LINK, type Spec } from "./content";
import { Pages, marks, setPriority, tree, type Line } from "./detail";
import { Swarm, Torrent, type File } from "./engine";
import * as f from "./format";
import { List, pathOf } from "./list";
import { REPO, feedItems, feeds, months, settings, stats, watched } from "./static";

type Props = Record<string, unknown>;
type Listener = (changed: Props) => void;

const SLIDER = (pos: number) => 1e4 * 10 ** (Math.min(1, Math.max(0, pos)) * 4);
const round2 = (v: number) => {
  const mag = 10 ** (Math.floor(Math.log10(v)) - 1);
  return Math.round(v / mag) * mag;
};

export class Demo {
  private swarm = new Swarm();
  private list = new List(this.swarm);
  private pages = new Pages();
  /** Everything the window reads that isn't worked out from the torrents. */
  private own: Props = {
    ...settings(), "Tokens.theme": 2, view: 0, notice: "", "window-maximized": true, "free-space": "1.6 TB", "space-low": false, "space-note": "",
    "WelcomeData.open": false, "WelcomeData.folder": "C:\\Downloads", "FeedsData.tab": 0, "FeedsData.feed": -1, "FeedsData.show": 0, "FeedsData.rule": 1,
    "WatchData.show": 0, "StatsData.range": 0, "add-start-now": true, "add-open": false,
  };
  private sent = new Map<string, string>();
  private listeners: Listener[] = [];
  private months = months();
  private month = this.months.length - 1;
  private topBy = 0;
  private moved = { down: 0, up: 0 };
  private items = feedItems();
  private watch = -1;
  /** The torrent in the Add window: its files with what is ticked, and closed folders. */
  private draft: { spec: Spec; files: File[]; closed: Set<string>; query: string; folder: number } | null = null;
  private draftLines: Line[] = [];
  private renaming: { t: Torrent; file?: File } | null = null;

  constructor() {
    this.list.selected.add(1);
    this.flush();
    setInterval(() => {
      if (document.hidden) return;
      this.swarm.tick();
      for (const t of this.swarm.torrents) {
        this.moved.down += t.down;
        this.moved.up += t.up;
      }
      this.flush();
    }, 1000);
  }

  listen(l: Listener) {
    this.listeners.push(l);
  }
  unlisten(l: Listener) {
    this.listeners = this.listeners.filter((x) => x !== l);
  }

  private props(): Props {
    const list = this.list.props();
    const picked = this.list.picked();
    return {
      ...this.own, ...list, ...stats(this.swarm, this.months, this.month, this.topBy, this.moved), ...feeds(this.items), ...watched(this.watch),
      ...this.pages.props(picked.length === 1 ? picked[0] : undefined), ...this.adding(),
      "space-drives": [
        { name: "D:", size: "4 TB", free: "1.4 TB", membrane: 0.11, other: 0.54, low: false },
        { name: "C:", size: "476 GB", free: "212 GB", membrane: 0.05, other: 0.5, low: false },
      ],
      "space-big": [...this.swarm.torrents].sort((a, b) => b.done - a.done).slice(0, 5)
        .map((t) => ({ id: t.id, name: t.name, folder: pathOf(t.folder), size: f.size(t.done), share: 1 })),
      "SettingsData.down-now": list["total-down"], "SettingsData.up-now": list["total-up"],
    };
  }

  /** Everything, for a window that opens. */
  all(): Props {
    return JSON.parse(JSON.stringify(this.props())) as Props;
  }

  /** Sends the properties that changed since the last time. */
  private flush() {
    const changed: Props = {};
    for (const [k, v] of Object.entries(this.props())) {
      const s = JSON.stringify(v);
      if (this.sent.get(k) === s) continue;
      this.sent.set(k, s);
      if (s !== undefined) changed[k] = JSON.parse(s);
    }
    if (Object.keys(changed).length) for (const l of this.listeners) l(changed);
  }

  private noticeTimer = 0;
  /** For what only the real app can do. */
  private say(text: string) {
    this.own.notice = text;
    clearTimeout(this.noticeTimer);
    this.noticeTimer = window.setTimeout(() => {
      this.own.notice = "";
      this.flush();
    }, 3500);
  }

  set(key: string, value: unknown) {
    this.own[key] = value;
    // Sent from the window: it has this value already.
    this.sent.set(key, JSON.stringify(value));
    if (key === "DetailData.chart-width") this.pages.chart.w = Number(value);
    if (key === "DetailData.chart-height") this.pages.chart.h = Number(value);
    if (key === "search") this.list.search = String(value);
    if (key === "StatsData.top-by") this.topBy = Number(value);
    if (key === "WatchData.folder") this.watch = Number(value);
    if (key === "SettingsData.theme") this.own["Tokens.theme"] = value;
    if (key.startsWith("SettingsData.")) this.limits();
    this.flush();
  }

  private limits() {
    const l = (k: string) => (this.own[`SettingsData.${k}-on`] ? Number(this.own[`SettingsData.${k}-value`]) * (this.own[`SettingsData.${k}-unit`] ? 1e6 : 1e3) || 0 : 0);
    this.swarm.limits = { down: l("down"), up: l("up") };
  }

  call(name: string, args: unknown[]): unknown {
    const answer = this.act(name, args);
    this.flush();
    return answer ?? null;
  }

  private act(name: string, args: unknown[]): unknown {
    const picked = this.list.picked();
    const one = picked.length === 1 ? picked[0] : undefined;
    const n = Number(args[0]);
    const [group, what] = name.includes(".") ? name.split(".") : ["", name];
    if (group === "DetailData") return this.detail(what, args, one);
    if (group === "SettingsData") return this.setting(what, args);
    if (group === "FeedsData") return this.feed(what, args);
    if (group === "StatsData") {
      if (what === "step") this.month = Math.min(this.months.length - 1, Math.max(0, this.month + n));
      else if (what === "pick-month") this.month = n;
      else if (what === "cap-settings") Object.assign(this.own, { "SettingsData.page": 0, view: 1 });
      return;
    }
    if (group === "WatchData") {
      if (what === "show-in-list") this.show(args[1] === "a" ? 3 : 5);
      else if (what !== "changed") this.say("The demo watches no folders. In Membrane this changes the folder's settings.");
      return;
    }
    if (group === "UpdateData") return what === "open-page" ? void window.open(REPO + "/releases", "_blank", "noopener") : undefined;
    if (group === "CreateData") return this.create(what);
    if (group === "OptionsData") return this.options(what, one);
    if (group === "ImportData") {
      this.own["ImportData.note"] = "The demo has no other torrent apps to import from.";
      return;
    }
    switch (what) {
      case "row-pressed": return this.list.press(n, !!args[1], !!args[2]);
      case "filter-changed": this.list.filter = n; return;
      case "search-edited": this.list.search = String(args[0]); return;
      case "sort-pick": this.list.sort = n; this.list.rev = false; return;
      case "sort-order": this.list.rev = !!args[0]; return;
      case "list-filter": return this.list.chip(String(args[0]), String(args[1]));
      case "view-changed": this.own.view = n; return;
      case "create-torrent": this.own.view = 2; return;
      case "pause-selected":
        for (const t of picked) t.paused = true;
        return;
      case "resume-selected":
        for (const t of picked) if (!t.running) t.start();
        return;
      case "reannounce-selected":
        for (const t of picked) for (const x of t.trackers) Object.assign(x, t.tracker(x.url, x.status === 0 ? 1 : x.status));
        return;
      case "sequential-selected":
        for (const t of picked) {
          t.inOrder = !!args[0];
          t.plan();
        }
        return;
      case "move-selected":
        for (const t of picked) t.folder = FOLDERS.find((x) => x.path === args[0])?.label ?? t.folder;
        return;
      case "torrent-menu":
        if (!this.list.selected.has(n)) this.list.press(n, false, false);
        return this.menu();
      case "magnet-links": return picked.map((t) => magnet(t)).join("\n");
      case "remove-selected":
      case "remove-selected-with-files":
        Object.assign(this.own, { "remove-open": true, "remove-delete-files": what.endsWith("files") });
        return;
      case "space-remove":
        this.list.selected = new Set([n]);
        this.own["remove-open"] = true;
        return;
      case "remove-info": return this.removing(picked);
      case "remove-cancel": this.own["remove-open"] = false; return;
      case "remove-confirm":
        this.own["remove-open"] = false;
        this.swarm.torrents = this.swarm.torrents.filter((t) => !picked.includes(t));
        return;
      case "rename-selected": return one && this.rename("Rename torrent", "Name in the list", one.name, { t: one });
      case "prompt-cancel": this.own["prompt-open"] = false; return;
      case "prompt-confirm": return this.renamed(String(args[0] ?? "").trim());
      case "options-selected": return one && this.openOptions(one);
      case "open-add": return this.openAdd();
      case "open-import": Object.assign(this.own, { "SettingsData.page": 4, view: 1 }); return;
      case "open-folder-selected":
      case "row-opened":
      case "space-folder": return this.say("The demo has no files. In Membrane this opens the torrent's folder.");
      case "save-torrent-selected": return this.say("In Membrane this saves the .torrent file.");
      case "space-opened": return;
    }
    if (what.startsWith("add-")) return this.addAct(what, args);
  }

  private show(id: number) {
    const t = this.swarm.torrents.find((x) => x.id === id);
    if (!t) return this.say("That torrent is no longer in the list.");
    this.list.filter = 0;
    this.list.search = "";
    this.list.chips = [];
    this.list.selected = new Set([id]);
    this.own.view = 0;
  }

  private menu() {
    this.list.props();
    const picked = this.list.picked();
    const ordered = picked.filter((t) => t.inOrder).length;
    return {
      count: picked.length, size: f.size(picked.reduce((n, t) => n + t.size, 0)),
      "in-order": picked.every((t) => t.finished) ? -1 : ordered === 0 ? 0 : ordered === picked.length ? 1 : 2,
      settings: "", trackers: picked[0]?.trackers.length ?? 0, remote: false,
      folders: FOLDERS.map((x) => ({ path: x.path, label: x.label, detail: x.path, free: x.free, favorite: true, here: picked.every((t) => t.folder === x.label) })),
    };
  }

  private removing(picked: Torrent[]) {
    return {
      rows: picked.map((t) => ({ name: t.name, path: pathOf(t.folder), size: f.size(t.done), folder: t.files.length > 1 })),
      disk: f.size(picked.reduce((n, t) => n + t.done, 0)), drives: [...new Set(picked.map((t) => pathOf(t.folder).slice(0, 2)))].join(" and "),
      seeding: picked.filter((t) => t.status === 2).length, private: picked.filter((t) => t.private).length,
      unfinished: picked.filter((t) => !t.finished).length, percent: picked[0] ? f.percent(picked[0].progress) : "",
    };
  }

  private rename(title: string, label: string, text: string, of: { t: Torrent; file?: File }) {
    this.renaming = of;
    Object.assign(this.own, { "prompt-open": true, "prompt-title": title, "prompt-label": label, "prompt-text": text, "prompt-hint": "" });
  }
  private renamed(name: string) {
    const r = this.renaming;
    if (!r || !name) return;
    if (r.file && /[\\/:*?"<>|]/.test(name)) {
      this.own["prompt-hint"] = "A file name can't have any of these: \\ / : * ? \" < > |";
      return;
    }
    if (r.file) r.file.path = [...r.file.path.split("/").slice(0, -1), name].join("/");
    else r.t.name = name;
    this.own["prompt-open"] = false;
  }

  private openOptions(t: Torrent) {
    const rate = (b: number) => (b ? String(b / 1e6) : "5");
    const o = {
      name: t.name, "down-on": !!t.limits.down, "down-value": rate(t.limits.down), "down-unit": 1, "up-on": !!t.limits.up, "up-value": rate(t.limits.up), "up-unit": 1,
      "seed-mode": 0, "seed-global": "at ratio 2", "seed-ratio": "", "seed-days": "", "seed-then": 0, "in-order": t.inOrder,
    };
    for (const [k, v] of Object.entries(o)) this.own["OptionsData." + k] = v;
    this.own["options-open"] = true;
  }
  private options(what: string, t: Torrent | undefined) {
    this.own["options-open"] = false;
    if (what !== "save" || !t) return;
    const o = (k: string) => this.own["OptionsData." + k];
    const l = (k: string) => (o(k + "-on") ? Number(o(k + "-value")) * (o(k + "-unit") ? 1e6 : 1e3) || 0 : 0);
    t.limits = { down: l("down"), up: l("up") };
    if (t.inOrder !== !!o("in-order")) {
      t.inOrder = !!o("in-order");
      t.plan();
    }
  }

  private setting(what: string, args: unknown[]) {
    if (what === "slider-moved") {
      const k = args[0] === 0 ? "down" : "up";
      const b = round2(SLIDER(Number(args[1])));
      Object.assign(this.own, {
        [`SettingsData.${k}-on`]: true, [`SettingsData.${k}-pos`]: args[1], [`SettingsData.${k}-unit`]: b >= 1e6 ? 1 : 0,
        [`SettingsData.${k}-value`]: String(Number((b / (b >= 1e6 ? 1e6 : 1e3)).toPrecision(2))),
      });
      return this.limits();
    }
    if (what === "changed" || what === "commit") {
      for (const k of ["down", "up"]) {
        const b = Number(this.own[`SettingsData.${k}-value`]) * (this.own[`SettingsData.${k}-unit`] ? 1e6 : 1e3);
        if (b > 0) this.own[`SettingsData.${k}-pos`] = Math.min(1, Math.max(0, Math.log10(b / 1e4) / 4));
      }
      return this.limits();
    }
    if (what === "toggle-day") {
      const days = [...(this.own["SettingsData.sched-days"] as boolean[])];
      days[Number(args[0])] = !days[Number(args[0])];
      this.own["SettingsData.sched-days"] = days;
      return;
    }
    if (what === "open-source") return void window.open(REPO, "_blank", "noopener");
    if (what === "search-edited") {
      // The app looks its settings' words up; the demo shows every group.
      this.own["SettingsData.hits"] = Array(32).fill(true);
      return;
    }
    this.say("This works in Membrane itself, not in the demo.");
  }

  private feed(what: string, args: unknown[]) {
    const it = this.items.find((i) => i.key === args[1]);
    if (what === "download" && it) {
      Object.assign(it, { state: 2, tag: "Added" });
      const t = this.swarm.add({ ...SAMPLE, name: it.title, files: [[`${it.title}.mkv`, parseFloat(it.size) * (it.size.endsWith("GB") ? 1e9 : 1e6)]], webSeeds: [] });
      this.say(`${t.name} was added`);
    } else if (what === "seen" && it) Object.assign(it, { state: 4, tag: "Seen" });
    else if (what === "show-in-list" && it) {
      const t = this.swarm.torrents.find((x) => x.name === it.title || x.name.startsWith(it.title.toLowerCase().replaceAll(" ", "-")));
      this.show(t?.id ?? -1);
    } else if (!["changed", "look-cancel"].includes(what)) this.say("The demo reads no real feeds. In Membrane this works on yours.");
  }

  private create(what: string) {
    const C = "CreateData.";
    if (what === "browse-file" || what === "browse-folder") {
      const files = [["Chapter 1.flac", 84e6], ["Chapter 2.flac", 79e6], ["Chapter 3.flac", 91e6], ["Cover.jpg", 2.1e6]] as const;
      const bytes = files.reduce((n, x) => n + x[1], 0);
      Object.assign(this.own, {
        [C + "source"]: "D:\\Music\\Saltmarsh audiobook", [C + "source-title"]: "Saltmarsh audiobook", [C + "is-folder"]: true, [C + "name"]: "Saltmarsh audiobook",
        [C + "bytes"]: bytes, [C + "file-count"]: files.length, [C + "files"]: files.map(([path, b]) => ({ path, size: f.size(b), share: b / 91e6 })),
        [C + "size"]: f.size(bytes), [C + "save-dir"]: "C:\\Downloads", [C + "seed"]: true, [C + "trackers"]: "", [C + "done"]: false,
      });
    } else if (what === "clear") {
      for (const k of ["source", "source-title", "name", "trackers", "web-seeds", "comment"]) this.own[C + k] = "";
      this.own[C + "done"] = false;
    } else this.say("The demo writes no files. In Membrane this makes the .torrent file.");
  }

  // ---- The Add torrent window ----

  private openAdd() {
    this.draft = null;
    Object.assign(this.own, { "add-open": true, "add-source": "", "add-in-order": false, "add-start-now": true, "add-reuse-on": false });
    for (const k of ["add-seed-ratio", "add-seed-days", "add-down-limit", "add-up-limit"]) this.own[k] = "";
  }

  private fill(spec: Spec) {
    const files = new Torrent({ ...spec, peers: 0, state: 3 }, 0).files;
    this.draft = { spec, files, closed: new Set(), query: "", folder: Math.max(0, FOLDERS.findIndex((x) => x.label === spec.folder)) };
  }

  private adding(): Props {
    const d = this.draft;
    const bad = !!this.own["add-source"] && !d;
    const base = {
      "add-open": this.own["add-open"], "add-handoff": false, "add-hint": bad ? "That isn't a magnet link or a .torrent file." : "", "add-hint-is-error": bad,
      "add-dupe": false, "add-waiting": false, "add-other": false, "add-reuse-count": 0, "add-ratio-hint": "2", "add-days-hint": "No limit",
    };
    if (!d) return { ...base, "add-source-ok": false, "add-summary": "", "add-name": "", "add-version": "", "add-files": [], "add-favorites": [], "add-can-confirm": false, "add-web-seeds": [] };
    const on = d.files.filter((x) => x.priority !== 2);
    const bytes = on.reduce((n, x) => n + x.size, 0);
    const to = FOLDERS[d.folder];
    this.draftLines = tree(d.files, d.closed, d.query);
    return {
      ...base, "add-source-ok": true, "add-summary": f.plural(d.files.length, "file"), "add-name": d.spec.name, "add-version": d.spec.version ?? "v1",
      "add-can-confirm": on.length > 0, "add-selected-size": f.size(bytes), "add-free-space": to.free, "add-save-dir": to.path,
      "add-disk-used": to.used, "add-disk-selected": bytes / (d.folder === 2 ? 476e9 : 4e12), "add-files-picked": `${on.length} of ${f.plural(d.files.length, "file")}`,
      "add-file-matches": d.query ? f.plural(this.draftLines.length, "match", "matches") : "", "add-tracker-count": 2, "add-web-seeds": (d.spec.webSeeds ?? []).map((u) => new URL(u).host),
      "add-favorites": FOLDERS.map((x, i) => ({ ...x, current: i === d.folder, depth: 0, kids: false, open: false, make: false })),
      "add-files": this.draftLines.map((l) => ({
        depth: l.depth, name: l.name, size: f.size(l.files.reduce((n, x) => n + x.size, 0)), folder: l.folder, expanded: !d.closed.has(l.path), icon: "", "has-icon": false, reuse: false, ...marks(l),
        // Here 2 is ticked and 1 partly, the other way round than on the Files page.
        checked: [0, 2, 1][marks(l).checked],
      })),
    };
  }

  private addAct(what: string, args: unknown[]) {
    const d = this.draft;
    const i = Number(args[0]);
    const line = this.draftLines[i];
    switch (what) {
      case "add-source-edited": {
        const text = String(args[0]).trim();
        this.own["add-source"] = text;
        if (!/^magnet:|\.torrent$/i.test(text)) this.draft = null;
        else if (!d) this.fill(SAMPLE);
        return;
      }
      case "add-browse-file":
        this.own["add-source"] = SAMPLE_LINK;
        return this.fill(SAMPLE);
      case "add-cancel": this.own["add-open"] = false; return;
      case "add-confirm": {
        if (!d) return;
        const files = d.files.map((x): [string, number, number] => [x.path, x.size, x.priority]);
        const t = this.swarm.add({ ...d.spec, files, folder: FOLDERS[d.folder].label, added: 0, state: this.own["add-start-now"] ? 1 : 3 });
        t.inOrder = !!this.own["add-in-order"];
        t.limits = { down: Number(this.own["add-down-limit"]) * 1e6 || 0, up: Number(this.own["add-up-limit"]) * 1e6 || 0 };
        t.plan();
        this.own["add-open"] = false;
        return this.show(t.id);
      }
    }
    if (!d) return;
    if (what === "add-pick-favorite") d.folder = i;
    else if (what === "add-search-files") d.query = String(args[0]);
    else if (what === "add-expand-file" && line) d.closed.delete(line.path) || d.closed.add(line.path);
    else if (what === "add-toggle-file" && line) setPriority(line.files, marks(line).checked === 1 ? 2 : 1);
    else if (what === "add-file-priority" && line) setPriority(line.files, Number(args[1]));
  }

  // ---- The selected torrent's pages ----

  private detail(what: string, args: unknown[], t: Torrent | undefined): unknown {
    const p = this.pages;
    const n = Number(args[0]);
    switch (what) {
      case "tab-changed": p.tab = n; return;
      case "speed-span-picked": p.span = n; return;
      case "swarm-fold-changed": p.folded = !!args[0]; return;
      case "peer-sort-pick": p.peerSort = n; p.peerDesc = ![3, 4, 5, 6].includes(n); return;
      case "peer-sort-order": p.peerDesc = !!args[0]; return;
      case "country-picked": p.country = p.country === n ? -1 : n; return;
      case "tracker-sort-pick": p.trackerSort = n; p.trackerDesc = false; return;
      case "tracker-sort-order": p.trackerDesc = !!args[0]; return;
      case "file-sort-pick": p.fileSort = n; p.fileDesc = n !== 0; return;
      case "file-sort-order": p.fileDesc = !!args[0]; return;
      case "file-search": p.query = String(args[0]); return;
      case "pieces-window": p.window = { from: n, span: Number(args[1]), perRow: Number(args[2]) }; return;
    }
    if (!t) return;
    const line = p.lines[n];
    const lines = p.pickedLines();
    const set = (files: File[], priority: number) => {
      setPriority(files, priority);
      t.plan();
    };
    const parts = (text: string) => text.split(/\s+/).filter((u) => /^(udp|https?):\/\/[^/]+/i.test(u));
    switch (what) {
      case "file-expand": return line && void (p.closed.delete(line.path) || p.closed.add(line.path));
      case "file-pressed": return p.pressFile(n, !!args[1], !!args[2]);
      case "file-toggle": return line && set(line.files, marks(line).checked === 1 ? 2 : 1);
      case "file-priority": return line && set(line.files, Number(args[1]));
      case "files-priority": return set(lines.flatMap((l) => l.files), n);
      case "file-menu-info": {
        if (line && !p.pickedFiles.has(line.path)) p.pickedFiles = new Set([line.path]);
        const files = [...new Set(p.pickedLines().flatMap((l) => l.files))];
        const same = files.every((x) => x.priority === files[0]?.priority);
        return { lines: p.pickedFiles.size, files: files.length, size: f.size(files.reduce((s, x) => s + x.size, 0)), "on-disk": true, done: files.every((x) => t.haveOf(x) === 1), priority: same ? files[0]?.priority ?? 1 : 3, remote: false };
      }
      case "file-paths": return lines.map((l) => `${pathOf(t.folder)}\\${l.path.replaceAll("/", "\\")}`).join("\n");
      case "files-rename": return lines[0] && !lines[0].folder && this.rename("Rename file", "Name on disk", lines[0].name, { t, file: lines[0].files[0] });
      case "file-open":
      case "files-open":
      case "files-reveal": return this.say("The demo has no files. In Membrane this opens the file or its folder.");
      case "magnet-link": return magnet(t, String(args[0]));
      case "announce-tracker":
        for (const x of t.trackers) if (x.url === args[0]) Object.assign(x, t.tracker(x.url));
        return;
      case "add-tracker":
        for (const u of parts(String(args[0]))) if (!t.trackers.some((x) => x.url === u)) t.trackers.push(Object.assign(t.tracker(u, 0), { next: 4 }));
        return;
      case "remove-tracker": t.trackers = t.trackers.filter((x) => x.url !== args[0]); return;
      case "add-web-seed": t.webSeeds = [...new Set([...t.webSeeds, ...parts(String(args[0]))])]; return;
      case "remove-web-seed": t.webSeeds = t.webSeeds.filter((x) => x !== args[0]); return;
    }
  }
}

function magnet(t: Torrent, which = "both"): string {
  const v1 = t.version !== "v2" && which !== "v2" ? [`xt=urn:btih:${t.hash}`] : [];
  const v2 = t.version !== "v1" && which !== "v1" ? [`xt=urn:btmh:1220${t.hashV2}`] : [];
  return `magnet:?${[...v1, ...v2, `dn=${encodeURIComponent(t.name)}`].join("&")}`;
}
