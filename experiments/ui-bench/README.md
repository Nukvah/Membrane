# UI memory prototype: Slint vs iced

Throwaway. The main window (sidebar, torrent list, details panel) with placeholder names and
icons, built twice to compare memory. Not part of the main workspace and not shipped.

- `slint-proto`: Slint 1.19 with the same features as membrane-app (winit, software renderer).
- `iced-proto`: iced 0.14. `--features software` (default) is the CPU renderer (tiny-skia);
  `--no-default-features --features gpu` adds wgpu.

Both show 61 rows and 12 files, at 1280×800. `MEMBRANE_PROTO_SCROLL=1` scrolls the list up and
down continuously, for a "while scrolling" figure.

```
cargo build --release
cargo build --release -p iced-proto --no-default-features --features gpu --target-dir target-gpu
# Linux
python3 tools/measure.py slint target/release/slint-proto
# Windows
powershell -File tools\measure.ps1 -Label slint -Exe target\release\slint-proto.exe
```

## Swarm view (iced Canvas, CPU renderer)

`cargo run --release -p iced-proto --bin swarm`: peers around you in 3D, pieces flying both
ways, drag to rotate, click a peer to inspect it. Placeholder peers (documentation addresses).
It prints frames per second and frame gaps every 5 s.

- `MEMBRANE_PROTO_SIZE=1920x1080` sets the window size, `MEMBRANE_PROTO_FPS` the animation rate,
  `MEMBRANE_PROTO_SECONDS` quits after that long, `SWARM_NO_LABELS=1` hides the peer labels.
- Windows: `powershell -File tools\swarm-measure.ps1 -Exe target\release\swarm.exe -Size 1920x1080`

## Tauri

`tauri-proto`: the same window as HTML/CSS in a Tauri 2 web view (WebView2 on Windows,
WebKitGTK on Linux). `MEMBRANE_PROTO_SCROLL=1` scrolls at a fixed 750 px/s and shows frames per
second in the corner. On Windows, `tools\measure-tree.ps1` adds up the program and all the
WebView2 processes it starts, as Task Manager's Memory column counts them.
