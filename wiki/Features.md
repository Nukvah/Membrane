- **Add torrents** with the button (Ctrl+O), by pasting a magnet link or `.torrent` path anywhere
  (Ctrl+V), or by dropping `.torrent` files on the window. Pick files, the save folder (with
  favourites) and whether to start right away; magnets fetch their file list while the dialog is open.
- **The list:** pause, resume and remove one or many torrents, filter (Downloading, Seeding, Paused,
  Completed, Errors, starred folders), search by name and sort by size, progress, status, speed,
  time left, peers, ratio, date added or name. Errors such as a full disk or a missing folder
  show on the row. Everything is kept across restarts without rechecking every piece.
- **Detail panel** for the selected torrent, with its speed over the last minute, progress,
  peers, ratio and folder on top:
  - **Overview:** live pieces map and the fastest peers.
  - **Trackers:** status, seeds, leeches and next announce, errors in words; add a tracker.
  - **Peers:** country flag, client, progress, speeds, uTP or TCP, encrypted or not.
  - **Files:** tree with checkboxes, progress and priority, search, rename.
- **Statistics:** what was downloaded and uploaded per day and month.
- **Right-click menus** for torrents and files, per-torrent options, sequential download,
  **create a torrent** and **export the .torrent**.
- **Settings**, applied right away:
  - **Speed & data:** a monthly data cap with usage per day and an action at the cap,
    speed limits, scheduled limits, connection limits and a download queue.
  - **General:** save folders, listening port, UPnP, DHT / peer exchange / local discovery,
    connection encryption (off, allowed, required), seeding goals, open at login, notifications, theme (light, dark, follow the system).
  - **Remote:** a web interface: a page any browser on your network (a phone, another
    computer) can open with a password, to see the list, add, pause, resume and remove.
    Or Linked: pair two Membranes with a one-time code, then pick the other computer in the
    sidebar to see its list here and add, pause, resume and remove there, over an encrypted
    connection.
  - **Import:** bring torrents over from qBittorrent or Transmission with their folders,
    file names, progress and labels, so finished data is reused instead of downloaded again.
- **Desktop:** tray icon with speeds and Pause all, close to tray, one window that takes over
  magnet links and `.torrent` files opened from elsewhere, and a handler for both.

<p align="center">
  <img src="../docs/screenshots/settings-general.png" width="49%" alt="Settings, General">
  <img src="../docs/screenshots/settings-import.png" width="49%" alt="Settings, Import from qBittorrent">
</p>
