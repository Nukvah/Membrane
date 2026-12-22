// The demo's stand-in for the engine: made-up torrents that move once a second. Nothing here
// opens a connection or touches a disk.
import { CLIENTS, DAY, PLACES, PRIVATE_TRACKER, TORRENTS, TRACKERS, type Spec } from "./content";

/** The same numbers on every visit: the demo looks as designed each time. */
let seed = 7;
export function rnd(): number {
  seed = (seed * 48271) % 2147483647;
  return seed / 2147483647;
}
const between = (a: number, b: number) => a + rnd() * (b - a);
const hex = (n: number) => Array.from({ length: n }, () => Math.floor(rnd() * 16).toString(16)).join("");

export type File = { path: string; size: number; priority: number; first: number; last: number };
export type Peer = {
  country: string; address: string; client: string; source: string; incoming: boolean; utp: boolean;
  has: number; down: number; up: number; got: number; sent: number; ms: number; weight: number; web: boolean;
};
export type Tracker = { url: string; status: number; label: string; seeds: number; leeches: number; peers: number; next: number };
export type Status = 0 | 1 | 2 | 3 | 4;

export class Torrent {
  id: number;
  name: string;
  folder: string;
  files: File[] = [];
  size = 0;
  pieceLen: number;
  /** '1' have, '2' arriving, '0' missing. */
  pieces: Uint8Array;
  /** Which missing piece comes next. */
  private order: number[] = [];
  private part = 0;
  paused: boolean;
  queued: boolean;
  added: number;
  completed: number | null = null;
  baseDown: number;
  baseUp: number;
  down = 0;
  up = 0;
  uploaded = 0;
  peers: Peer[] = [];
  seen: number;
  trackers: Tracker[];
  webSeeds: string[];
  version: "v1" | "v2" | "hybrid";
  private: boolean;
  hash = hex(40);
  hashV2 = hex(64);
  inOrder = false;
  history: [number, number][] = [];
  limits = { down: 0, up: 0 };

  constructor(spec: Spec, id: number) {
    this.id = id;
    this.name = spec.name;
    this.folder = spec.folder;
    this.version = spec.version ?? "v1";
    this.private = !!spec.private;
    this.webSeeds = spec.webSeeds ?? [];
    this.seen = spec.seen ?? 0;
    this.added = Date.now() - spec.added * DAY;
    this.baseDown = spec.down ?? 4e6;
    this.baseUp = spec.up ?? 3e5;
    this.paused = spec.state === 3;
    this.queued = spec.state === 0;
    const total = spec.files.reduce((n, f) => n + f[1], 0);
    this.pieceLen = 256 * 1024;
    while (total / this.pieceLen > 1800) this.pieceLen *= 2;
    for (const [path, size, priority] of spec.files) {
      const first = Math.floor(this.size / this.pieceLen);
      this.size += size;
      const last = Math.floor((this.size - 1) / this.pieceLen);
      this.files.push({ path, size, priority: priority ?? 1, first, last });
    }
    this.pieces = new Uint8Array(Math.max(1, Math.ceil(this.size / this.pieceLen)));
    this.plan();
    const have = Math.round(this.order.length * spec.have);
    for (const p of this.order.splice(0, have)) this.pieces[p] = 1;
    this.uploaded = this.done * (spec.ratio ?? 0);
    if (this.finished) this.completed = this.added + between(0.02, 0.3) * DAY;
    const urls = this.private ? [PRIVATE_TRACKER] : TRACKERS.slice(0, 2 + (id % 3));
    this.trackers = urls.map((url, i) => this.tracker(url, i === 3 ? 2 : 1));
    const n = spec.peers ?? 0;
    for (let i = 0; i < n; i++) this.peers.push(this.peer(i));
    if (this.running && !this.finished) for (const w of this.webSeeds) this.peers.push(this.webPeer(w));
    if (this.running) for (let i = 0; i < 300; i++) {
      this.speeds();
      this.record();
    }
  }

  tracker(url: string, status = 1): Tracker {
    return status === 1
      ? { url, status, label: "Working", seeds: Math.round(between(8, 90)), leeches: Math.round(between(3, 60)), peers: Math.round(between(10, 50)), next: between(200, 1700) }
      : { url, status, label: status === 0 ? "Asking…" : "No answer", seeds: 0, leeches: 0, peers: 0, next: between(60, 400) };
  }

  private peer(i: number): Peer {
    const [country, ms] = PLACES[Math.floor(rnd() * rnd() * PLACES.length)];
    const nets = ["192.0.2", "198.51.100", "203.0.113"];
    const seed = this.finished ? false : rnd() < 0.35;
    const incoming = rnd() < 0.2;
    return {
      country,
      address: `${nets[i % 3]}.${1 + ((i * 47 + this.id * 13) % 253)}:${Math.round(between(10000, 60000))}`,
      client: CLIENTS[Math.floor(rnd() * CLIENTS.length)],
      source: incoming ? "Incoming" : this.private ? "Tracker" : ["DHT", "Tracker", "PEX"][Math.floor(rnd() * 3)],
      incoming,
      utp: rnd() < 0.45,
      has: seed ? 1 : between(0.05, 0.98),
      down: 0, up: 0, got: between(0, 9e7), sent: between(0, 4e7),
      ms: Math.round(ms * between(0.8, 1.7)),
      weight: rnd() < 0.3 ? 0 : between(0.1, 1),
      web: false,
    };
  }
  private webPeer(url: string): Peer {
    return {
      country: "", address: new URL(url).host, client: "Web seed", source: "Web seed", incoming: false, utp: false,
      has: 1, down: 0, up: 0, got: between(1e8, 4e8), sent: 0, ms: 35, weight: 0.8, web: true,
    };
  }

  /** Works out the order the missing pieces come in: by priority, then scattered or in order. */
  plan() {
    const rank = [1, 2, 9, 2, 0];
    const best = new Float64Array(this.pieces.length).fill(9);
    for (const f of this.files) for (let p = f.first; p <= f.last; p++) best[p] = Math.min(best[p], rank[f.priority]);
    const order: { p: number; r: number }[] = [];
    this.pieces.forEach((s, p) => {
      if (s === 1) return;
      this.pieces[p] = 0;
      if (best[p] < 9) order.push({ p, r: best[p] * 1e6 + (this.inOrder ? p : rnd() * 1e5) });
    });
    this.order = order.sort((a, b) => a.r - b.r).map((o) => o.p);
  }

  get wanted() {
    return this.files.reduce((n, f) => n + (f.priority === 2 ? 0 : f.size), 0);
  }
  haveOf(f: File): number {
    let n = 0;
    for (let p = f.first; p <= f.last; p++) if (this.pieces[p] === 1) n++;
    return n / (f.last - f.first + 1);
  }
  get left() {
    return this.order.length * this.pieceLen;
  }
  get finished() {
    return this.order.length === 0;
  }
  get done() {
    return this.finished ? this.wanted : Math.min(this.wanted, Math.max(0, this.wanted - this.left + this.part));
  }
  get progress() {
    return this.wanted ? this.done / this.wanted : 1;
  }
  get have() {
    let n = 0;
    for (const s of this.pieces) if (s === 1) n++;
    return n;
  }
  get running() {
    return !this.paused && !this.queued;
  }
  /** main.rs status_code: 0 queued, 1 downloading, 2 seeding, 3 paused. */
  get status(): Status {
    if (this.paused) return 3;
    if (this.queued) return 0;
    return this.finished ? 2 : 1;
  }
  /** main.rs row_tone. */
  get tone() {
    return this.status === 1 ? 0 : this.status === 2 ? 1 : this.status === 0 ? 3 : this.finished ? 6 : 2;
  }
  get ratio() {
    return this.done ? this.uploaded / this.done : 0;
  }
  get eta() {
    return this.status === 1 && this.down > 1 ? (this.wanted - this.done) / this.down : null;
  }

  speeds() {
    const toward = (now: number, base: number) => now + (base * between(0.72, 1.22) - now) * 0.25;
    this.down = this.finished ? 0 : toward(this.down || this.baseDown * 0.7, this.baseDown);
    this.up = toward(this.up || this.baseUp * 0.7, this.baseUp);
    if (this.limits.down) this.down = Math.min(this.down, this.limits.down);
    if (this.limits.up) this.up = Math.min(this.up, this.limits.up);
  }
  private record() {
    this.history.push([this.down, this.up]);
    if (this.history.length > 900) this.history.shift();
  }

  /** One second goes by at the speeds just worked out. */
  tick() {
    this.record();
    if (!this.running) {
      for (const p of this.peers) p.down = p.up = 0;
      return;
    }
    if (!this.finished) {
      this.part += this.down;
      while (this.part >= this.pieceLen && this.order.length) {
        this.part -= this.pieceLen;
        this.pieces[this.order.shift()!] = 1;
      }
      for (const p of this.order.slice(0, Math.min(14, this.peers.length))) this.pieces[p] = 2;
      if (!this.order.length) {
        this.part = this.down = 0;
        this.completed = Date.now();
        this.peers = this.peers.filter((p) => !p.web && p.has < 1);
      }
    }
    this.uploaded += this.up;
    this.share();
    for (const t of this.trackers) {
      t.next -= 1;
      if (t.next <= 0) Object.assign(t, this.tracker(t.url, t.status === 0 ? 1 : t.status));
    }
  }

  /** Splits the speeds over the peers. */
  private share() {
    for (const p of this.peers) {
      if (!p.web && p.has < 1) p.has = Math.min(0.99, p.has + 0.0004 * rnd());
      if (rnd() < 0.02) p.weight = rnd() < 0.3 ? 0 : between(0.1, 1);
    }
    const givers = this.finished ? [] : this.peers.filter((p) => p.has > 0.3 && p.weight > 0.35);
    const takers = this.peers.filter((p) => !p.web && p.has < 1 && p.weight > 0.1).slice(0, 7);
    const sum = (l: Peer[]) => l.reduce((n, p) => n + p.weight, 0) || 1;
    const [g, t] = [sum(givers), sum(takers)];
    for (const p of this.peers) {
      p.down = givers.includes(p) ? (this.down * p.weight) / g : 0;
      p.up = takers.includes(p) ? (this.up * p.weight) / t : 0;
      p.got += p.down;
      p.sent += p.up;
    }
    if (rnd() < 0.05 && this.peers.length < this.seen) this.peers.push(this.peer(Math.floor(rnd() * 700)));
    else if (rnd() < 0.03 && this.peers.length > 5) this.peers.splice(Math.floor(rnd() * (this.peers.length - 3)), 1);
  }

  /** It starts (again): peers come back one after the other. */
  start() {
    this.paused = this.queued = false;
    if (!this.peers.length) {
      for (let i = 0; i < 6; i++) this.peers.push(this.peer(i));
      if (!this.finished) for (const w of this.webSeeds) this.peers.push(this.webPeer(w));
    }
    this.seen = Math.max(this.seen, 24);
    this.speeds();
  }
}

export class Swarm {
  private next = 1;
  torrents: Torrent[] = TORRENTS.map((s) => new Torrent(s, this.next++));
  /** Limits for all torrents, bytes per second; 0 for none. */
  limits = { down: 0, up: 0 };

  add(spec: Spec): Torrent {
    const t = new Torrent(spec, this.next++);
    this.torrents.push(t);
    return t;
  }
  tick() {
    // At most three download at once, as in Settings: the next in the queue starts.
    if (this.torrents.filter((t) => t.status === 1).length < 3) this.torrents.find((t) => t.queued)?.start();
    for (const t of this.torrents) {
      if (t.running) t.speeds();
      else t.down = t.up = 0;
    }
    // Together they stay under the limits for all torrents.
    for (const k of ["down", "up"] as const) {
      const sum = this.torrents.reduce((n, t) => n + t[k], 0);
      if (this.limits[k] && sum > this.limits[k]) for (const t of this.torrents) t[k] *= this.limits[k] / sum;
    }
    for (const t of this.torrents) t.tick();
  }
}
