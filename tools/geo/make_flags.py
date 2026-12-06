"""Builds crates/membrane-app/data/flags.bin from flag-icons' 4x3 SVGs (MIT).

    python3 -I make_flags.py FLAG_ICONS_DIR/flags/4x3 OUT.bin

Needs `resvg` (cargo install resvg) and Pillow. Each flag becomes a 42x28 PNG
(21x14 at 2x) with rounded corners and a thin outline, as in docs/design.

Format: b"MBFL1", u16 n, n x (2-byte code, u32 offset, u32 length), then the PNGs.
"""
import io
import os
import struct
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw

W, H, R = 42, 28, 6


def render(svg):
    # Drawn at 4x and scaled down, so the rounded corners are smooth.
    s = 4
    with tempfile.TemporaryDirectory() as d:
        png = os.path.join(d, "f.png")
        subprocess.run(["resvg", "-w", str(W * s), svg, png], check=True, capture_output=True)
        img = Image.open(png).convert("RGBA")
    top = (img.height - H * s) // 2
    img = img.crop((0, top, W * s, top + H * s))
    box = (0, 0, W * s - 1, H * s - 1)
    mask = Image.new("L", img.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, R * s, fill=255)
    out = Image.new("RGBA", img.size, (0, 0, 0, 0))
    out.paste(img, (0, 0), mask)
    ImageDraw.Draw(out).rounded_rectangle(box, R * s, outline=(20, 24, 22, 70), width=2 * s)
    out = out.resize((W, H), Image.LANCZOS)
    buf = io.BytesIO()
    out.save(buf, "PNG", optimize=True)
    return buf.getvalue()


def main():
    src = sys.argv[1]
    codes = sorted(
        f[:-4] for f in os.listdir(src) if f.endswith(".svg") and len(f) == 6
    )
    blobs = [(c.upper(), render(os.path.join(src, c + ".svg"))) for c in codes]
    head = 5 + 2 + len(blobs) * 10
    out = bytearray(b"MBFL1") + struct.pack("<H", len(blobs))
    off = head
    for c, b in blobs:
        out += c.encode("ascii") + struct.pack("<II", off, len(b))
        off += len(b)
    for _, b in blobs:
        out += b
    open(sys.argv[2], "wb").write(out)
    print(f"{len(blobs)} flags, {len(out)} bytes")


main()
