#!/usr/bin/env python3
"""Race torrent clients through swarmbench's made-up swarms, on localhost only.

    python3 tools/swarmbench/bench.py [--clients membrane,qbittorrent,libtorrent,rtorrent,aria2,anacrolix]
                                      [--scenarios rare,mixed,slowtail] [--seeds 1,2,3]
                                      [--out DIR] [--membrane-target DIR] [--membrane-label NAME]

Every client downloads the same torrent from the same made-up peers, under the same line cap
(enforced by the swarm, not by the client), with its own default settings except: DHT, peer
exchange, local discovery and port mapping off, uTP off where it can be, encryption not
required. The swarm measures, whatever the client: when each piece arrived and when the client
said it had it. This script adds the client's peak memory (PSS) and CPU time.

Clients:
  membrane      this repo's engine (`interop_peer` example, release build)
  rqbit         stock librqbit 9.1 CLI (`cargo install rqbit`), the engine Membrane grew from
  libtorrent    libtorrent 2.x through its Python binding (`pip install libtorrent`), defaults
  qbittorrent   qbittorrent-nox (libtorrent with qBittorrent's settings)
  transmission  transmission-daemon
  aria2         aria2c, an engine of its own (apt install aria2)
  rtorrent      rTorrent, libtorrent-rakshasa, unrelated to libtorrent (apt install rtorrent)
  anacrolix     anacrolix/torrent's CLI, in Go (go install github.com/anacrolix/torrent/cmd/torrent@latest)

Writes OUT/<scenario>/<client>-<seed>.json and OUT/summary.json, and prints a table of medians.
"""

import argparse
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import textwrap
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TRACKER_PORT = 16970
CLIENT_PORT = 16890
WEB_PORT = 18090


def target_dir(override):
    return Path(override or os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))


# ---------------------------------------------------------------- measuring a process


def pss_kib(pid):
    try:
        for line in open(f"/proc/{pid}/smaps_rollup"):
            if line.startswith("Pss:"):
                return int(line.split()[1])
    except OSError:
        pass
    return 0


def cpu_s(pid):
    try:
        f = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
        return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")
    except OSError:
        return 0.0


def tree(pid):
    """The process and its children (a client started through a wrapper)."""
    out = [pid]
    try:
        for c in open(f"/proc/{pid}/task/{pid}/children").read().split():
            out += tree(int(c))
    except OSError:
        pass
    return out


# ---------------------------------------------------------------- clients


class Client:
    name = "?"

    def __init__(self, work: Path, args):
        self.work = work
        self.args = args
        self.proc = None

    def start(self, torrent: Path):
        raise NotImplementedError

    def pids(self):
        return tree(self.proc.pid) if self.proc else []

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()

    def spawn(self, cmd, **kw):
        log = open(self.work / "client.log", "w")
        self.proc = subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT, **kw)


class Membrane(Client):
    name = "membrane"

    def start(self, torrent):
        exe = target_dir(self.args.membrane_target) / "release/examples/interop_peer"
        self.spawn(
            [str(exe), str(self.work / "dl"), str(CLIENT_PORT), str(torrent)],
            stdin=subprocess.PIPE,
            env={**os.environ, "RUST_LOG": "warn"},
        )

    def stop(self):
        if self.proc and self.proc.stdin:
            self.proc.stdin.close()
        super().stop()


def ipv6_works():
    import socket
    try:
        socket.socket(socket.AF_INET6, socket.SOCK_DGRAM).close()
        return True
    except OSError:
        return False


def v6shim():
    """librqbit insists on IPv6 sockets; containers without IPv6 get them mapped to IPv4."""
    out = Path(tempfile.gettempdir()) / "swarmbench-v6shim.so"
    if not out.exists():
        subprocess.run(["gcc", "-O2", "-shared", "-fPIC", "-o", str(out),
                        str(Path(__file__).with_name("v6shim.c")), "-ldl"], check=True)
    return str(out)


class Rqbit(Client):
    name = "rqbit"

    def start(self, torrent):
        exe = shutil.which("rqbit") or "/tmp/rqbit/bin/rqbit"
        env = {**os.environ, "RQBIT_LOG_LEVEL_CONSOLE": "warn"}
        if not ipv6_works():
            env["LD_PRELOAD"] = v6shim()
        self.spawn(
            [exe, "--disable-dht", "--disable-dht-persistence", "--ipv4-only", "--disable-lsd",
             "--disable-upnp-port-forward", "--listen-port", str(CLIENT_PORT),
             "download", "--disable-http-api", "-o", str(self.work / "dl"), str(torrent)],
            env=env,
        )


LT_SCRIPT = textwrap.dedent("""
    import sys, time, libtorrent as lt
    torrent, save, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
    s = lt.session({
        'listen_interfaces': f'0.0.0.0:{port}',
        'enable_dht': False, 'enable_lsd': False, 'enable_upnp': False, 'enable_natpmp': False,
        'enable_outgoing_utp': False, 'enable_incoming_utp': False,
        'out_enc_policy': lt.enc_policy.disabled, 'in_enc_policy': lt.enc_policy.enabled,
        'alert_mask': 0,
    })
    s.add_torrent({'ti': lt.torrent_info(torrent), 'save_path': save})
    while True:
        time.sleep(1)
""")


class Libtorrent(Client):
    name = "libtorrent"

    def start(self, torrent):
        script = self.work / "lt_client.py"
        script.write_text(LT_SCRIPT)
        (self.work / "dl").mkdir()
        self.spawn([sys.executable, "-I", str(script), str(torrent), str(self.work / "dl"), str(CLIENT_PORT)])


class Qbittorrent(Client):
    name = "qbittorrent"

    def start(self, torrent):
        conf = self.work / "profile/qBittorrent/config"
        conf.mkdir(parents=True)
        (self.work / "dl").mkdir()
        (conf / "qBittorrent.conf").write_text(textwrap.dedent(f"""
            [LegalNotice]
            Accepted=true

            [BitTorrent]
            Session\\DHTEnabled=false
            Session\\PeXEnabled=false
            Session\\LSDEnabled=false
            Session\\Encryption=0
            Session\\BTProtocol=TCP
            Session\\Port={CLIENT_PORT}
            Session\\DefaultSavePath={self.work / 'dl'}
            Session\\TempPathEnabled=false
            Session\\QueueingSystemEnabled=false

            [Preferences]
            Connection\\UPnP=false
            WebUI\\Port={WEB_PORT}
            WebUI\\LocalHostAuth=false
            WebUI\\CSRFProtection=false
            WebUI\\HostHeaderValidation=false
        """))
        self.spawn(["qbittorrent-nox", f"--profile={self.work / 'profile'}", f"--webui-port={WEB_PORT}"])
        url = f"http://127.0.0.1:{WEB_PORT}/api/v2/torrents/add"
        boundary = "swarmbench"
        body = (
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"torrents\"; filename=\"bench.torrent\"\r\n"
            "Content-Type: application/x-bittorrent\r\n\r\n"
        ).encode() + torrent.read_bytes() + f"\r\n--{boundary}--\r\n".encode()
        for _ in range(100):
            try:
                req = urllib.request.Request(url, data=body, headers={
                    "Content-Type": f"multipart/form-data; boundary={boundary}"})
                urllib.request.urlopen(req, timeout=5).read()
                return
            except OSError:
                time.sleep(0.2)
        raise RuntimeError("qbittorrent web API never answered")


class Transmission(Client):
    name = "transmission"

    def start(self, torrent):
        cfg = self.work / "config"
        cfg.mkdir()
        (self.work / "dl").mkdir()
        (cfg / "settings.json").write_text(json.dumps({
            "dht-enabled": False, "pex-enabled": False, "lpd-enabled": False,
            "port-forwarding-enabled": False, "utp-enabled": False,
            "encryption": 0, "peer-port": CLIENT_PORT, "peer-port-random-on-start": False,
            "rpc-port": WEB_PORT, "rpc-authentication-required": False,
            "rpc-whitelist-enabled": False, "rpc-host-whitelist-enabled": False,
            "download-dir": str(self.work / "dl"), "incomplete-dir-enabled": False,
            "start-added-torrents": True, "download-queue-enabled": False,
            "speed-limit-down-enabled": False, "speed-limit-up-enabled": False,
            "message-level": 1,
        }))
        self.spawn(["transmission-daemon", "-f", "-g", str(cfg)])
        for _ in range(100):
            r = subprocess.run(["transmission-remote", str(WEB_PORT), "-a", str(torrent)],
                               capture_output=True, text=True)
            if r.returncode == 0 and "success" in r.stdout:
                return
            time.sleep(0.2)
        raise RuntimeError("transmission RPC never answered")


class Aria2(Client):
    name = "aria2"

    def start(self, torrent):
        (self.work / "dl").mkdir()
        self.spawn(["aria2c", "--enable-dht=false", "--enable-dht6=false", "--enable-peer-exchange=false",
                    "--bt-enable-lpd=false", "--enable-color=false", "--summary-interval=0",
                    f"--listen-port={CLIENT_PORT}", f"--dir={self.work / 'dl'}", "--seed-ratio=0.0",
                    "--seed-time=60", str(torrent)])


class Rtorrent(Client):
    name = "rtorrent"

    def start(self, torrent):
        (self.work / "dl").mkdir()
        (self.work / "session").mkdir()
        rc = self.work / "rtorrent.rc"
        rc.write_text(textwrap.dedent(f"""
            directory.default.set = {self.work / 'dl'}
            session.path.set = {self.work / 'session'}
            network.port_range.set = {CLIENT_PORT}-{CLIENT_PORT}
            network.port_random.set = no
            dht.mode.set = disable
            protocol.pex.set = no
            trackers.use_udp.set = no
            protocol.encryption.set = allow_incoming,try_outgoing,enable_retry
            system.daemon.set = true
            load.start = {torrent}
        """))
        self.spawn(["rtorrent", "-n", "-o", f"import={rc}"])


class Anacrolix(Client):
    name = "anacrolix"

    def start(self, torrent):
        exe = shutil.which("torrent") or str(Path.home() / "go/bin/torrent")
        (self.work / "dl").mkdir()
        self.spawn([exe, "download", f"--addr=:{CLIENT_PORT}", "--dht=false", "--pex=false",
                    "--no-utp-peers", "--no-ipv6", "--no-port-forward", "--no-webtorrent", "--seed", str(torrent)],
                   cwd=self.work / "dl")


CLIENTS = {c.name: c for c in (Membrane, Rqbit, Libtorrent, Qbittorrent, Transmission, Aria2, Rtorrent, Anacrolix)}


# ---------------------------------------------------------------- one run


def run_once(client_cls, scenario, seed, out: Path, args):
    work = Path(tempfile.mkdtemp(prefix=f"sb-{client_cls.name}-", dir=args.work))
    swarm = subprocess.Popen(
        [str(target_dir(None) / "release/swarmbench"), "run", scenario, "--dir", str(work / "swarm"),
         "--seed", str(seed), "--tracker-port", str(TRACKER_PORT)],
        stdout=subprocess.PIPE, stderr=open(work / "swarm.log", "w"), text=True,
    )
    line = swarm.stdout.readline()
    if not line.startswith("ready"):
        raise RuntimeError(f"swarm did not start: {line!r}")
    torrent = Path(line.split(None, 1)[1].strip())
    client = client_cls(work, args)
    peak, cpu = 0, 0.0
    try:
        client.start(torrent)
        while swarm.poll() is None:
            pids = client.pids()
            peak = max(peak, sum(pss_kib(p) for p in pids))
            cpu = max(cpu, sum(cpu_s(p) for p in pids))
            time.sleep(0.5)
    finally:
        client.stop()
        if swarm.poll() is None:
            swarm.kill()
    result = json.loads((work / "swarm/result.json").read_text())
    name = args.membrane_label if client_cls is Membrane else client_cls.name
    result.update(client=name, peak_pss_mib=round(peak / 1024, 1), cpu_s=round(cpu, 1))
    dest = out / scenario
    dest.mkdir(parents=True, exist_ok=True)
    (dest / f"{name}-{seed}.json").write_text(json.dumps(result, indent=1))
    if not args.keep:
        shutil.rmtree(work, ignore_errors=True)
    return result


def med(rows, key):
    v = [r[key] for r in rows if r.get(key) is not None]
    return round(statistics.median(v), 1) if v else None


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--clients", default="membrane,qbittorrent,libtorrent,rtorrent,aria2,anacrolix")
    ap.add_argument("--scenarios", default="rare,mixed,slowtail")
    ap.add_argument("--seeds", default="1,2,3")
    ap.add_argument("--out", type=Path, default=Path("/tmp/swarmbench-out"))
    ap.add_argument("--work", default=None, help="where downloads go (default: system temp)")
    ap.add_argument("--membrane-target", help="CARGO_TARGET_DIR of the Membrane build to race (default: this repo's)")
    ap.add_argument("--membrane-label", default="membrane", help="name for that build in the results, e.g. membrane-dev")
    ap.add_argument("--keep", action="store_true", help="keep downloads and logs")
    a = ap.parse_args()

    subprocess.run(["cargo", "build", "--release", "-q", "-p", "swarmbench"], cwd=ROOT, check=True)
    if "membrane" in a.clients and not a.membrane_target:
        subprocess.run(["cargo", "build", "--release", "-q", "-p", "membrane-core", "--example", "interop_peer"],
                       cwd=ROOT, check=True)
    a.out.mkdir(parents=True, exist_ok=True)
    rows = []
    seeds = [int(s) for s in a.seeds.split(",")]
    for scenario in a.scenarios.split(","):
        for seed in seeds:
            # Clients take turns within a seed, so slow drift of the machine hits all alike.
            for name in a.clients.split(","):
                t = time.time()
                r = run_once(CLIENTS[name], scenario, seed, a.out, a)
                rows.append(r)
                print(f"{scenario:9} seed {seed} {r['client']:13} finish {r['finish_s']}s rare {r['rare_done_s']}s "
                      f"waste {r['waste_pct']}% pss {r['peak_pss_mib']} MiB cpu {r['cpu_s']}s "
                      f"({r['end']}, {time.time() - t:.0f}s)", flush=True)
    summary = []
    for scenario in a.scenarios.split(","):
        for name in a.clients.split(","):
            label = a.membrane_label if name == "membrane" else name
            rs = [r for r in rows if r["scenario"] == scenario and r["client"] == label]
            summary.append({
                "scenario": scenario, "client": label, "runs": len(rs),
                "finished": sum(r["finish_s"] is not None for r in rs),
                "finish_s": med(rs, "finish_s"), "t90_s": med(rs, "t90_s"),
                "rare_done_s": med(rs, "rare_done_s"),
                "rare_before_gone": med(rs, "rare_before_gone"),
                "waste_pct": med(rs, "waste_pct"), "peak_pss_mib": med(rs, "peak_pss_mib"),
                "cpu_s": med(rs, "cpu_s"), "best_possible_s": rs[0]["best_possible_s"] if rs else None,
            })
    (a.out / "summary.json").write_text(json.dumps(summary, indent=1))
    print()
    print(f"{'scenario':9} {'client':13} {'finish':>7} {'t90':>6} {'rare':>6} {'rare<gone':>9} {'waste%':>6} {'PSS':>6} {'CPU':>5}  (medians, seconds / MiB)")
    for s in summary:
        f = lambda v: "-" if v is None else str(v)
        print(f"{s['scenario']:9} {s['client']:13} {f(s['finish_s']):>7} {f(s['t90_s']):>6} {f(s['rare_done_s']):>6} "
              f"{f(s['rare_before_gone']):>9} {f(s['waste_pct']):>6} {f(s['peak_pss_mib']):>6} {f(s['cpu_s']):>5}")


if __name__ == "__main__":
    sys.exit(main())
