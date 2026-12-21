# A made-up library like a big one: 74 small torrents and one of 68,258 files.
import hashlib, json, os, sys
def b(x):
    if isinstance(x, int): return b"i%de" % x
    if isinstance(x, str): x = x.encode()
    if isinstance(x, bytes): return b"%d:" % len(x) + x
    if isinstance(x, list): return b"l" + b"".join(map(b, x)) + b"e"
    return b"d" + b"".join(b(k) + b(x[k]) for k in sorted(x)) + b"e"
out = sys.argv[1]; os.makedirs(out, exist_ok=True); L = []
def add(name, files, pl):
    total = sum(f["length"] for f in files); n = -(-total // pl)
    info = {"name": name, "piece length": pl, "pieces": os.urandom(20 * n), "files": files}
    h = hashlib.sha1(b(info)).hexdigest()
    open(f"{out}/{h}.torrent", "wb").write(b({"info": info}))
    L.append(dict(id=len(L), info_hash=h, folder=f"C:\\nodata\\{len(L)}", paused=True, trackers=[], web_seeds=[]))
S = 6909866
add("Moonforge Archive", [{"length": S, "path": [f"[Mirelle] Moonforge tales, volume {i//500:04} (collected edition)",
    f"Moonforge tales v{i//500:04} - page {i:05} {'x' * (i * 7919 % 40)}.jpg"]} for i in range(68258)], 4194304)
for k in range(74): add(f"Starfall {k:02}", [{"length": 2_600_000_000, "path": ["Starfall.bin"]}, {"length": 9, "path": ["notes.txt"]}], 1048576)
json.dump(dict(version=1, torrents=L), open(f"{out}/torrents.json", "w"))
