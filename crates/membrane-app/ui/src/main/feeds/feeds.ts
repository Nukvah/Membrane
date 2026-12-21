// What the Feeds page is shown (FeedsData, filled by feeds_view.rs).

export type Feed = {
  id: number;
  name: string;
  /** Passkeys masked. */
  url: string;
  rawUrl: string;
  hue: number;
  fresh: number;
  items: number;
  every: string;
  /** Its own interval in minutes; 0 follows Settings › Feeds. */
  everyMin: number;
  /** What the feed asks for (minutes); 0 for nothing. */
  ttl: number;
  checked: string;
  error: string;
  busy: boolean;
};

/** state: 0 new, 1 added by a rule, 2 added, 3 skipped, 4 seen, 5 failed, 6 waiting. */
export type Item = {
  feed: number;
  /** Kept as text: it is a 64-bit number. */
  key: string;
  title: string;
  link: string;
  size: string;
  day: string;
  time: string;
  state: number;
  tag: string;
  page: boolean;
};

export type RuleRow = { id: number; name: string; on: boolean; sub: string };

/** A feed's monogram colour; grey while it fails. */
export const tint = (f: Feed) => (f.error ? "var(--ink-faint)" : `hsl(${f.hue} 62% 46%)`);

/** Check every, in minutes (0 for the default). */
export const EVERY = [0, 15, 30, 60, 360];
export const everyLabel = (m: number, def: number) => (m === 0 ? `Default (${short(def)})` : short(m));
export const short = (m: number) => (m % 60 === 0 ? `${m / 60} h` : `${m} min`);
