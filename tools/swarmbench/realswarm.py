#!/usr/bin/env python3
"""Race torrent clients on a real public swarm, one after the other, under the same caps.

    python realswarm.py --torrent FILE_OR_MAGNET --bin DIR --work DIR [--minutes 8]
                        [--down 2000000] [--up 256000] [--clients membrane-ref,membrane,qbittorrent,aria2,anacrolix]
                        [--out results.json]

Uses real internet traffic: every run downloads up to --minutes x --down bytes. Each client
starts from an empty folder with its own speed limiter set to --down/--up, DHT and peer
exchange on, port mapping off, on the same listen port. Progress (bytes verified) is read
from each client every second; the downloaded data is deleted after each run.

Clients and where they come from (--bin DIR):
  membrane-ref  DIR/membrane-ref/interop_peer.exe  Membrane before the engine race (reference)
  membrane      DIR/membrane/interop_peer.exe      Membrane now
  qbittorrent   the installed qBittorrent, with a profile of its own (web API on 127.0.0.1)
  aria2         DIR/aria2c.exe
  anacrolix     DIR/anacrolix-torrent.exe          anacrolix/torrent's CLI

Standard library only. Windows and Linux.
"""

import argparse
import base64
import ctypes
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import textwrap
import time
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

PORT = 16890
WEB = 18090
WINDOWS = os.name == "nt"


def private_bytes(pid):
    """Private memory of a process, bytes (Windows: Private Bytes; Linux: PSS)."""
    if not WINDOWS:
        try:
            for line in open(f"/proc/{pid}/smaps_rollup"):
                if line.startswith("Pss:"):
                    return int(line.split()[1]) * 1024
        except OSError:
            return 0
        return 0

    class Counters(ctypes.Structure):
        _fields_ = [("cb", ctypes.c_ulong), ("PageFaultCount", ctypes.c_ulong)] + [
            (n, ctypes.c_size_t) for n in (
                "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage",
                "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage",
                "PrivateUsage")]

    k32 = ctypes.windll.kernel32
    h = k32.OpenProcess(0x1000 | 0x0010, False, pid)  # QUERY_LIMITED_INFORMATION | VM_READ
    if not h:
        return 0
    try:
        c = Counters()
        c.cb = ctypes.sizeof(c)
        ok = ctypes.windll.psapi.GetProcessMemoryInfo(h, ctypes.byref(c), c.cb)
        return c.PrivateUsage if ok else 0
    finally:
        k32.CloseHandle(h)


def http(url, data=None, headers=None, timeout=5):
    req = urllib.request.Request(url, data=data, headers=headers or {})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


class Client:
    name = "?"

    def __init__(self, a, work: Path):
        self.a, self.work, self.proc = a, work, None
        self.dl = work / "dl"
        self.dl.mkdir(parents=True)

    def spawn(self, cmd, **kw):
        flags = subprocess.CREATE_NEW_PROCESS_GROUP if WINDOWS else 0
        self.log = open(self.work / "client.log", "w")
        self.proc = subprocess.Popen(cmd, stdout=kw.pop("stdout", self.log), stderr=subprocess.STDOUT,
                                     creationflags=flags, **kw)

    def progress(self):
        """(verified bytes, total bytes or None)."""
        raise NotImplementedError

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()


class Membrane(Client):
    name = "membrane"
    sub = "membrane"

    def start(self):
        exe = Path(self.a.bin).resolve() / self.sub / ("interop_peer.exe" if WINDOWS else "interop_peer")
        env = {**os.environ, "MEMBRANE_PUBLIC": "1", "MEMBRANE_DOWN_LIMIT": str(self.a.down),
               "MEMBRANE_UP_LIMIT": str(self.a.up), "RUST_LOG": "warn"}
        self.spawn([str(exe), str(self.dl), str(PORT), self.a.torrent], stdin=subprocess.PIPE,
                   stdout=subprocess.PIPE, env=env, text=True)
        self.last = (0, None)
        import threading

        def read():
            for line in self.proc.stdout:
                f = line.rstrip("\n").split("\t")
                if f[0] == "torrent" and len(f) > 3:
                    self.last = (int(f[2]), int(f[3]) or None)
        threading.Thread(target=read, daemon=True).start()

    def progress(self):
        return self.last

    def stop(self):
        if self.proc and self.proc.stdin:
            try:
                self.proc.stdin.close()
            except OSError:
                pass
        super().stop()


class MembraneRef(Membrane):
    name = "membrane-ref"
    sub = "membrane-ref"


def webui_password_hash():
    """qBittorrent 5 keeps its web UI off until a password is set: a random one it never needs
    (requests from localhost skip the login), in qBittorrent's PBKDF2 format."""
    salt = os.urandom(16)
    key = hashlib.pbkdf2_hmac("sha512", os.urandom(16), salt, 100_000, 64)
    return f"@ByteArray({base64.b64encode(salt).decode()}:{base64.b64encode(key).decode()})"


class Qbittorrent(Client):
    name = "qbittorrent"

    def start(self):
        exe = self.a.qbittorrent or shutil.which("qbittorrent") or r"C:\Program Files\qBittorrent\qbittorrent.exe"
        conf = self.work / "profile" / "qBittorrent" / "config"
        conf.mkdir(parents=True, exist_ok=True)
        (conf / "qBittorrent.ini" if WINDOWS else conf / "qBittorrent.conf").write_text(textwrap.dedent(f"""
            [LegalNotice]
            Accepted=true

            [BitTorrent]
            Session\\Port={PORT}
            Session\\DefaultSavePath={self.dl.as_posix()}
            Session\\TempPathEnabled=false
            Session\\QueueingSystemEnabled=false
            Session\\GlobalDLSpeedLimit={self.a.down // 1024}
            Session\\GlobalUPSpeedLimit={self.a.up // 1024}
            Session\\IgnoreLimitsOnLAN=false
            Session\\AddTorrentStopped=false

            [Preferences]
            Connection\\UPnP=false
            General\\StartMinimized=true
            WebUI\\Enabled=true
            WebUI\\Port={WEB}
            WebUI\\Username=realswarm
            WebUI\\Password_PBKDF2="{webui_password_hash()}"
            WebUI\\LocalHostAuth=false
            WebUI\\CSRFProtection=false
            WebUI\\HostHeaderValidation=false
        """))
        self.spawn([exe, f"--profile={self.work / 'profile'}", f"--webui-port={WEB}"])
        base = f"http://127.0.0.1:{WEB}/api/v2"
        for _ in range(150):
            try:
                # A slow answer to an add that went through must not add it twice.
                if json.loads(http(f"{base}/torrents/info")):
                    return
                if self.a.torrent.startswith("magnet:"):
                    http(f"{base}/torrents/add", urllib.parse.urlencode({"urls": self.a.torrent}).encode(),
                         {"Content-Type": "application/x-www-form-urlencoded"})
                else:
                    b = "realswarm"
                    body = (f"--{b}\r\nContent-Disposition: form-data; name=\"torrents\"; filename=\"t.torrent\"\r\n"
                            "Content-Type: application/x-bittorrent\r\n\r\n").encode() + \
                        Path(self.a.torrent).read_bytes() + f"\r\n--{b}--\r\n".encode()
                    http(f"{base}/torrents/add", body, {"Content-Type": f"multipart/form-data; boundary={b}"})
                return
            except (OSError, ValueError):
                time.sleep(0.2)
        raise RuntimeError("qBittorrent's web API never answered")

    def progress(self):
        try:
            t = json.loads(http(f"http://127.0.0.1:{WEB}/api/v2/torrents/info"))
        except (OSError, ValueError):
            return (0, None)
        if not t:
            return (0, None)
        return (int(t[0]["completed"]), int(t[0]["size"]) or None)

    def stop(self):
        try:
            http(f"http://127.0.0.1:{WEB}/api/v2/app/shutdown", b"")
            self.proc.wait(20)
        except (OSError, subprocess.TimeoutExpired):
            pass
        super().stop()


class Aria2(Client):
    name = "aria2"

    def start(self):
        exe = Path(self.a.bin).resolve() / ("aria2c.exe" if WINDOWS else "aria2c")
        if not exe.exists():
            exe = shutil.which("aria2c")
        self.spawn([str(exe), "--enable-rpc", f"--rpc-listen-port={WEB}", "--enable-dht=true",
                    "--enable-peer-exchange=true", f"--listen-port={PORT}", f"--dht-listen-port={PORT}",
                    f"--dir={self.dl}", f"--max-overall-download-limit={self.a.down}",
                    f"--max-overall-upload-limit={self.a.up}", "--seed-time=0", "--summary-interval=0",
                    "--enable-color=false", self.a.torrent])

    def rpc(self, method, *params):
        body = json.dumps({"jsonrpc": "2.0", "id": "r", "method": method, "params": list(params)}).encode()
        return json.loads(http(f"http://127.0.0.1:{WEB}/jsonrpc", body))["result"]

    def progress(self):
        try:
            items = self.rpc("aria2.tellActive", ["completedLength", "totalLength", "followedBy"]) + \
                self.rpc("aria2.tellStopped", 0, 10, ["completedLength", "totalLength"])
        except (OSError, ValueError, KeyError):
            return (0, None)
        best = max(items, key=lambda i: int(i["totalLength"]), default=None)
        return (int(best["completedLength"]), int(best["totalLength"]) or None) if best else (0, None)


class Anacrolix(Client):
    name = "anacrolix"
    UNITS = {"B": 1, "kB": 1e3, "MB": 1e6, "GB": 1e9}

    def start(self):
        exe = Path(self.a.bin).resolve() / ("anacrolix-torrent.exe" if WINDOWS else "anacrolix-torrent")
        packed = Path(self.a.bin).resolve() / "anacrolix-torrent.zip"
        if not exe.exists() and packed.exists():
            with zipfile.ZipFile(packed) as z:
                z.extract(exe.name, self.a.bin)
        if not exe.exists():
            exe = shutil.which("torrent")
        self.spawn([str(exe), "download", f"--addr=:{PORT}", "--no-port-forward",
                    f"--download-rate={self.a.down}", f"--upload-rate={self.a.up}", self.a.torrent],
                   cwd=self.dl)

    def progress(self):
        # "12.0s: 1 torrents, 1 infos, 37 MB/134 MB ready, ..." every 3 s; about 2 digits.
        try:
            tail = (self.work / "client.log").read_text(errors="replace")[-2000:]
        except OSError:
            return (0, None)
        m = re.findall(r"([\d.]+) (\w?B)/([\d.]+) (\w?B) ready", tail)
        if not m:
            return (0, None)
        d, du, t, tu = m[-1]
        return (int(float(d) * self.UNITS.get(du, 1)), int(float(t) * self.UNITS.get(tu, 1)) or None)


CLIENTS = {c.name: c for c in (MembraneRef, Membrane, Qbittorrent, Aria2, Anacrolix)}


def run(cls, a, base: Path):
    work = base / cls.name
    shutil.rmtree(work, ignore_errors=True)
    c = cls(a, work)
    t0 = time.time()
    c.start()
    timeline, peak, finish = [], 0, None
    try:
        while time.time() - t0 < a.minutes * 60:
            time.sleep(1)
            done, total = c.progress()
            t = round(time.time() - t0, 1)
            timeline.append((t, done))
            peak = max(peak, private_bytes(c.proc.pid))
            if total and done >= total:
                finish = t
                break
            if c.proc.poll() is not None:
                # anacrolix exits once done; its progress line has only about 2 digits.
                if total and done >= 0.97 * total and c.proc.returncode == 0:
                    finish = t
                break
    finally:
        c.stop()
    done = timeline[-1][1] if timeline else 0
    first_mb = next((t for t, d in timeline if d >= 1 << 20), None)
    result = {"client": cls.name, "finish_s": finish, "done_bytes": done, "seconds": timeline[-1][0] if timeline else 0,
              "first_mib_s": first_mb, "avg_bytes_s": round(done / max(timeline[-1][0], 1)) if timeline else 0,
              "peak_private_mib": round(peak / 2**20, 1), "timeline": timeline}
    shutil.rmtree(work / "dl", ignore_errors=True)
    return result


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--torrent", required=True)
    ap.add_argument("--bin", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--minutes", type=float, default=8)
    ap.add_argument("--down", type=int, default=2_000_000)
    ap.add_argument("--up", type=int, default=256_000)
    ap.add_argument("--clients", default=",".join(CLIENTS))
    ap.add_argument("--qbittorrent", help="path to qbittorrent(.exe) if not the default")
    ap.add_argument("--out", default="realswarm.json")
    a = ap.parse_args()
    if not a.torrent.startswith("magnet:"):
        a.torrent = str(Path(a.torrent).resolve())
    base = Path(a.work).resolve()
    base.mkdir(parents=True, exist_ok=True)
    results = []
    for name in a.clients.split(","):
        r = run(CLIENTS[name], a, base)
        results.append(r)
        print(f"{name:13} finish {r['finish_s']}s  done {r['done_bytes'] / 1e6:.0f} MB in {r['seconds']}s  "
              f"avg {r['avg_bytes_s'] / 1e6:.2f} MB/s  first MiB {r['first_mib_s']}s  "
              f"private {r['peak_private_mib']} MiB", flush=True)
        Path(a.out).write_text(json.dumps({"torrent": a.torrent, "down": a.down, "up": a.up,
                                           "minutes": a.minutes, "runs": results}, indent=1))


if __name__ == "__main__":
    sys.exit(main())
