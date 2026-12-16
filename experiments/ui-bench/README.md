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
