// What the demo shows: made-up torrents, feeds and folders. No real title, person or address:
// addresses come from the ranges kept for examples (RFC 5737, RFC 2606).

const KB = 1e3;
const MB = 1e6;
const GB = 1e9;
export const DAY = 86_400_000;

export type FileSpec = [path: string, bytes: number, priority?: number];
export type Spec = {
  name: string;
  files: FileSpec[];
  /** Its save folder's name (FOLDERS). */
  folder: string;
  /** Days ago it was added. */
  added: number;
  /** Share already downloaded, 0 to 1. */
  have: number;
  /** 0 queued, 1 running, 3 paused. */
  state: 0 | 1 | 3;
  /** Bytes per second it moves at about. */
  down?: number;
  up?: number;
  ratio?: number;
  peers?: number;
  seen?: number;
  version?: "v1" | "v2" | "hybrid";
  private?: boolean;
  webSeeds?: string[];
};

export const FOLDERS = [
  { label: "Films", path: "D:\\Films", free: "1.4 TB", used: 0.62, default: false },
  { label: "Music", path: "D:\\Music", free: "1.4 TB", used: 0.62, default: false },
  { label: "Downloads", path: "C:\\Downloads", free: "212 GB", used: 0.55, default: true },
];

const episodes = (show: string, n: number, bytes: number, skip: number[] = []): FileSpec[] =>
  Array.from({ length: n }, (_, i): FileSpec => [
    `${show} S01E${String(i + 1).padStart(2, "0")}.mkv`,
    Math.round(bytes * (1 + ((i * 37) % 11) / 60)),
    skip.includes(i) ? 2 : 1,
  ]);

const tracks = (names: string[]): FileSpec[] =>
  names.map((n, i): FileSpec => [`${String(i + 1).padStart(2, "0")} ${n}.flac`, (24 + ((i * 13) % 17)) * MB]);

export const TORRENTS: Spec[] = [
  {
    name: "Starfall (open film, 2160p)", folder: "Films", added: 0, have: 0.31, state: 1,
    down: 11.8 * MB, up: 420 * KB, ratio: 0.04, peers: 24, seen: 61, version: "hybrid",
    webSeeds: ["https://files.starfall.example/film/"],
    files: [
      ["Starfall 2160p.mkv", 7.9 * GB, 0],
      ["Extras/Making of Starfall.mkv", 1.3 * GB],
      ["Extras/Storyboards.zip", 214 * MB],
      ["Subtitles/English.srt", 92 * KB],
      ["Subtitles/Spanish.srt", 96 * KB],
      ["Subtitles/Hungarian.srt", 97 * KB],
      ["Poster.png", 6.2 * MB],
      ["Read me.txt", 3 * KB],
    ],
  },
  {
    name: "Lanternwood season 1", folder: "Films", added: 0.2, have: 0.58, state: 1,
    down: 4.6 * MB, up: 260 * KB, ratio: 0.21, peers: 17, seen: 38,
    files: [...episodes("Lanternwood", 10, 1.1 * GB, [8, 9]), ["Artwork/Cover.jpg", 3.1 * MB]],
  },
  {
    name: "mirelle-linux-12.4-amd64.iso", folder: "Downloads", added: 0.01, have: 0.72, state: 1,
    down: 8.2 * MB, up: 1.1 * MB, ratio: 0.12, peers: 31, seen: 140, version: "hybrid",
    webSeeds: ["https://mirror.mirelle.example/iso/", "https://cdn.mirelle.example/12.4/"],
    files: [["mirelle-linux-12.4-amd64.iso", 3.4 * GB]],
  },
  {
    name: "Moonforge soundtrack", folder: "Music", added: 6, have: 1, state: 1,
    up: 1.9 * MB, ratio: 3.42, peers: 9, seen: 44,
    files: [...tracks(["First Light", "The Anvil", "Silver Roads", "Under Two Moons", "Embers", "Tide Bell", "The Long Forge", "Quiet Orbit", "Homeward"]), ["Booklet.pdf", 18 * MB], ["Cover.jpg", 2.4 * MB]],
  },
  {
    name: "Tidewater field recordings", folder: "Music", added: 19, have: 1, state: 1,
    up: 640 * KB, ratio: 1.87, peers: 5, seen: 23,
    files: tracks(["Harbour at Dawn", "Rain on Canvas", "Night Ferry", "Reeds", "Low Tide", "Gulls"]),
  },
  {
    name: "Open atlas map tiles", folder: "Downloads", added: 33, have: 1, state: 1,
    up: 310 * KB, ratio: 5.06, peers: 4, seen: 57, version: "v2",
    files: [["north.mbtiles", 5.2 * GB], ["south.mbtiles", 4.1 * GB], ["legend.pdf", 11 * MB]],
  },
  {
    name: "Paperlight animation tests", folder: "Films", added: 1.1, have: 0.44, state: 3,
    down: 3.1 * MB, up: 90 * KB, ratio: 0.33, peers: 12, seen: 29,
    files: episodes("Paperlight", 6, 420 * MB),
  },
  {
    name: "Brassbound sample library", folder: "Music", added: 2.3, have: 0.12, state: 0,
    down: 5.4 * MB, up: 120 * KB, ratio: 0.02, peers: 14, seen: 35, private: true,
    files: [["Brass/Horns.wav", 1.8 * GB], ["Brass/Trombones.wav", 1.5 * GB], ["Strings/Cellos.wav", 2.2 * GB], ["Licence.txt", 4 * KB]],
  },
  {
    name: "Winter lectures 2025", folder: "Downloads", added: 48, have: 1, state: 3, ratio: 2.1, seen: 18,
    files: Array.from({ length: 12 }, (_, i): FileSpec => [`Lecture ${String(i + 1).padStart(2, "0")}.mp4`, (310 + i * 9) * MB]),
  },
];

/** What Add torrent offers when nothing was pasted. */
export const SAMPLE: Spec = {
  name: "Glasshouse garden documentary", folder: "Films", added: 0, have: 0, state: 1,
  down: 9.4 * MB, up: 200 * KB, peers: 22, seen: 53, version: "hybrid",
  webSeeds: ["https://files.glasshouse.example/"],
  files: [
    ["Glasshouse part 1.mkv", 1.6 * GB],
    ["Glasshouse part 2.mkv", 1.7 * GB],
    ["Extras/Seed catalogue.pdf", 42 * MB],
    ["Extras/Time lapse.mp4", 380 * MB],
    ["Subtitles/English.srt", 71 * KB],
  ],
};
export const SAMPLE_LINK = "magnet:?xt=urn:btih:7c1f0e5d9a3b2846e0d1c5f7a9b8036421ec5d7f&dn=Glasshouse+garden+documentary";

/** Country, first bytes of an example address, and how far away it answers (ms). */
export const PLACES: [string, number][] = [
  ["DE", 18], ["NL", 22], ["FR", 31], ["SE", 36], ["HU", 9], ["PL", 27], ["GB", 38], ["ES", 44],
  ["US", 112], ["CA", 124], ["BR", 205], ["JP", 246], ["AU", 291], ["KR", 238],
];
export const CLIENTS = ["Membrane 0.5.0", "qBittorrent 5.1.2", "Transmission 4.0.6", "libtorrent 2.0.11", "BiglyBT 3.8", "Deluge 2.2.0"];
export const TRACKERS = [
  "udp://tracker.lanternwood.example:6969/announce",
  "https://announce.moonforge.example/announce",
  "udp://open.tidewater.example:1337/announce",
  "udp://old.paperlight.example:80/announce",
];
export const PRIVATE_TRACKER = "https://members.brassbound.example/announce";

export const FEEDS = [
  { id: 1, name: "Lanternwood releases", rawUrl: "https://lanternwood.example/feed.xml", hue: 212 },
  { id: 2, name: "Mirelle Linux", rawUrl: "https://mirelle.example/releases.rss", hue: 152 },
  { id: 3, name: "Open film club", rawUrl: "https://films.starfall.example/rss", hue: 28 },
];
/** Feed, title, size, hours ago, state (feeds.ts), tag. */
export const ITEMS: [number, string, string, number, number, string][] = [
  [1, "Lanternwood S02E03 1080p", "1.2 GB", 2, 1, "Added by Lanternwood"],
  [3, "Glasshouse garden documentary", "3.7 GB", 5, 0, ""],
  [2, "Mirelle Linux 12.5 beta 1", "3.5 GB", 7, 0, ""],
  [1, "Lanternwood S02E03 480p", "310 MB", 9, 3, "Skipped by Lanternwood: too small"],
  [3, "Harbour lights (short)", "640 MB", 27, 4, ""],
  [1, "Lanternwood S02E02 1080p", "1.1 GB", 30, 1, "Added by Lanternwood"],
  [2, "Mirelle Linux 12.4", "3.4 GB", 33, 2, "Added"],
  [3, "Starfall (open film, 2160p)", "9.4 GB", 50, 2, "Added"],
];
