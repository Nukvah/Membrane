// Design mockup data for the Feeds page (RSS). Made-up feeds and releases only.
// Replaced by FeedsData from the Rust side once the design is approved and built.

export type Feed = {
  name: string;
  /** Monogram tile colour. */
  hue: number;
  url: string;
  fresh: number;
  items: number;
  every: string;
  checked: string;
  error?: string;
};

export const FEEDS: Feed[] = [
  { name: "Moonforge Releases", hue: 222, url: "https://releases.moonforge.example/rss", fresh: 3, items: 48, every: "every 30 min", checked: "checked 16:21" },
  { name: "Northwind Linux", hue: 152, url: "https://northwind-linux.example/torrents.xml", fresh: 2, items: 36, every: "every 6 h · the feed asks for it", checked: "checked 14:02" },
  { name: "Open Lens Podcast", hue: 28, url: "https://openlens.example/feed/torrent", fresh: 1, items: 120, every: "every 30 min", checked: "checked 16:21" },
  { name: "Quiet Films Archive", hue: 280, url: "https://quietfilms.example/atom", fresh: 0, items: 200, every: "every 1 h", checked: "checked 15:58" },
  { name: "Tinker Tracker", hue: 0, url: "https://tinker.example/rss?passkey=•••••", fresh: 0, items: 0, every: "every 30 min", checked: "", error: "Not reachable · trying again at 16:50" },
];

/** 0 new, 1 added by a rule, 2 added by hand, 3 skipped by a rule, 4 seen, 5 failed. */
export type Item = {
  title: string;
  feed: number;
  size: string;
  time: string;
  day: string;
  state: 0 | 1 | 2 | 3 | 4 | 5;
  note?: string;
};

export const ITEMS: Item[] = [
  { title: "Moonforge S02E06 The Glass Orchard 1080p WEB", feed: 0, size: "1.4 GB", time: "16:12", day: "Today", state: 1, note: "Moonforge 1080p" },
  { title: "Moonforge S02E06 The Glass Orchard 720p WEB", feed: 0, size: "820 MB", time: "16:12", day: "Today", state: 3, note: "has 720p" },
  { title: "Open Lens #214: Cameras that see heat", feed: 2, size: "96 MB", time: "15:40", day: "Today", state: 0 },
  { title: "Northwind Linux 24.10.2 amd64 DVD", feed: 1, size: "4.7 GB", time: "13:55", day: "Today", state: 0 },
  { title: "Northwind Linux 24.10.2 arm64 netinst", feed: 1, size: "612 MB", time: "13:55", day: "Today", state: 0 },
  { title: "Moonforge S02E06 The Glass Orchard 1080p WEB REPACK", feed: 0, size: "1.4 GB", time: "11:03", day: "Today", state: 3, note: "S02E06 again" },
  { title: "Moonforge Behind the Scenes 02 1080p", feed: 0, size: "640 MB", time: "09:30", day: "Today", state: 0 },
  { title: "The Lantern Keeper (1931) restored 1080p", feed: 3, size: "2.1 GB", time: "22:47", day: "Yesterday", state: 2 },
  { title: "Moonforge S02E05 Salt and Signal 1080p WEB", feed: 0, size: "1.3 GB", time: "21:10", day: "Yesterday", state: 1, note: "Moonforge 1080p" },
  { title: "Open Lens #213: Glass, sand and light", feed: 2, size: "91 MB", time: "18:05", day: "Yesterday", state: 4 },
  { title: "Paper Boats (1928) restored 720p", feed: 3, size: "1.2 GB", time: "12:30", day: "Yesterday", state: 5, note: "The .torrent link answered 404" },
  { title: "Northwind Linux 24.10.1 amd64 DVD", feed: 1, size: "4.6 GB", time: "Dec 19", day: "Dec 19", state: 4 },
  { title: "Open Lens #212: The quiet microphone", feed: 2, size: "88 MB", time: "Dec 19", day: "Dec 19", state: 4 },
];

export type Rule = { name: string; on: boolean; feeds: string; added: string };

export const RULES: Rule[] = [
  { name: "Moonforge 1080p", on: true, feeds: "Moonforge Releases", added: "12 added" },
  { name: "Northwind amd64 DVD", on: true, feeds: "Northwind Linux", added: "4 added" },
  { name: "Open Lens, every episode", on: false, feeds: "Open Lens Podcast", added: "paused" },
];

/** The preview under the rule: what it does with the items in its feeds right now. */
export const PREVIEW: { title: string; take: boolean; why: string; hits: string[] }[] = [
  { title: "Moonforge S02E06 The Glass Orchard 1080p WEB", take: true, why: "added at 16:12", hits: ["Moonforge", "1080p"] },
  { title: "Moonforge S02E06 The Glass Orchard 720p WEB", take: false, why: "has 720p", hits: ["Moonforge"] },
  { title: "Moonforge S02E06 The Glass Orchard 1080p WEB REPACK", take: false, why: "S02E06 already added", hits: ["Moonforge", "1080p"] },
  { title: "Moonforge S02E05 Salt and Signal 1080p WEB", take: true, why: "added yesterday", hits: ["Moonforge", "1080p"] },
  { title: "Moonforge S02E04 Lanterns 1080p WEB", take: true, why: "added Dec 7", hits: ["Moonforge", "1080p"] },
];
