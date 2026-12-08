"""Builds the app icons from the two 1024 px masters in this folder.

  membrane-tile.png         the M on its dark squircle: app icon (.exe, window, in-app logo, Linux menu)
  membrane-tray-black.png   the dark M alone, for light taskbars
  membrane-tray-white.png   the light M alone, for dark taskbars

Writes crates/membrane-app/data/icon/{app,tray-black,tray-white}-N.png and membrane.ico.
Usage: python3 -I tools/icon/make_icons.py   (from the repository root; needs Pillow)
"""
import io
import struct
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
OUT = HERE.parent.parent / "crates/membrane-app/data/icon"
# 40 to 96 also cover the in-app logo (38 and 44 px) at 100% to 200% scaling.
APP_SIZES = [16, 20, 24, 32, 40, 48, 56, 64, 80, 96, 128, 256]
TRAY_SIZES = [16, 20, 22, 24, 32, 40, 48, 64, 80, 96, 128, 192]
ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 256]


def scaled(master: Image.Image, size: int) -> Image.Image:
    return master.resize((size, size), Image.LANCZOS)


def png_bytes(im: Image.Image) -> bytes:
    buf = io.BytesIO()
    im.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def write_ico(path: Path, images: list[Image.Image]) -> None:
    # PNG-compressed entries (Windows Vista and later read them at every size).
    blobs = [png_bytes(im) for im in images]
    head = struct.pack("<HHH", 0, 1, len(blobs))
    offset = 6 + 16 * len(blobs)
    entries = b""
    for im, blob in zip(images, blobs):
        w = im.width if im.width < 256 else 0
        entries += struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    path.write_bytes(head + entries + b"".join(blobs))


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    tile = Image.open(HERE / "membrane-tile.png").convert("RGBA")
    for s in APP_SIZES:
        (OUT / f"app-{s}.png").write_bytes(png_bytes(scaled(tile, s)))
    for shade in ["black", "white"]:
        master = Image.open(HERE / f"membrane-tray-{shade}.png").convert("RGBA")
        for s in TRAY_SIZES:
            (OUT / f"tray-{shade}-{s}.png").write_bytes(png_bytes(scaled(master, s)))
    write_ico(OUT / "membrane.ico", [scaled(tile, s) for s in ICO_SIZES])


if __name__ == "__main__":
    main()
