#!/usr/bin/env python3
"""Interop swarm: Membrane against other torrent clients, without any internet traffic.

    python3 tools/interop/interop.py [--keep] [--work DIR] [--size-mb N] [--encryption off|allowed|required]
                                     [--tcp-only | --utp-only] [--version v1|v2|hybrid]

Starts qBittorrent and Transmission in Docker containers (host network, so everything is on
127.0.0.1), a tiny HTTP tracker in this script, and Membrane's engine through the
`interop_peer` example. DHT, peer exchange and local discovery are off everywhere, so the
tracker is the only way the clients find each other. Encryption is left at "allowed" in
both other clients; Membrane's comes from --encryption.

Four made-up torrents:
  from-membrane  Membrane seeds, qBittorrent and Transmission download
  from-qbit      qBittorrent seeds, Membrane downloads
  from-tr        Transmission seeds, Membrane downloads
  from-both      qBittorrent and Transmission seed, Membrane downloads from both

With --utp-only, Membrane neither listens on nor dials TCP, so every transfer it takes part in
runs over uTP: a check of its uTP against libtorrent's (qBittorrent) and libutp (Transmission).

Every download is compared byte for byte with the original. Prints a table with the time
each torrent took, Membrane's bytes on the wire against the payload, and its peak memory,
and writes the same as JSON to WORK/result.json (and to --json PATH). Exits 1 if anything failed or timed out.

Needs Docker (images linuxserver/qbittorrent and linuxserver/transmission from Docker Hub)
and a release build of the example, which the script makes with cargo.
"""

import argparse
import base64
import hashlib
import http.server
import json
import os
import random
import shutil
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

TRACKER_PORT = 16969
MEMBRANE_PORT = 16882
QBIT_PORT, QBIT_WEB = 16881, 18080
TR_PORT, TR_RPC = 15413, 19091
QBIT_IMAGE = "docker.io/linuxserver/qbittorrent:latest"
TR_IMAGE = "docker.io/linuxserver/transmission:latest"
QBIT_NAME, TR_NAME = "membrane-interop-qbit", "membrane-interop-tr"
TIMEOUT_S = 360


# ---------------------------------------------------------------- bencode


def bencode(v) -> bytes:
    if isinstance(v, int):
        return b"i%de" % v
    if isinstance(v, str):
        v = v.encode()
    if isinstance(v, bytes):
        return b"%d:%s" % (len(v), v)
    if isinstance(v, list):
        return b"l" + b"".join(bencode(x) for x in v) + b"e"
    if isinstance(v, dict):
        items = sorted((k.encode() if isinstance(k, str) else k, x) for k, x in v.items())
        return b"d" + b"".join(bencode(k) + bencode(x) for k, x in items) + b"e"
    raise TypeError(type(v))


# ---------------------------------------------------------------- made-up torrents


BLOCK = 16 << 10


def _pair(a: bytes, b: bytes) -> bytes:
    return hashlib.sha256(a + b).digest()


def _root(nodes: list[bytes], pad: bytes) -> bytes:
    """The root over nodes padded to a power of two with pad (BEP 52)."""
    while len(nodes) > 1:
        if len(nodes) % 2:
            nodes = nodes + [pad]
        nodes = [_pair(nodes[i], nodes[i + 1]) for i in range(0, len(nodes), 2)]
        pad = _pair(pad, pad)
    return nodes[0]


def _zero_root(levels: int) -> bytes:
    h = bytes(32)
    for _ in range(levels):
        h = _pair(h, h)
    return h


def merkle(path: Path, piece: int) -> tuple[bytes, bytes]:
    """A file's pieces root and piece layer (empty when it fits in one piece)."""
    leaves = []
    with open(path, "rb") as f:
        while block := f.read(BLOCK):
            leaves.append(hashlib.sha256(block).digest())
    per = piece // BLOCK
    if len(leaves) <= per:
        return _root(leaves, bytes(32)), b""
    layer = [_root(leaves[i:i + per] + [bytes(32)] * (per - len(leaves[i:i + per])), bytes(32))
             for i in range(0, len(leaves), per)]
    return _root(layer, _zero_root(per.bit_length() - 1)), b"".join(layer)


def make_torrent(base: Path, name: str, files: list[tuple[str, int]], piece: int, seed: int,
                 version: str = "v1"):
    """Writes the files under base/name (or base/name itself for one file) and returns
    (torrent bytes, wire info hash hex, {relative path: sha256}). `version` v2 or hybrid makes
    a BEP 52 torrent; the wire hash is then the v1 one (hybrid) or the v2 one cut to 20 bytes."""
    rnd = random.Random(seed)
    single = len(files) == 1 and files[0][0] == ""
    if version != "v1":
        # A v2 file tree is a dictionary, so in sorted order; a hybrid's v1 list must match it.
        files = sorted(files, key=lambda f: [p.encode() for p in f[0].split("/")])
    paths, sums = [], {}
    for rel, size in files:
        p = base / name if single else base / name / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        h = hashlib.sha256()
        with open(p, "wb") as f:
            left = size
            while left:
                chunk = rnd.randbytes(min(left, 1 << 20))
                f.write(chunk)
                h.update(chunk)
                left -= len(chunk)
        paths.append(p)
        sums[name if single else f"{name}/{rel}"] = h.hexdigest()
    # A hybrid pads every file but the last to a piece boundary (BEP 47), so its v1 pieces
    # line up with each file's v2 tree.
    hybrid = version == "hybrid"
    pieces, buf = [], b""
    v1_files = []
    for i, (p, (rel, size)) in enumerate(zip(paths, files)):
        v1_files.append({"length": size, "path": rel.split("/")})
        with open(p, "rb") as f:
            while chunk := f.read(1 << 20):
                buf += chunk
                while len(buf) >= piece:
                    pieces.append(hashlib.sha1(buf[:piece]).digest())
                    buf = buf[piece:]
        pad = (-size) % piece
        if hybrid and pad and i < len(files) - 1:
            v1_files.append({"length": pad, "path": [".pad", str(pad)], "attr": "p"})
            buf += bytes(pad)
            while len(buf) >= piece:
                pieces.append(hashlib.sha1(buf[:piece]).digest())
                buf = buf[piece:]
    if buf:
        pieces.append(hashlib.sha1(buf).digest())
    info = {"name": name, "piece length": piece}
    if version != "v2":
        info["pieces"] = b"".join(pieces)
        if single:
            info["length"] = files[0][1]
        else:
            info["files"] = v1_files
    meta = {"announce": f"http://127.0.0.1:{TRACKER_PORT}/announce", "info": info}
    if version != "v1":
        tree, layers = {}, {}
        for p, (rel, size) in zip(paths, files):
            root, layer = merkle(p, piece)
            if layer:
                layers[root] = layer
            node = tree
            for part in ([name] if single else rel.split("/"))[:-1]:
                node = node.setdefault(part, {})
            node[name if single else rel.split("/")[-1]] = {"": {"length": size, "pieces root": root}}
        info["meta version"] = 2
        info["file tree"] = tree
        meta["piece layers"] = layers
    raw_info = bencode(info)
    wire = hashlib.sha256(raw_info).hexdigest()[:40] if version == "v2" else hashlib.sha1(raw_info).hexdigest()
    return bencode(meta), wire, sums


# ---------------------------------------------------------------- tracker


class Tracker(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", TRACKER_PORT), TrackerHandler)
        self.lock = threading.Lock()
        self.swarms: dict[bytes, dict[tuple[str, int], float]] = {}
        self.announces: dict[str, int] = {}


class TrackerHandler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(u.query, encoding="latin-1")
        try:
            ih = q["info_hash"][0].encode("latin-1")
            port = int(q["port"][0])
        except (KeyError, ValueError):
            return self.reply({"failure reason": "bad announce"})
        ip = self.client_address[0]
        agent = self.headers.get("User-Agent", "?").split("/")[0]
        srv: Tracker = self.server
        with srv.lock:
            srv.announces[agent] = srv.announces.get(agent, 0) + 1
            swarm = srv.swarms.setdefault(ih, {})
            if q.get("event", [""])[0] == "stopped":
                swarm.pop((ip, port), None)
            else:
                swarm[(ip, port)] = time.time()
            others = [a for a in swarm if a != (ip, port)]
        peers = b"".join(
            bytes(int(x) for x in a.split(".")) + p.to_bytes(2, "big") for a, p in others
        )
        self.reply({"interval": 10, "min interval": 5, "peers": peers})

    def reply(self, d):
        body = bencode(d)
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


# ---------------------------------------------------------------- clients


def docker(*args, check=True):
    return subprocess.run(["docker", *args], check=check, capture_output=True, text=True)


def start_qbit(work: Path, tcp_only: bool):
    conf = work / "qbit/config/qBittorrent"
    conf.mkdir(parents=True, exist_ok=True)
    (work / "qbit/downloads").mkdir(parents=True, exist_ok=True)
    (conf / "qBittorrent.conf").write_text(
        f"""[BitTorrent]
Session\\Port={QBIT_PORT}
Session\\DHTEnabled=false
Session\\PeXEnabled=false
Session\\LSDEnabled=false
Session\\Encryption=0
Session\\MultiConnectionsPerIp=true
Session\\QueueingSystemEnabled=false
Session\\DefaultSavePath=/downloads
Session\\TempPathEnabled=false
Session\\SSRFMitigation=false
Session\\BlockPeersOnPrivilegedPorts=false
Session\\AnonymousModeEnabled=false
Session\\BTProtocol={'TCP' if tcp_only else 'Both'}

[LegalNotice]
Accepted=true

[Preferences]
WebUI\\Port={QBIT_WEB}
WebUI\\LocalHostAuth=false
WebUI\\HostHeaderValidation=false
WebUI\\CSRFProtection=false
"""
    )
    uid, gid = os.getuid(), os.getgid()
    docker("rm", "-f", QBIT_NAME, check=False)
    docker(
        "run", "-d", "--name", QBIT_NAME, "--network", "host",
        "-e", f"PUID={uid}", "-e", f"PGID={gid}", "-e", "TZ=Etc/UTC",
        "-e", f"WEBUI_PORT={QBIT_WEB}", "-e", f"TORRENTING_PORT={QBIT_PORT}",
        "-v", f"{work / 'qbit/config'}:/config", "-v", f"{work / 'qbit/downloads'}:/downloads",
        QBIT_IMAGE,
    )


def qbit(path: str, data: dict | None = None, files: dict | None = None):
    url = f"http://127.0.0.1:{QBIT_WEB}/api/v2/{path}"
    if files:
        boundary = "membrane-interop-boundary"
        body = b""
        for k, v in (data or {}).items():
            body += f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode()
        for k, (fname, content) in files.items():
            body += (
                f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"; filename="{fname}"\r\n'
                "Content-Type: application/x-bittorrent\r\n\r\n"
            ).encode() + content + b"\r\n"
        body += f"--{boundary}--\r\n".encode()
        req = urllib.request.Request(url, body, {"Content-Type": f"multipart/form-data; boundary={boundary}"})
    elif data is not None:
        req = urllib.request.Request(url, urllib.parse.urlencode(data).encode())
    else:
        req = urllib.request.Request(url)
    with urllib.request.urlopen(req, timeout=10) as r:
        text = r.read().decode()
    return json.loads(text) if text.startswith(("[", "{")) else text


def start_tr(work: Path, tcp_only: bool):
    conf = work / "tr/config"
    conf.mkdir(parents=True, exist_ok=True)
    (work / "tr/downloads").mkdir(parents=True, exist_ok=True)
    (conf / "settings.json").write_text(
        json.dumps(
            {
                "rpc-port": TR_RPC,
                "rpc-bind-address": "127.0.0.1",
                "rpc-whitelist-enabled": False,
                "rpc-host-whitelist-enabled": False,
                "rpc-authentication-required": False,
                "peer-port": TR_PORT,
                "peer-port-random-on-start": False,
                "port-forwarding-enabled": False,
                "dht-enabled": False,
                "pex-enabled": False,
                "lpd-enabled": False,
                "encryption": 1,
                "utp-enabled": not tcp_only,
                "download-dir": "/downloads",
                "incomplete-dir-enabled": False,
                "download-queue-enabled": False,
                "seed-queue-enabled": False,
                "ratio-limit-enabled": False,
                "idle-seeding-limit-enabled": False,
                "speed-limit-down-enabled": False,
                "speed-limit-up-enabled": False,
            },
            indent=1,
        )
    )
    uid, gid = os.getuid(), os.getgid()
    docker("rm", "-f", TR_NAME, check=False)
    docker(
        "run", "-d", "--name", TR_NAME, "--network", "host",
        "-e", f"PUID={uid}", "-e", f"PGID={gid}", "-e", "TZ=Etc/UTC",
        "-e", f"PEERPORT={TR_PORT}",
        "-v", f"{conf}:/config", "-v", f"{work / 'tr/downloads'}:/downloads",
        TR_IMAGE,
    )


class TrRpc:
    def __init__(self):
        self.sid = ""

    def __call__(self, method: str, **args):
        body = json.dumps({"method": method, "arguments": args}).encode()
        for _ in range(2):
            req = urllib.request.Request(
                f"http://127.0.0.1:{TR_RPC}/transmission/rpc", body,
                {"X-Transmission-Session-Id": self.sid, "Content-Type": "application/json"},
            )
            try:
                with urllib.request.urlopen(req, timeout=10) as r:
                    out = json.loads(r.read())
            except urllib.error.HTTPError as e:
                if e.code == 409:
                    self.sid = e.headers["X-Transmission-Session-Id"]
                    continue
                raise
            if out.get("result") != "success":
                raise RuntimeError(f"transmission {method}: {out.get('result')}")
            return out["arguments"]
        raise RuntimeError("transmission: no session id")


def wait_for(what: str, fn, secs=90):
    end = time.time() + secs
    last = None
    while time.time() < end:
        try:
            return fn()
        except Exception as e:  # noqa: BLE001 - any failure means "not up yet"
            last = e
            time.sleep(1)
    raise RuntimeError(f"{what} did not come up: {last}")


# ---------------------------------------------------------------- Membrane


class Membrane:
    def __init__(self, exe: Path, folder: Path, sources: list[Path], env: dict):
        self.proc = subprocess.Popen(
            [str(exe), str(folder), str(MEMBRANE_PORT), *map(str, sources)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            env={**os.environ, "RUST_LOG": os.environ.get("RUST_LOG", "warn"), **env},
        )
        self.lock = threading.Lock()
        self.engine = {}
        self.torrents: dict[str, dict] = {}
        self.peak_private = 0
        self.peak_resident = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            f = line.rstrip("\n").split("\t")
            with self.lock:
                if f[0] == "engine":
                    self.engine = {"secs": float(f[1]), "received": int(f[2]), "sent": int(f[3])}
                    self.peak_resident = max(self.peak_resident, int(f[4]))
                    self.peak_private = max(self.peak_private, int(f[5]))
                elif f[0] == "torrent":
                    self.torrents[f[1]] = {
                        "done": int(f[2]), "total": int(f[3]), "uploaded": int(f[4]),
                        "status": f[5], "peers": int(f[6]), "error": f[7] if len(f) > 7 else "",
                    }

    def stop(self):
        if self.proc.poll() is None:
            self.proc.stdin.close()
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()


# ---------------------------------------------------------------- run


def same_files(sums: dict[str, str], folder: Path) -> list[str]:
    """Names of files under folder that are missing or differ from the original."""
    bad = []
    for rel, want in sums.items():
        p = folder / rel
        if not p.is_file():
            bad.append(f"{rel} missing")
            continue
        h = hashlib.sha256()
        with open(p, "rb") as f:
            while chunk := f.read(1 << 20):
                h.update(chunk)
        if h.hexdigest() != want:
            bad.append(f"{rel} differs")
    return bad


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    ap.add_argument("--work", type=Path, default=Path(os.environ.get("TMPDIR", "/tmp")) / "membrane-interop")
    ap.add_argument("--size-mb", type=int, default=128, help="size of each made-up torrent")
    proto = ap.add_mutually_exclusive_group()
    proto.add_argument("--tcp-only", action="store_true", help="qBittorrent and Transmission without uTP")
    proto.add_argument("--utp-only", action="store_true", help="Membrane over uTP only, no TCP either way")
    ap.add_argument("--json", type=Path, help="also write the result here")
    ap.add_argument("--keep", action="store_true", help="leave the containers and files afterwards")
    ap.add_argument("--version", choices=["v1", "v2", "hybrid"], default="v1",
                    help="BitTorrent version of the made-up torrents (BEP 52). Transmission has no v2: "
                         "with v2 only Membrane and qBittorrent swarm")
    ap.add_argument("--encryption", choices=["off", "allowed", "required"], default="allowed",
                    help="Membrane's Encryption setting (qBittorrent and Transmission keep theirs: allow, prefer)")
    a = ap.parse_args()

    print("building interop_peer…", flush=True)
    subprocess.run(
        ["cargo", "build", "--release", "-q", "-p", "membrane-core", "--example", "interop_peer"],
        cwd=ROOT, check=True,
    )
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    exe = target / "release/examples" / ("interop_peer.exe" if os.name == "nt" else "interop_peer")

    work = a.work.resolve()
    if work.exists():
        shutil.rmtree(work)
    orig = work / "original"
    tdir = work / "torrents"
    tdir.mkdir(parents=True)
    mb = 1 << 20
    n = a.size_mb
    print(f"making the torrents ({a.version}) in {work}…", flush=True)
    specs = {
        # name: (folder name, files, piece size, seeders)
        "from-membrane": ("Moonforge sample set", [
            ("disc 1/track 01.flac", n * mb), ("disc 1/track 02.flac", n * mb // 3),
            ("cover.png", 1_234_567), ("notes.txt", 999)], 256 << 10, ["membrane"]),
        "from-qbit": ("Starfall field recordings.flac", [("", n * mb + 12345)], 512 << 10, ["qbit"]),
        "from-tr": ("Mirelle open dataset.bin", [("", n * mb + 777)], 1 << 20, ["tr"]),
        "from-both": ("Kestrel engine assets", [
            ("textures.pak", 2 * n * mb), ("readme.txt", 4321)], 256 << 10, ["qbit", "tr"]),
    }
    # Transmission has no v2: a v2-only run is Membrane and qBittorrent alone.
    use_tr = a.version != "v2"
    if not use_tr:
        specs = {k: v for k, v in specs.items() if "tr" not in v[3]}
    torrents = {}
    for i, (key, (name, files, piece, seeders)) in enumerate(specs.items()):
        raw, ih, sums = make_torrent(orig, name, files, piece, seed=1000 + i, version=a.version)
        (tdir / f"{key}.torrent").write_bytes(raw)
        torrents[key] = {"name": name, "hash": ih, "sums": sums, "raw": raw, "seeders": seeders,
                         "size": sum(s for _, s in files)}

    # Seeders start with the data in place.
    homes = {"membrane": work / "membrane", "qbit": work / "qbit/downloads", "tr": work / "tr/downloads"}
    for h in homes.values():
        h.mkdir(parents=True, exist_ok=True)
    for key, t in torrents.items():
        for s in t["seeders"]:
            src = orig / t["name"]
            dst = homes[s] / t["name"]
            (shutil.copytree if src.is_dir() else shutil.copy)(src, dst)

    tracker = Tracker()
    threading.Thread(target=tracker.serve_forever, daemon=True).start()

    print("starting qBittorrent and Transmission…", flush=True)
    start_qbit(work, a.tcp_only)
    if use_tr:
        start_tr(work, a.tcp_only)
    wait_for("qBittorrent", lambda: qbit("app/version"))
    tr = TrRpc() if use_tr else None
    if tr:
        wait_for("Transmission", lambda: tr("session-get"))
    versions = {"qBittorrent": qbit("app/version"), "Transmission": tr("session-get")["version"] if tr else "-"}

    t0 = time.time()
    for key, t in torrents.items():
        if key == "from-tr":
            continue  # only Transmission has it, as seeder; qBittorrent stays out
        qbit("torrents/add", {"savepath": "/downloads"}, {"torrents": (f"{key}.torrent", t["raw"])})
    for key, t in torrents.items():
        if key == "from-qbit" or not tr:
            continue
        tr("torrent-add", metainfo=base64.b64encode(t["raw"]).decode(), **{"download-dir": "/downloads"})
    mem = Membrane(exe, homes["membrane"], [tdir / f"{k}.torrent" for k in torrents],
                   {"MEMBRANE_ENCRYPTION": a.encryption, **({"MEMBRANE_UTP_ONLY": "1"} if a.utp_only else {})})

    # Who must end up with what.
    want = {
        ("qbit", "from-membrane"), ("tr", "from-membrane"),
        ("membrane", "from-qbit"), ("membrane", "from-tr"), ("membrane", "from-both"),
    }
    want = {(w, k) for w, k in want if k in torrents and (use_tr or w != "tr")}
    finished: dict[tuple[str, str], float] = {}
    failed = []
    print("swarming…", flush=True)
    try:
        while time.time() - t0 < TIMEOUT_S and len(finished) < len(want):
            time.sleep(0.5)
            now = time.time() - t0
            for q in qbit("torrents/info"):
                # qBittorrent names a hybrid by its v2 hash cut to 20 bytes; its v1 one is
                # beside it.
                ids = {q["hash"], q.get("infohash_v1") or ""}
                key = next(k for k, t in torrents.items() if t["hash"] in ids)
                if ("qbit", key) in want and ("qbit", key) not in finished and q["progress"] >= 1:
                    finished[("qbit", key)] = now
            for r in (tr("torrent-get", fields=["hashString", "percentDone", "errorString"])["torrents"]
                      if tr else []):
                key = next(k for k, t in torrents.items() if t["hash"] == r["hashString"])
                if r["errorString"]:
                    failed.append(f"Transmission {key}: {r['errorString']}")
                if ("tr", key) in want and ("tr", key) not in finished and r["percentDone"] >= 1:
                    finished[("tr", key)] = now
            with mem.lock:
                for key, t in torrents.items():
                    m = mem.torrents.get(t["hash"])
                    if not m:
                        continue
                    if m["status"] == "Error":
                        failed.append(f"Membrane {key}: {m['error']}")
                    if ("membrane", key) in want and ("membrane", key) not in finished \
                            and m["total"] and m["done"] >= m["total"]:
                        finished[("membrane", key)] = now
            if failed:
                break
            if now % 10 < 0.5:
                print(f"  {int(now):>3} s: {len(finished)}/{len(want)} done", flush=True)
        # Let the last writes land and the seeders' upload counters settle.
        time.sleep(3)
        with mem.lock:
            engine = dict(mem.engine)
            mt = {k: dict(mem.torrents.get(t["hash"], {})) for k, t in torrents.items()}
            peak = (mem.peak_resident, mem.peak_private)
    finally:
        mem.stop()

    for w in sorted(want - set(finished)):
        failed.append(f"{w[0]} did not finish {w[1]} in {TIMEOUT_S} s")
    for (who, key), _ in finished.items():
        bad = same_files(torrents[key]["sums"], homes[who])
        failed += [f"{who} {key}: {b}" for b in bad]

    payload_down = sum(torrents[k]["size"] for w, k in want if w == "membrane")
    rows = []
    for who, key in sorted(want, key=lambda w: finished.get(w, 1e9)):
        size = torrents[key]["size"]
        secs = finished.get((who, key))
        rows.append({
            "client": who, "torrent": key, "mb": round(size / 1e6, 1),
            "seconds": round(secs, 1) if secs else None,
            "mb_per_s": round(size / 1e6 / secs, 1) if secs else None,
        })
    result = {
        "versions": versions,
        "rows": rows,
        "membrane": {
            "received_mb": round(engine.get("received", 0) / 1e6, 1),
            "payload_down_mb": round(payload_down / 1e6, 1),
            "sent_mb": round(engine.get("sent", 0) / 1e6, 1),
            "uploaded_from_membrane_torrent_mb": round(mt["from-membrane"].get("uploaded", 0) / 1e6, 1),
            "peak_resident_mb": round(peak[0] / 1048576, 1),
            "peak_private_mb": round(peak[1] / 1048576, 1),
        },
        "tracker_announces": tracker.announces,
        "failed": failed,
    }
    result["tcp_only"] = a.tcp_only
    result["utp_only"] = a.utp_only
    result["size_mb"] = a.size_mb
    result["version"] = a.version
    (work / "result.json").write_text(json.dumps(result, indent=1))
    if a.json:
        a.json.write_text(json.dumps(result, indent=1))

    print(f"\nqBittorrent {versions['qBittorrent']}, Transmission {versions['Transmission']}")
    print(f"{'client':<10} {'torrent':<15} {'MB':>7} {'s':>7} {'MB/s':>7}")
    for r in rows:
        print(f"{r['client']:<10} {r['torrent']:<15} {r['mb']:>7} {r['seconds'] or '-':>7} {r['mb_per_s'] or '-':>7}")
    m = result["membrane"]
    print(f"\nMembrane received {m['received_mb']} MB for {m['payload_down_mb']} MB of payload, "
          f"sent {m['sent_mb']} MB; peak {m['peak_private_mb']} MB private, {m['peak_resident_mb']} MB resident")
    print(f"tracker announces: {tracker.announces}")
    if failed:
        print("\nFAILED:\n  " + "\n  ".join(dict.fromkeys(failed)))

    tracker.shutdown()
    if not a.keep:
        docker("rm", "-f", QBIT_NAME, *([TR_NAME] if use_tr else []), check=False)
        shutil.rmtree(work, ignore_errors=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
