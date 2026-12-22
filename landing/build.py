"""Writes the landing page (https://nukvah.github.io/Membrane/) into a folder, with the
downloads of the newest release:

    gh api repos/Nukvah/Membrane/releases/latest | python3 landing/build.py site

A download the release doesn't have links to the releases page instead, so a missing file
never stops the package source from being published with it.
"""
import html
import json
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).parent
SCREENSHOT = HERE.parent / "docs/screenshots/demo-dark.webp"
NOT_SERVED = {"build.py", "index.html"}
RELEASES = "https://github.com/Nukvah/Membrane/releases/latest"


def values(release):
    out = {"version": release.get("tag_name", "").removeprefix("v")}
    for system, suffix in (("windows", "-setup-x64.exe"), ("debian", "_amd64.deb")):
        asset = next((a for a in release.get("assets", []) if a["name"].endswith(suffix)), None)
        out[f"{system}_url"] = asset["browser_download_url"] if asset else RELEASES
        out[f"{system}_size"] = f", {asset['size'] / 1e6:.1f} MB" if asset else ""
    return out


def main():
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    page = (HERE / "index.html").read_text(encoding="utf-8")
    for name, value in values(json.load(sys.stdin)).items():
        page = page.replace("{{" + name + "}}", html.escape(value))
    if "{{" in page:
        sys.exit("landing/index.html has a placeholder build.py doesn't know")
    (out / "index.html").write_text(page, encoding="utf-8")
    for file in HERE.iterdir():
        if file.is_file() and file.name not in NOT_SERVED:
            shutil.copy(file, out)
    shutil.copy(SCREENSHOT, out / "app.webp")


main()
