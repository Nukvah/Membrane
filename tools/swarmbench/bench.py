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

The dht-* scenarios are the exception: the client gets a magnet link with no tracker and DHT on,
starting from the made-up DHT's nodes only (see swarmbench's dht.rs). Membrane alone runs them for
now. So are the utp-* scenarios, where the peers speak only uTP over a network with delay, loss
and a queue in front of the line (see swarmbench's utp.rs).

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
import resource
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import textwrap
import time
import urllib.parse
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
        self.up_limit = None
        # Milliseconds each block write waits, like a busy disk (Membrane only).
        self.slow_writes = None
        # The made-up DHT's nodes to start from (`ip:port,...`), in the dht-* scenarios.
        self.dht_bootstrap = None

    def start(self, sources):
        """Add the torrents (paths or magnet links) and start; data already in work/dl is seeded."""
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

    def start(self, sources):
        exe = target_dir(self.args.membrane_target) / "release/examples/interop_peer"
        self.spawn(
            [str(exe), str(self.work / "dl"), str(CLIENT_PORT), *map(str, sources)],
            stdin=subprocess.PIPE,
            env={**os.environ, "RUST_LOG": "warn",
                 **({"MEMBRANE_UP_LIMIT": str(self.up_limit)} if self.up_limit else {}),
                 **({"MEMBRANE_SLOW_WRITES": str(self.slow_writes)} if self.slow_writes else {}),
                 **({"MEMBRANE_DHT_BOOTSTRAP": self.dht_bootstrap} if self.dht_bootstrap else {})},
        )

    def stop(self):
        if self.proc and self.proc.stdin:
            self.proc.stdin.close()
            # Closing stdin lets it quit on its own (and end a swarm recording properly).
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                pass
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

    def start(self, sources):
        exe = shutil.which("rqbit") or "/tmp/rqbit/bin/rqbit"
        env = {**os.environ, "RQBIT_LOG_LEVEL_CONSOLE": "warn"}
        if not ipv6_works():
            env["LD_PRELOAD"] = v6shim()
        self.spawn(
            [exe, "--disable-dht", "--disable-dht-persistence", "--ipv4-only", "--disable-lsd",
             "--disable-upnp-port-forward", "--listen-port", str(CLIENT_PORT),
             "download", "--disable-http-api", "-o", str(self.work / "dl"), *map(str, sources)],
            env=env,
        )


LT_SCRIPT = textwrap.dedent("""
    import sys, time, libtorrent as lt
    save, port, sources = sys.argv[1], int(sys.argv[2]), sys.argv[3:]
    s = lt.session({
        'listen_interfaces': f'0.0.0.0:{port}',
        'enable_dht': False, 'enable_lsd': False, 'enable_upnp': False, 'enable_natpmp': False,
        'enable_outgoing_utp': False, 'enable_incoming_utp': False,
        'out_enc_policy': lt.enc_policy.disabled, 'in_enc_policy': lt.enc_policy.enabled,
        'alert_mask': 0,
        # No queue: every torrent runs at once, as in the other clients.
        'active_downloads': -1, 'active_seeds': -1, 'active_limit': -1, 'active_checking': -1,
    })
    for src in sources:
        if src.startswith('magnet:'):
            p = lt.parse_magnet_uri(src)
            p.save_path = save
            s.add_torrent(p)
        else:
            s.add_torrent({'ti': lt.torrent_info(src), 'save_path': save})
    while True:
        time.sleep(1)
""")


class Libtorrent(Client):
    name = "libtorrent"

    def start(self, sources):
        script = self.work / "lt_client.py"
        script.write_text(LT_SCRIPT)
        (self.work / "dl").mkdir(exist_ok=True)
        self.spawn([sys.executable, "-I", str(script), str(self.work / "dl"), str(CLIENT_PORT), *map(str, sources)])


class Qbittorrent(Client):
    name = "qbittorrent"

    def start(self, sources):
        conf = self.work / "profile/qBittorrent/config"
        conf.mkdir(parents=True)
        (self.work / "dl").mkdir(exist_ok=True)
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
        for src in sources:
            if str(src).startswith("magnet:"):
                body = urllib.parse.urlencode({"urls": src}).encode()
                ctype = "application/x-www-form-urlencoded"
            else:
                body = (
                    f"--{boundary}\r\nContent-Disposition: form-data; name=\"torrents\"; filename=\"bench.torrent\"\r\n"
                    "Content-Type: application/x-bittorrent\r\n\r\n"
                ).encode() + Path(src).read_bytes() + f"\r\n--{boundary}--\r\n".encode()
                ctype = f"multipart/form-data; boundary={boundary}"
            for _ in range(100):
                try:
                    req = urllib.request.Request(url, data=body, headers={"Content-Type": ctype})
                    urllib.request.urlopen(req, timeout=5).read()
                    break
                except OSError:
                    time.sleep(0.2)
            else:
                raise RuntimeError("qbittorrent web API never answered")


class Transmission(Client):
    name = "transmission"

    def start(self, sources):
        cfg = self.work / "config"
        cfg.mkdir()
        (self.work / "dl").mkdir(exist_ok=True)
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
        for src in sources:
            for _ in range(100):
                r = subprocess.run(["transmission-remote", str(WEB_PORT), "-a", str(src)],
                                   capture_output=True, text=True)
                if r.returncode == 0 and "success" in r.stdout:
                    break
                time.sleep(0.2)
            else:
                raise RuntimeError("transmission RPC never answered")


class Aria2(Client):
    name = "aria2"

    def start(self, sources):
        (self.work / "dl").mkdir(exist_ok=True)
        # -V: check data already there (and seed it); -j: no queue.
        self.spawn(["aria2c", "--enable-dht=false", "--enable-dht6=false", "--enable-peer-exchange=false",
                    "--bt-enable-lpd=false", "--enable-color=false", "--summary-interval=0",
                    f"--listen-port={CLIENT_PORT}", f"--dir={self.work / 'dl'}", "--seed-ratio=0.0",
                    "--seed-time=60", "-V", "-j", "100", *map(str, sources)])


class Rtorrent(Client):
    name = "rtorrent"

    def start(self, sources):
        (self.work / "dl").mkdir(exist_ok=True)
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
        """) + "".join(f'load.start = "{s}"\n' for s in sources))
        self.spawn(["rtorrent", "-n", "-o", f"import={rc}"])


class Anacrolix(Client):
    name = "anacrolix"

    def start(self, sources):
        exe = shutil.which("torrent") or str(Path.home() / "go/bin/torrent")
        (self.work / "dl").mkdir(exist_ok=True)
        self.spawn([exe, "download", f"--addr=:{CLIENT_PORT}", "--dht=false", "--pex=false",
                    "--no-utp-peers", "--no-ipv6", "--no-port-forward", "--no-webtorrent", "--seed",
                    "--verify", *map(str, sources)],
                   cwd=self.work / "dl")


CLIENTS = {c.name: c for c in (Membrane, Rqbit, Libtorrent, Qbittorrent, Transmission, Aria2, Rtorrent, Anacrolix)}


# ---------------------------------------------------------------- one run


# `many`: this many `small` swarms at once, each its own torrent, tracker and peers.
MANY = 40


def scenario_dir(scenario):
    """Folder name for a scenario's results: `replay:FILE` becomes `replay-<file name>`."""
    if scenario.startswith("replay:"):
        return "replay-" + Path(scenario[len("replay:"):]).stem
    return scenario


def is_dht(scenario):
    """Peers only on swarmbench's made-up DHT: a magnet link with no tracker."""
    return scenario.startswith("dht-")


def is_utp(scenario):
    """Peers that speak only uTP, behind swarmbench's made-up network (utp.rs)."""
    return scenario.startswith("utp-")


def raise_file_limit():
    """The made-up DHT is a socket per node (1000): more than the usual soft limit of open files."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if hard == resource.RLIM_INFINITY or hard > soft:
        resource.setrlimit(resource.RLIMIT_NOFILE, (hard if hard != resource.RLIM_INFINITY else 65536, hard))


def start_swarm(scenario, seed, work: Path, i=0):
    """Starts one swarmbench; returns the process, the .torrent, the magnet link, the client's
    upload cap the scenario sets (bytes a second, or None) and the DHT nodes to start from
    (`ip:port,...`, or None)."""
    # From a magnet link the client connects out: some clients take no incoming peers before
    # they have the metadata. `startin` is the same swarm with the peers connecting in, as
    # peers behind a router do.
    listen = ["--listen"] if scenario in ("start", "v2-start") else []
    if scenario == "startin":
        scenario = "start"
    swarm = subprocess.Popen(
        [str(target_dir(None) / "release/swarmbench"), "run", scenario, "--dir", str(work / f"swarm{i}"),
         "--seed", str(seed + 1000 * i), "--tracker-port", str(TRACKER_PORT + i),
         "--peer-port", str(26881 + i), "--client-dir", str(work / "dl"), *listen],
        stdout=subprocess.PIPE, stderr=open(work / f"swarm{i}.log", "w"), text=True,
        preexec_fn=raise_file_limit,
    )
    line = swarm.stdout.readline().split()
    if not line or line[0] != "ready":
        raise RuntimeError(f"swarm did not start: {line!r}")
    up = next((int(x[3:]) for x in line[3:] if x.startswith("up=")), None)
    dht = next((x[4:] for x in line[3:] if x.startswith("dht=")), None)
    return swarm, Path(line[1]), line[2], up, dht


def combine(results):
    """`many`: one result for all the swarms, timed from the first one's start."""
    t0 = min(r["t0_unix"] for r in results if r.get("t0_unix"))
    shift = lambda r, k: None if r.get(k) is None or not r.get("t0_unix") else r["t0_unix"] - t0 + r[k]
    finish = [shift(r, "finish_s") for r in results]
    size = sum(r["size_bytes"] for r in results)
    return {
        "scenario": "many", "seed": results[0]["seed"], "end": ",".join(sorted({r["end"] for r in results})),
        "swarms": len(results), "size_bytes": size,
        "finish_s": round(max(finish), 2) if all(f is not None for f in finish) else None,
        "t50_s": (lambda d: round(d[len(results) // 2], 2) if len(d) > len(results) // 2 else None)(
            sorted(f for f in finish if f is not None)),
        "swarms_done": sum(f is not None for f in finish),
        "first_block_s": min((shift(r, "first_block_s") for r in results if r.get("first_block_s") is not None), default=None),
        "waste_pct": round((sum(r["bytes_sent"] for r in results) - size) / size * 100, 2),
        "best_possible_s": max(r["best_possible_s"] for r in results),
        "rare_done_s": None,
    }


SLOW_WRITES = {"drops": 20}


def self_checked(client):
    """Whether Membrane logged a "self-check failed" line yet (see run_once)."""
    if not isinstance(client, Membrane):
        return False
    log = client.work / "client.log"
    return log.exists() and b"self-check failed" in log.read_bytes()


def run_once(client_cls, scenario, seed, out: Path, args):
    work = Path(tempfile.mkdtemp(prefix=f"sb-{client_cls.name}-", dir=args.work))
    (work / "dl").mkdir()
    swarms = []
    try:
        if scenario == "many":
            swarms = [start_swarm("small", seed, work, i) for i in range(MANY)]
            sources = [t for _, t, *_ in swarms]
        else:
            swarms = [start_swarm(scenario, seed, work)]
            _, torrent, magnet, *_ = swarms[0]
            sources = [magnet if scenario in ("start", "startin", "v2-start") or is_dht(scenario) else torrent]
    except Exception:
        for sw, *_ in swarms:
            sw.kill()
        raise
    client = client_cls(work, args)
    # Only Membrane takes the cap for now (MEMBRANE_UP_LIMIT); the others run uncapped.
    client.up_limit = swarms[0][3]
    client.dht_bootstrap = swarms[0][4]
    # Peers that drop at any moment, against a disk slow enough that some drop while a block
    # of theirs waits to be written (as on a busy Windows disk).
    client.slow_writes = SLOW_WRITES.get(scenario)
    peak, cpu = 0, 0.0
    launched = time.time()
    aborted = False
    try:
        client.start(sources)
        while any(sw.poll() is None for sw, *_ in swarms):
            pids = client.pids()
            peak = max(peak, sum(pss_kib(p) for p in pids))
            cpu = max(cpu, sum(cpu_s(p) for p in pids))
            if self_checked(client):
                # The run already failed: no need to wait out the swarm's timeout.
                aborted = True
                break
            time.sleep(0.5)
    finally:
        client.stop()
        for sw, *_ in swarms:
            if sw.poll() is None:
                sw.kill()
    if aborted:
        # A swarm killed early writes no result.
        result = {"finish_s": None, "copy_s": None, "end": "self-check"}
    else:
        results = [json.loads((work / f"swarm{i}/result.json").read_text()) for i in range(len(swarms))]
        result = combine(results) if scenario == "many" else results[0]
    result["scenario"] = scenario
    if scenario != "many" and result.get("t0_unix"):
        # From the client's launch, not its first handshake (which starts the swarm's clock).
        hs = result["t0_unix"] - launched
        result["handshake_s"] = round(hs, 2)
        for k in ("metadata_s", "first_block_s", "first_piece_s"):
            if result.get(k) is not None:
                result[k + "_launch"] = round(result[k] + hs, 2)
    if result.get("dht_first_values_unix"):
        # When a DHT node first handed the client the peers, from its launch.
        result["dht_peers_s_launch"] = round(result["dht_first_values_unix"] - launched, 2)
    if client_cls is Membrane and "sent" in result.get("end", "").split(","):
        # Membrane tells its peers each piece it gets (HAVE). Every block sent but no word
        # that it has them all means it never finished: it hung, however soon the last block
        # went out.
        result["finish_s"] = None
    if client_cls is Membrane:
        # The engine logs each state that should never last as "self-check failed" (see
        # DownloadLoop::self_check): a run with any did not go right, however fast it was.
        log = (work / "client.log").read_text(errors="replace").splitlines()
        failed = [line for line in log if "self-check failed" in line]
        result["self_checks"] = len(failed)
        if failed:
            result["self_check_first"] = failed[0][-300:]
    add_gaps(result)
    name = args.membrane_label if client_cls is Membrane else client_cls.name
    result.update(client=name, peak_pss_mib=round(peak / 1024, 1), cpu_s=round(cpu, 1))
    dest = out / scenario_dir(scenario)
    dest.mkdir(parents=True, exist_ok=True)
    (dest / f"{name}-{seed}.json").write_text(json.dumps(result, indent=1))
    if not args.keep:
        shutil.rmtree(work, ignore_errors=True)
    return result


def gap(value, best):
    """How far above the theoretical best, in percent."""
    if value is None or not best:
        return None
    return round((value / best - 1) * 100, 1)


def add_gaps(r):
    """The goal is the theoretical best, not the other clients: every result also says how far
    it is from it. Seeding: the first full copy out, and every peer done."""
    if r.get("ratio_target"):
        # Seeding to a ratio: the time to it, against uploading it at the full line.
        r["gap_pct"] = gap(r.get("ratio_s"), r.get("best_ratio_s"))
        return
    main = r.get("copy_s") if r["scenario"] in ("seeder", "utp-seed") else r.get("finish_s")
    r["gap_pct"] = gap(main, r.get("best_possible_s"))
    if r.get("best_peers_done_s"):
        r["gap_all_pct"] = gap(r.get("peers_all_done_s"), r["best_peers_done_s"])


# What to show for each scenario, besides finish time, waste, memory and CPU.
EXTRA = {
    "rare": ["t90_s", "rare_done_s", "rare_before_gone"],
    "mixed": ["t90_s"],
    "v2-mixed": ["t90_s"],
    "hybrid-mixed": ["t90_s"],
    "v2-start": ["handshake_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch",
                 "hash_requests", "hash_rejects"],
    "slowtail": ["t90_s"],
    "tft": ["client_up_mib", "tft_unchoked_share"],
    "start": ["handshake_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch"],
    "startin": ["handshake_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch"],
    **{s: ["dht_peers_s_launch", "handshake_s", "metadata_s_launch", "first_piece_s_launch", "dht_queries",
           "dht_nodes_asked"] for s in ("dht-cold", "dht-warm", "dht-lossy")},
    "utp-clean": ["t90_s", "first_piece_s", "utp_down_queue_p95_ms", "utp_lost"],
    "utp-loss": ["t90_s", "first_piece_s", "utp_down_queue_p95_ms", "utp_lost"],
    "utp-seed": ["copy_s", "peers_all_done_s", "utp_up_queue_p50_ms", "utp_up_queue_p95_ms", "utp_up_queue_drops"],
    "rough": ["t90_s", "bad_mib", "bad_mib_after_first"],
    "many": ["t50_s", "swarms_done"],
    "webseed": ["t90_s", "first_piece_s"],
    "seed12": ["ratio_s", "ratio_1_s", "best_ratio_s", "client_up_mib", "client_share_pct"],
    "seeder": ["copy_s", "client_up_at_copy_mib", "peers_median_done_s", "peers_all_done_s", "gap_all_pct",
               "client_up_mib"],
}
HEAD = {"t90_s": "t90", "rare_done_s": "rare", "rare_before_gone": "rare<gone", "client_up_mib": "upMiB",
        "tft_unchoked_share": "unchoked", "handshake_s": "hshake", "metadata_s_launch": "meta",
        "first_block_s_launch": "1stblk", "dht_peers_s_launch": "dhtpeer", "dht_queries": "queries",
        "dht_nodes_asked": "asked", "utp_down_queue_p95_ms": "q95ms", "utp_lost": "lost",
        "utp_up_queue_p50_ms": "upq50ms", "utp_up_queue_p95_ms": "upq95ms", "utp_up_queue_drops": "updrops", "first_piece_s_launch": "1stpc",
        "bad_mib": "badMiB", "bad_mib_after_first": "bad>1st", "t50_s": "t50", "copy_s": "copy",
        "client_up_at_copy_mib": "up@copy", "swarms_done": "done", "gap_pct": "gap%", "gap_all_pct": "gapAll%", "peers_median_done_s": "peers50", "peers_all_done_s": "peers100",
        "ratio_s": "ratio", "ratio_1_s": "ratio1", "best_ratio_s": "bestRatio", "client_share_pct": "share%"}


def med(rows, key):
    v = [r[key] for r in rows if r.get(key) is not None]
    return round(statistics.median(v), 1) if v else None


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--clients", default="membrane,qbittorrent,libtorrent,rtorrent,aria2,anacrolix")
    ap.add_argument("--scenarios", default="rare,mixed,slowtail,tft,start,startin,rough,many,seeder,seed12")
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
                if (is_dht(scenario) or is_utp(scenario)) and name != "membrane":
                    # Only Membrane can be pointed at the made-up DHT's nodes so far, and the
                    # others run with uTP off.
                    continue
                t = time.time()
                try:
                    r = run_once(CLIENTS[name], scenario, seed, a.out, a)
                except Exception as e:
                    print(f"{scenario:9} seed {seed} {name:13} failed: {e!r}", flush=True)
                    continue
                rows.append(r)
                extra = " ".join(f"{HEAD.get(k, k)} {r.get(k)}" for k in EXTRA.get(scenario, []))
                print(f"{scenario:9} seed {seed} {r['client']:13} finish {r['finish_s']}s gap {r.get('gap_pct')}% {extra} "
                      f"waste {r.get('waste_pct')}% pss {r['peak_pss_mib']} MiB cpu {r['cpu_s']}s "
                      f"({r['end']}, {time.time() - t:.0f}s)"
                      + (f" self-checks {r['self_checks']}: {r['self_check_first']}" if r.get("self_checks") else ""),
                      flush=True)
    summary = []
    for scenario in a.scenarios.split(","):
        for name in a.clients.split(","):
            label = a.membrane_label if name == "membrane" else name
            rs = [r for r in rows if r["scenario"] == scenario and r["client"] == label]
            row = {"scenario": scenario, "client": label, "runs": len(rs),
                   "finished": sum(r["finish_s"] is not None for r in rs),
                   "best_possible_s": rs[0].get("best_possible_s") if rs else None}
            for k in ["finish_s", "gap_pct", "waste_pct", "peak_pss_mib", "cpu_s"] + EXTRA.get(scenario, []):
                row[k] = med(rs, k)
            summary.append(row)
    (a.out / "summary.json").write_text(json.dumps(summary, indent=1))
    f = lambda v: "-" if v is None else str(v)
    for scenario in a.scenarios.split(","):
        keys = ["finish_s", "gap_pct"] + EXTRA.get(scenario, []) + ["waste_pct", "peak_pss_mib", "cpu_s"]
        heads = {"finish_s": "finish", "waste_pct": "waste%", "peak_pss_mib": "PSS", "cpu_s": "CPU", **HEAD}
        best = next((s["best_possible_s"] for s in summary if s["scenario"] == scenario), None)
        print(f"\n{scenario} (best {f(best)} s; medians, seconds / MiB)")
        print(f"{'client':13} " + " ".join(f"{heads[k]:>9}" for k in keys))
        for s in summary:
            if s["scenario"] == scenario:
                print(f"{s['client']:13} " + " ".join(f"{f(s[k]):>9}" for k in keys))


if __name__ == "__main__":
    sys.exit(main())
