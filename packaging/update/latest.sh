#!/bin/sh
# Writes latest.json and its signature, the two files Membrane's update check reads from
# https://github.com/Nukvah/membrane/releases/latest/download/. Run by the release job in
# .github/workflows/package.yml once both packages are built.
#
#   packaging/update/latest.sh VERSION DIST_DIR KEY_FILE
#
# DIST_DIR holds Membrane-VERSION-setup-x64.exe and membrane_VERSION-1_amd64.deb; the two files
# are written next to them. KEY_FILE is the Ed25519 private key (PEM) whose public half is
# built into the app (crates/membrane-app/src/update.rs `PUBLIC_KEY`). The release notes
# shown in the app are the "- " lines of docs/releases/VERSION.md, if that file exists.
set -eu

version=${1:?"usage: latest.sh VERSION DIST_DIR KEY_FILE"}
dist=${2:?"usage: latest.sh VERSION DIST_DIR KEY_FILE"}
key=${3:?"usage: latest.sh VERSION DIST_DIR KEY_FILE"}
root=$(cd "$(dirname "$0")/../.." && pwd)

python3 - "$version" "$dist" "$root/docs/releases/$version.md" <<'PY'
import datetime, hashlib, json, os, sys
version, dist, notes_file = sys.argv[1:4]
base = f"https://github.com/Nukvah/membrane/releases/download/v{version}/"
def asset(name):
    path = os.path.join(dist, name)
    with open(path, "rb") as f:
        data = f.read()
    return {"url": base + name, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
notes = []
if os.path.exists(notes_file):
    with open(notes_file, encoding="utf-8") as f:
        notes = [l[2:].strip() for l in f if l.startswith("- ")]
manifest = {
    "version": version,
    "date": datetime.date.today().isoformat(),
    "notes": notes[:6],
    "page": f"https://github.com/Nukvah/membrane/releases/tag/v{version}",
    "windows": asset(f"Membrane-{version}-setup-x64.exe"),
    "deb": asset(f"membrane_{version}-1_amd64.deb"),
}
with open(os.path.join(dist, "latest.json"), "w", encoding="utf-8") as f:
    json.dump(manifest, f, indent=1)
PY

# Ed25519 over the whole file, base64.
openssl pkeyutl -sign -inkey "$key" -rawin -in "$dist/latest.json" | base64 -w0 > "$dist/latest.json.sig"
echo "$dist/latest.json"
