```sh
cargo run --release -p membrane-app -- [--dir DOWNLOAD_DIR] [--state STATE_DIR | --no-state] [MAGNET | URL | FILE.torrent]...
```

On Linux the build needs the fontconfig and xkbcommon development packages
(`libfontconfig-dev libxkbcommon-dev` on Debian). On Windows it needs the MSVC toolchain.

| | Windows | Linux |
|---|---|---|
| Downloads (or the folder in Settings, or `--dir`) | `Downloads\Membrane` | `~/Downloads/Membrane` |
| Settings | `%APPDATA%\Membrane\settings.toml` | `~/.config/membrane/settings.toml` |
| Torrent list and progress | `%APPDATA%\Membrane` | `~/.local/share/membrane` |

`--state` keeps everything in another folder; `--no-state` keeps nothing. `--quit` asks the
running Membrane to quit and waits until it has.

On Windows a release build has no console window. Started from a terminal it still writes its
log there (after the prompt returns); `2> log.txt` sends it to a file.

On Linux the file pickers use the desktop portal (`xdg-desktop-portal`, installed with GNOME, KDE
and most desktops). Dropping `.torrent` files on the window works on Windows, X11 and
Wayland; under Wayland a magnet link dragged from a browser can be dropped too.

Environment variables, test swarms and memory checks: [Development](Development.md).
