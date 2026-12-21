// What the Watched folders page is shown (WatchData, filled by watch_view.rs).

/** state: 0 watching, 1 paused, 2 not found (drive or share gone), 3 network drive (looked at now and then). */
export type Folder = {
  id: number;
  name: string;
  path: string;
  state: number;
  /** One line under the name: "Watching · 23 added", "Not found · …". */
  sub: string;
  added: number;
  /** Files that went wrong and are waiting for you. */
  problems: number;
};

/** state: 0 added, 1 already in the list, 2 not a torrent, 3 waiting (still being written),
 *  4 couldn't add (no space, folder gone…), 5 held (too many at once: asks first). */
export type Seen = {
  folder: number;
  key: string;
  file: string;
  /** The torrent's name once read; empty when the file isn't a torrent. */
  name: string;
  magnet: boolean;
  size: string;
  day: string;
  time: string;
  state: number;
  tag: string;
  /** What happened to the file afterwards: "Left where it is", "Moved to the Recycle Bin"… */
  after: string;
};

/** The picked folder's settings. after: 0 leave it, 1 rename to .added, 2 Recycle Bin / Trash. */
export type Editor = {
  id: number;
  name: string;
  path: string;
  on: boolean;
  state: number;
  since: string;
  subfolders: boolean;
  magnets: boolean;
  folderLabel: string;
  folderPath: string;
  folderFav: boolean;
  folderDefault: boolean;
  paused: boolean;
  after: number;
  /** Torrent files that were already in the folder when it was added: asks once. */
  existing: number;
  how: string;
  favorites: { label: string; path: string }[];
  held: number;
};
