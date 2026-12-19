#!/usr/bin/env python3
"""Hole punching through two home NATs (BEP 55), in Docker, without any internet traffic.

    python3 tools/interop/holepunch.py [--roles R,A,B] [--ports R,A,B] [--no-punch] [--a-delay S]
                                       [--keep] [--work DIR]

A made-up internet, `hp-wan` (198.51.100.0/24: not a private range, on purpose, since
clients treat private addresses as LAN), and two home networks behind it:

    hp-lan-a 10.77.1.0/24 -- NAT-A --+                 +-- NAT-B -- hp-lan-b 10.77.2.0/24
          A (seeds)                  +---- hp-wan -----+          B (downloads)
                                     R (relay, public)

NAT-A and NAT-B are Linux routers: MASQUERADE out of hp-wan (port-preserving, as Linux
does), nothing new let in from hp-wan, only replies (ESTABLISHED,RELATED), and the router
itself silently drops what is not for it. A and B get their default route changed to
their router; neither can open a connection to the other.

The tracker (in this script, on the host's hp-wan address) hands out only R. R also
downloads the made-up torrent, its upload and download capped at 16 KiB/s, so B can only
finish in time by getting the data from A directly: R's peer exchange tells B about A (and A
about B), and R relays the hole punch (ut_holepunch). DHT and local discovery are off
everywhere; peer exchange is on. A and B start once R's torrent runs.

Each of R, A, B is qBittorrent (linuxserver/qbittorrent, driven through its Web API) or
Membrane (the `interop_peer` example of membrane-core, release build of this repo, run in
a debian:trixie-slim container with the binary mounted, MEMBRANE_PEX=1, its trace in
WORK/<peer>/ctl/membrane.log; HP_TRACE=<filter> to trace something else;
MEMBRANE_ENCRYPTION passes through). --roles R,A,B,
default qbit,qbit,qbit.

Pass: B has the whole file, byte for byte, within --timeout seconds, and at least half of
it came through B's router straight from A's (a counter on NAT-B). Where the client can
tell (qBittorrent's peer list, Membrane's trace) the line also says whether B listed A's
router address; that includes attempts that never connected, so the byte counter is the
real proof. --no-punch drops everything between the two routers, to show the test
fails when nothing can get through. Prints one line per run; exits 1 on failure.
Containers and networks are removed at the end (and on Ctrl-C) unless --keep.
"""

import argparse
import hashlib
import http.server
import json
import os
import random
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

QBIT_IMAGE = "docker.io/linuxserver/qbittorrent:latest"
MEMBRANE_IMAGE = "docker.io/library/debian:trixie-slim"
ROUTER_BASE = "docker.io/library/alpine:3.22"
ROUTER_IMAGE = "membrane-hp-router:1"

WAN, LAN_A, LAN_B = "hp-wan", "hp-lan-a", "hp-lan-b"
NETS = {WAN: "198.51.100", LAN_A: "10.77.1", LAN_B: "10.77.2"}
HOST_WAN = "198.51.100.1"
TRACKER_PORT = 16970
PEER_PORT = 6881
# Each peer's listening port (--ports). Equal ports leave nothing to settle which of two
# crossing punched connections both sides keep (libtorrent: the lower port keeps its own).
PORTS = {"R": PEER_PORT, "A": PEER_PORT, "B": PEER_PORT}
QBIT_WEB = 8080
# R's upload and download, bytes per second. Slow enough that B cannot finish through R
# in time, and that R stays a downloader all along (a seed would drop its connection to
# the seeder A, and with it the relay). Not lower: at 1 KiB/s R's own requests and
# messages crawl, which tests something else.
UP_CAP = DOWN_CAP = 16 << 10

# name: (network, last octet) for every container
ROUTERS = {"hp-nat-a": ((WAN, 2), (LAN_A, 2)), "hp-nat-b": ((WAN, 3), (LAN_B, 2))}
PEERS = {"R": (WAN, 10, None), "A": (LAN_A, 10, "hp-nat-a"), "B": (LAN_B, 10, "hp-nat-b")}


# No IPv6 in the containers, where the kernel has it at all (it would let peers around the NATs).
NO_V6 = ["--sysctl", "net.ipv6.conf.all.disable_ipv6=1"] if Path("/proc/sys/net/ipv6").exists() else []


def ip(net: str, last: int) -> str:
    return f"{NETS[net]}.{last}"


def cname(peer: str) -> str:
    return f"hp-peer-{peer.lower()}"


# ---------------------------------------------------------------- docker


def docker(*args, check=True, input=None):
    r = subprocess.run(["docker", *args], capture_output=True, text=True, input=input)
    if check and r.returncode:
        raise RuntimeError(f"docker {' '.join(args[:3])}…: {r.stderr.strip()}")
    return r


def cleanup():
    names = [*ROUTERS, *(cname(p) for p in PEERS)]
    docker("rm", "-f", *names, check=False)
    for n in NETS:
        docker("network", "rm", n, check=False)


def make_networks():
    for n, prefix in NETS.items():
        docker("network", "create", "--driver", "bridge", "--subnet", f"{prefix}.0/24",
               "--gateway", f"{prefix}.1", "-o", "com.docker.network.bridge.enable_ip_masquerade=false", n)


def router_image():
    if docker("image", "inspect", ROUTER_IMAGE, check=False).returncode == 0:
        return
    print("building the router image…", flush=True)
    docker("build", "-t", ROUTER_IMAGE, "-",
           input=f"FROM {ROUTER_BASE}\nRUN apk add --no-cache iptables iproute2 tcpdump conntrack-tools\n")


def start_routers(no_punch: bool):
    for name, ((wnet, wlast), (lnet, llast)) in ROUTERS.items():
        docker("create", "--name", name, "--network", wnet, "--ip", ip(wnet, wlast),
               "--cap-add", "NET_ADMIN", "--cap-add", "NET_RAW",
               "--sysctl", "net.ipv4.ip_forward=1", *NO_V6,
               ROUTER_IMAGE, "sleep", "infinity")
        docker("network", "connect", "--ip", ip(lnet, llast), lnet, name)
        docker("start", name)
        wan_ip, lan_ip = ip(wnet, wlast), ip(lnet, llast)
        other = [ip(*r[0]) for n, r in ROUTERS.items() if n != name][0]
        script = f"""set -e
wan=$(ip -o -4 addr show | awk '$4 ~ /^{wan_ip}\\// {{print $2}}')
lan=$(ip -o -4 addr show | awk '$4 ~ /^{lan_ip}\\// {{print $2}}')
iptables -t nat -A POSTROUTING -o $wan -j MASQUERADE
iptables -A FORWARD -i $wan -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
iptables -A FORWARD -i $wan -j DROP
iptables -A FORWARD -i $lan -o $wan -j ACCEPT
iptables -P FORWARD DROP
iptables -A INPUT -i $wan -m conntrack --ctstate ESTABLISHED,RELATED -j ACCEPT
iptables -A INPUT -i $wan -j DROP
"""
        # Counts what this router lets in from the other one (no target: just a counter).
        script += f"iptables -I FORWARD 1 -i $wan -s {other} -m conntrack --ctstate ESTABLISHED,RELATED\n"
        if no_punch:
            script += f"iptables -I FORWARD -o $wan -d {other} -j DROP\n"
        docker("exec", name, "sh", "-c", script)


def direct_bytes(router: str) -> int:
    """Bytes the router let in from the other router: the punched path, nothing else."""
    out = docker("exec", router, "iptables", "-L", "FORWARD", "1", "-v", "-x", "-n", check=False).stdout.split()
    return int(out[1]) if len(out) > 1 and out[1].isdigit() else 0


def route_via(container: str, router_lan_ip: str):
    """Points the container's default route at its router, from a helper sharing its
    network namespace (the client images need no NET_ADMIN or iproute2)."""
    docker("run", "--rm", "--network", f"container:{container}", "--cap-add", "NET_ADMIN",
           ROUTER_IMAGE, "ip", "route", "replace", "default", "via", router_lan_ip)


def router_lan_ip(router: str) -> str:
    return ip(*ROUTERS[router][1])


# ---------------------------------------------------------------- made-up torrent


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


def make_torrent(path: Path, size: int, piece: int, seed: int):
    """Writes size random bytes to path; returns (torrent bytes, info hash hex, sha256)."""
    rnd = random.Random(seed)
    h, pieces, buf = hashlib.sha256(), [], b""
    with open(path, "wb") as f:
        left = size
        while left:
            chunk = rnd.randbytes(min(left, 1 << 20))
            f.write(chunk)
            h.update(chunk)
            left -= len(chunk)
            buf += chunk
            while len(buf) >= piece:
                pieces.append(hashlib.sha1(buf[:piece]).digest())
                buf = buf[piece:]
    if buf:
        pieces.append(hashlib.sha1(buf).digest())
    info = {"name": path.name, "piece length": piece, "pieces": b"".join(pieces), "length": size}
    meta = {"announce": f"http://{HOST_WAN}:{TRACKER_PORT}/announce", "info": info}
    return bencode(meta), hashlib.sha1(bencode(info)).hexdigest(), h.hexdigest()


# ---------------------------------------------------------------- tracker: only R


class Tracker(http.server.ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self):
        super().__init__((HOST_WAN, TRACKER_PORT), TrackerHandler)
        self.announces: dict[str, int] = {}
        self.lock = threading.Lock()


class TrackerHandler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        who = self.client_address[0]
        with self.server.lock:
            self.server.announces[who] = self.server.announces.get(who, 0) + 1
        r = ip(*PEERS["R"][:2])
        peers = b"" if who == r else bytes(int(x) for x in r.split(".")) + PORTS["R"].to_bytes(2, "big")
        body = bencode({"interval": 15, "min interval": 5, "peers": peers})
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


# ---------------------------------------------------------------- clients


def peer_create_args(peer: str):
    net, last, _ = PEERS[peer]
    return ["--name", cname(peer), "--network", net, "--ip", ip(net, last), *NO_V6]


class Qbit:
    def __init__(self, peer: str, work: Path, up_cap: int | None, down_cap: int | None):
        self.peer = peer
        self.home = work / peer
        self.downloads = self.home / "downloads"
        conf = self.home / "config/qBittorrent"
        conf.mkdir(parents=True, exist_ok=True)
        self.downloads.mkdir(parents=True, exist_ok=True)
        (conf / "qBittorrent.conf").write_text(
            f"""[BitTorrent]
Session\\Port={PORTS[peer]}
Session\\DHTEnabled=false
Session\\PeXEnabled=true
Session\\LSDEnabled=false
Session\\Encryption=0
Session\\QueueingSystemEnabled=false
Session\\DefaultSavePath=/downloads
Session\\TempPathEnabled=false
Session\\SSRFMitigation=false
Session\\BlockPeersOnPrivilegedPorts=false
Session\\AnonymousModeEnabled=false
Session\\BTProtocol=Both
Session\\uTPMixedMode=Proportional
Session\\IgnoreLimitsOnLAN=false
Session\\GlobalUPSpeedLimit={(up_cap or 0) // 1024}
Session\\GlobalDLSpeedLimit={(down_cap or 0) // 1024}

[Network]
PortForwardingEnabled=false

[LegalNotice]
Accepted=true

[Preferences]
WebUI\\Port={QBIT_WEB}
WebUI\\LocalHostAuth=false
WebUI\\AuthSubnetWhitelistEnabled=true
WebUI\\AuthSubnetWhitelist=10.77.0.0/16, 198.51.100.0/24
WebUI\\HostHeaderValidation=false
WebUI\\CSRFProtection=false
"""
        )
        self.up_cap, self.down_cap = up_cap, down_cap
        net, last, router = PEERS[peer]
        self.addr = ip(net, last)
        docker("create", *peer_create_args(peer),
               "-e", f"PUID={os.getuid()}", "-e", f"PGID={os.getgid()}", "-e", "TZ=Etc/UTC",
               "-e", f"WEBUI_PORT={QBIT_WEB}", "-e", f"TORRENTING_PORT={PORTS[self.peer]}",
               "-v", f"{self.home / 'config'}:/config", "-v", f"{self.downloads}:/downloads",
               QBIT_IMAGE)
        docker("start", cname(peer))
        if router:
            route_via(cname(peer), router_lan_ip(router))

    def api(self, path: str, data: dict | None = None, files: dict | None = None):
        url = f"http://{self.addr}:{QBIT_WEB}/api/v2/{path}"
        if files:
            boundary = "membrane-holepunch-boundary"
            body = b""
            for k, v in (data or {}).items():
                body += f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode()
            for k, (fname, content) in files.items():
                body += (f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"; filename="{fname}"\r\n'
                         "Content-Type: application/x-bittorrent\r\n\r\n").encode() + content + b"\r\n"
            body += f"--{boundary}--\r\n".encode()
            req = urllib.request.Request(url, body, {"Content-Type": f"multipart/form-data; boundary={boundary}"})
        elif data is not None:
            req = urllib.request.Request(url, urllib.parse.urlencode(data).encode())
        else:
            req = urllib.request.Request(url)
        with urllib.request.urlopen(req, timeout=10) as r:
            text = r.read().decode()
        return json.loads(text) if text.startswith(("[", "{")) else text

    def ready(self):
        wait_for(f"qBittorrent {self.peer}", lambda: self.api("app/version"))
        prefs = {"dht": False, "pex": True, "lsd": False, "upnp": False, "listen_port": PORTS[self.peer],
                 "bittorrent_protocol": 0, "encryption": 0, "up_limit": self.up_cap or 0,
                 "dl_limit": self.down_cap or 0,
                 "limit_utp_rate": True, "limit_lan_peers": True, "utp_tcp_mixed_mode": 1}
        self.api("app/setPreferences", {"json": json.dumps(prefs)})
        self.version = self.api("app/version")

    def add(self, raw: bytes):
        self.api("torrents/add", {"savepath": "/downloads"}, {"torrents": ("hp.torrent", raw)})

    def running(self, ih: str) -> bool:
        """The torrent is added and past its check, so it takes connections."""
        for t in self.api("torrents/info"):
            if t["hash"] == ih:
                return not t["state"].startswith(("checking", "queued", "meta", "allocating"))
        return False

    def progress(self, ih: str) -> float:
        for t in self.api("torrents/info"):
            if t["hash"] == ih:
                return t["progress"]
        return 0.0

    def peers(self, ih: str) -> list[str]:
        try:
            p = self.api(f"sync/torrentPeers?hash={ih}")
        except Exception:  # noqa: BLE001
            return []
        return [v.get("ip", "") + f":{v.get('port')}/{v.get('connection', '')}" for v in (p.get("peers") or {}).values()]

    def log(self) -> Path:
        return self.home / "config/qBittorrent/logs/qbittorrent.log"

    def stop(self):
        pass


class Membrane:
    def __init__(self, peer: str, work: Path, exe: Path, torrent: Path, up_cap: int | None,
                 down_cap: int | None):
        self.peer = peer
        self.home = work / peer
        self.downloads = self.home / "downloads"
        self.downloads.mkdir(parents=True, exist_ok=True)
        ctl = self.home / "ctl"
        ctl.mkdir(parents=True, exist_ok=True)
        net, last, router = PEERS[peer]
        env = {"MEMBRANE_PEX": "1",
               "MEMBRANE_TRACE": os.environ.get(
                   "HP_TRACE", "membrane_engine::torrent::live=debug,membrane_engine::net=debug")}
        # MEMBRANE_ENCRYPTION=off|allowed|required passes through (default: the engine's).
        if os.environ.get("MEMBRANE_ENCRYPTION"):
            env["MEMBRANE_ENCRYPTION"] = os.environ["MEMBRANE_ENCRYPTION"]
        if up_cap:
            env["MEMBRANE_UP_LIMIT"] = str(up_cap)
        if down_cap:
            env["MEMBRANE_DOWN_LIMIT"] = str(down_cap)
        envargs = [x for k, v in env.items() for x in ("-e", f"{k}={v}")]
        # Waits for the route, and for its turn to start the torrent (/ctl/go).
        cmd = ("until [ -e /ctl/go ]; do sleep 0.1; done; "
               f"exec /membrane/interop_peer /downloads {PORTS[peer]} /ctl/hp.torrent 2>/ctl/membrane.log")
        self.ctl = ctl
        shutil.copy(torrent, ctl / "hp.torrent")
        self.proc = subprocess.Popen(
            ["docker", "run", "-i", *peer_create_args(peer), "--user", f"{os.getuid()}:{os.getgid()}",
             *envargs, "-v", f"{exe}:/membrane/interop_peer:ro",
             # The slim image has no CA certificates and the engine's HTTP client wants some.
             "-v", "/etc/ssl/certs:/etc/ssl/certs:ro",
             "-v", "/usr/share/ca-certificates:/usr/share/ca-certificates:ro",
             "-v", f"{self.downloads}:/downloads",
             "-v", f"{ctl}:/ctl", MEMBRANE_IMAGE, "sh", "-c", cmd],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        wait_for(f"Membrane {peer} container",
                 lambda: docker("inspect", "-f", "{{.State.Running}}", cname(peer), check=False).stdout.strip() == "true")
        if router:
            route_via(cname(peer), router_lan_ip(router))
        self.lock = threading.Lock()
        self.torrents: dict[str, dict] = {}
        self.version = "this repo"
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            f = line.rstrip("\n").split("\t")
            if f[0] == "torrent":
                with self.lock:
                    self.torrents[f[1]] = {"done": int(f[2]), "total": int(f[3]), "status": f[5],
                                           "peers": int(f[6])}

    def ready(self):
        pass

    def add(self, raw: bytes):
        (self.ctl / "go").touch()  # the torrent is on the command line

    def running(self, ih: str) -> bool:
        with self.lock:
            t = self.torrents.get(ih)
        return bool(t) and not t["status"].lower().startswith(("check", "queued"))

    def progress(self, ih: str) -> float:
        with self.lock:
            t = self.torrents.get(ih)
        return t["done"] / t["total"] if t and t["total"] else 0.0

    def peers(self, ih: str) -> list[str]:
        return []

    def log(self) -> Path:
        return self.home / "ctl/membrane.log"

    def stop(self):
        if self.proc.poll() is None:
            try:
                self.proc.stdin.close()
                self.proc.wait(10)
            except (subprocess.TimeoutExpired, OSError):
                self.proc.kill()


def wait_for(what: str, fn, secs=90):
    end = time.time() + secs
    last = None
    while time.time() < end:
        try:
            r = fn()
            if r is not False:
                return r
        except Exception as e:  # noqa: BLE001 - any failure means "not up yet"
            last = e
        time.sleep(0.5)
    raise RuntimeError(f"{what} did not come up: {last}")


def build_membrane() -> Path:
    print("building interop_peer…", flush=True)
    subprocess.run(["cargo", "build", "--release", "-q", "-p", "membrane-core", "--example", "interop_peer"],
                   cwd=ROOT, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    return (target / "release/examples/interop_peer").resolve()


# ---------------------------------------------------------------- run


def sha256(p: Path) -> str:
    h = hashlib.sha256()
    with open(p, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def run(a) -> bool:
    roles = dict(zip("RAB", a.roles.split(",")))
    PORTS.update(zip("RAB", (int(x) for x in a.ports.split(","))))
    if len(roles) != 3 or set(roles.values()) - {"qbit", "membrane"}:
        sys.exit("--roles takes three of qbit|membrane, for R,A,B")
    exe = build_membrane() if "membrane" in roles.values() else None

    work = a.work.resolve()
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    src = work / "Starfall field recordings.bin"
    raw, ih, want = make_torrent(src, a.size_mb << 20, 256 << 10, seed=55)
    (work / "hp.torrent").write_bytes(raw)

    cleanup()
    router_image()
    make_networks()
    start_routers(a.no_punch)
    tracker = Tracker()
    threading.Thread(target=tracker.serve_forever, daemon=True).start()

    clients = {}
    try:
        # A gets the data before it starts, so it seeds.
        (work / "A/downloads").mkdir(parents=True)
        shutil.copy(src, work / "A/downloads" / src.name)
        for p in "RAB":
            up, down = (UP_CAP, DOWN_CAP) if p == "R" else (None, None)
            if roles[p] == "qbit":
                clients[p] = Qbit(p, work, up, down)
            else:
                clients[p] = Membrane(p, work, exe, work / "hp.torrent", up, down)
        for c in clients.values():
            c.ready()
        # R first, and running, so A and B find it, and it takes them, when they announce.
        clients["R"].add(raw)
        wait_for("R's torrent", lambda: clients["R"].running(ih))
        t0 = time.time()
        # --a-delay: B first, A later, so B's first dial to A misses and B has to ask R for a
        # rendezvous (otherwise both often reach each other by dialing at the same moment).
        if a.a_delay:
            clients["B"].add(raw)
            time.sleep(a.a_delay)
            clients["A"].add(raw)
        else:
            for p in "AB":
                clients[p].add(raw)

        a_wan = ip(*ROUTERS["hp-nat-a"][0])
        b, saw_a, prog = clients["B"], set(), 0.0
        last_print = 0
        while time.time() - t0 < a.timeout:
            time.sleep(0.5)
            prog = b.progress(ih)
            for pe in b.peers(ih):
                if pe.startswith(a_wan + ":"):
                    saw_a.add(pe)
            el = time.time() - t0
            if el - last_print >= 15:
                last_print = el
                print(f"  {int(el):>3} s: B {prog * 100:5.1f} %  R {clients['R'].progress(ih) * 100:5.1f} %",
                      flush=True)
            if prog >= 1:
                break
        secs = time.time() - t0
        time.sleep(2)
        got = work / "B/downloads" / src.name
        same = prog >= 1 and got.is_file() and sha256(got) == want
        if roles["B"] == "membrane" and b.log().is_file():
            if a_wan in b.log().read_text(errors="replace"):
                saw_a.add(f"{a_wan} (in B's trace)")
        r_prog = clients["R"].progress(ih)
        a_to_b = direct_bytes("hp-nat-b")
        b_to_a = direct_bytes("hp-nat-a")
        versions = sorted({c.version for p, c in clients.items() if roles[p] == "qbit"})
        # Done, and not by some way round the NATs: most of it came straight from A.
        passed = same and a_to_b >= (a.size_mb << 20) // 2
        verdict = "PASS" if passed else "FAIL"
        print(f"{verdict} roles={a.roles}{' no-punch' if a.no_punch else ''} "
              f"B={prog * 100:.1f}%{' byte-for-byte' if same else ''} in {secs:.0f} s, "
              f"R={r_prog * 100:.1f}%, direct A->B {a_to_b / 1e6:.1f} MB (B->A {b_to_a / 1e6:.1f} MB), "
              f"B listed A's router: "
              f"{'yes ' + ','.join(sorted(saw_a)) if saw_a else ('no' if roles['B'] == 'qbit' else 'unknown')}, "
              f"tracker announces {tracker.announces}"
              f"{', qBittorrent ' + '/'.join(versions) if versions else ''}", flush=True)
        if a.no_punch:
            print("  (--no-punch: a FAIL is the expected result)", flush=True)
        return passed
    finally:
        for c in clients.values():
            c.stop()
        tracker.shutdown()
        tracker.server_close()
        if a.keep:
            print(f"kept: containers, networks and {work}", flush=True)
        else:
            # Logs stay in the work folder; the big files go.
            for p in [src, *work.glob("*/downloads/*")]:
                if p.is_file():
                    p.unlink()


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    ap.add_argument("--roles", default="qbit,qbit,qbit", help="clients for R,A,B: qbit or membrane each")
    ap.add_argument("--no-punch", action="store_true", help="drop everything between the two routers")
    ap.add_argument("--a-delay", type=int, default=0, help="start A this many seconds after B")
    ap.add_argument("--ports", default=f"{PEER_PORT},{PEER_PORT},{PEER_PORT}",
                    help="listening ports of R,A,B (different ones for A and B exercise how a "
                         "punch settles crossing connections)")
    ap.add_argument("--size-mb", type=int, default=20)
    ap.add_argument("--timeout", type=int, default=240)
    ap.add_argument("--work", type=Path, default=Path(os.environ.get("TMPDIR", "/tmp")) / "membrane-holepunch")
    ap.add_argument("--keep", action="store_true", help="leave containers and networks for debugging")
    a = ap.parse_args()

    def on_term(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, on_term)
    ok = False
    try:
        ok = run(a)
    except KeyboardInterrupt:
        print("interrupted", flush=True)
    finally:
        if not a.keep:
            cleanup()
    if a.no_punch:
        sys.exit(0 if not ok else 1)
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
