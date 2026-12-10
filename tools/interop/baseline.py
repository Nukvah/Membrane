#!/usr/bin/env python3
"""Engine baseline on localhost: speed, rate cap and memory under load, no internet traffic.

    python3 tools/interop/baseline.py [--work DIR] [--load-minutes N] [--json PATH]

Engine only (the `soak` example, no window), release build. Three runs:

  speed  one `local_swarm` seeder with 2 made-up 1000 MiB torrents, no cap: seconds until both
         are done and peak memory.
  cap    the same seeder, a fresh download capped at 600 KiB/s for 60 s: first second and the
         highest 5-second average (M4 measured the rate limiter this way).
  load   the M1 profile: the seeder, `crowd` with 220 slow peers (16 KB/s each way, TCP and
         uTP) and 1,800 addresses where nothing listens, download capped at 1 MB/s and upload
         at 0.5 MB/s, for --load-minutes (default 10): live peers and memory over time, and how much
         memory still moved in the second half.

Memory is PSS and RSS on Linux. Prints a summary and writes it as JSON with --json.
Every M7 stage runs this before and after, next to `interop.py`.
"""

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SEED_PORT = 17001
CROWD_PORT = 17100
CROWD = 220
DEAD = 1800


def exe(name: str) -> str:
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    return str(target / "release/examples" / (name + (".exe" if os.name == "nt" else "")))


def soak(folder: Path, minutes: float, sources: list[Path], env: dict, stop_when_done=0):
    """Runs soak, returns its rows as dicts. Stops early once done_MB reaches stop_when_done."""
    if folder.exists():
        shutil.rmtree(folder)
    p = subprocess.Popen(
        [exe("soak"), str(folder), str(minutes), *map(str, sources)],
        stdout=subprocess.PIPE, text=True,
        env={**os.environ, "RUST_LOG": "warn", "MEMBRANE_SOAK_EVERY": "1", **env},
    )
    head, rows = None, []
    for line in p.stdout:
        f = line.split()
        if head is None:
            head = f
            continue
        row = dict(zip(head, map(float, f)))
        rows.append(row)
        if stop_when_done and row["done_MB"] >= stop_when_done:
            break
    p.terminate()
    p.wait()
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    ap.add_argument("--work", type=Path, default=Path(os.environ.get("TMPDIR", "/tmp")) / "membrane-baseline")
    ap.add_argument("--load-minutes", type=float, default=10)
    ap.add_argument("--json", type=Path)
    a = ap.parse_args()

    print("building examples…", flush=True)
    subprocess.run(
        ["cargo", "build", "--release", "-q", "-p", "membrane-core",
         "--example", "soak", "--example", "local_swarm", "--example", "crowd"],
        cwd=ROOT, check=True,
    )
    work = a.work.resolve()
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)

    seeder = subprocess.Popen(
        [exe("local_swarm"), str(work / "seed"), "2", "1000", str(SEED_PORT)],
        stdout=subprocess.PIPE, text=True, env={**os.environ, "RUST_LOG": "warn"},
    )
    procs = [seeder]
    result = {}
    try:
        for line in seeder.stdout:
            if line.startswith("ready"):
                break
        torrents = [work / "seed/0.torrent", work / "seed/1.torrent"]
        seed = f"127.0.0.1:{SEED_PORT}"
        total_mb = 2 * 1000 * 1.048576

        print("speed…", flush=True)
        rows = soak(work / "speed", 5, torrents, {"MEMBRANE_PEERS": seed}, stop_when_done=total_mb - 0.5)
        done = rows[-1]
        result["speed"] = {
            "mb": round(done["done_MB"]),
            "seconds": done["secs"],
            "mb_per_s": round(done["done_MB"] / done["secs"], 1),
            "peak_pss_mb": max(r["private_MB"] for r in rows),
            "peak_rss_mb": max(r["resident_MB"] for r in rows),
        }

        print("cap…", flush=True)
        rows = soak(work / "cap", 1, torrents, {"MEMBRANE_PEERS": seed, "MEMBRANE_DOWN_LIMIT": str(600 * 1024)})
        got = [r["got_kBps"] for r in rows]
        five = [sum(got[i:i + 5]) / 5 for i in range(1, len(got) - 4)]
        first = next((i for i, g in enumerate(got) if g > 0), 0)
        result["cap"] = {
            "cap_kib_s": 600,
            "first_second_kib": round(got[first]),
            "highest_5s_kib_s": round(max(five)),
            "lowest_5s_kib_s": round(min(five[first:])),
        }

        print(f"load ({a.load_minutes} min)…", flush=True)
        # The crowd fetches from the seeder too, so it isn't only fed by Membrane.
        crowd = subprocess.Popen(
            [exe("crowd"), str(work / "crowd"), str(CROWD_PORT), str(CROWD), seed, *map(str, torrents)],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env={**os.environ, "RUST_LOG": "error"},
        )
        procs.append(crowd)
        peers = crowd.stdout.readline().strip().split(",")
        dead = [f"127.0.{2 + i // 200}.{1 + i % 200}:{20000 + i}" for i in range(DEAD)]
        rows = soak(
            work / "load", a.load_minutes, torrents,
            {
                "MEMBRANE_PEERS": ",".join([seed, *peers, *dead]),
                "MEMBRANE_DOWN_LIMIT": str(1 << 20),
                "MEMBRANE_UP_LIMIT": str(512 << 10),
            },
        )

        def at(minute):
            r = min(rows, key=lambda r: abs(r["secs"] - minute * 60))
            return {"minute": minute, "peers": int(r["peers"]), "pss_mb": r["private_MB"], "rss_mb": r["resident_MB"]}

        marks = [m for m in (1, 3, 6, 10) if m <= a.load_minutes]
        half = [r["private_MB"] for r in rows if r["secs"] >= rows[-1]["secs"] / 2]
        result["load"] = {
            "minutes": a.load_minutes,
            "over_time": [at(m) for m in marks],
            "peak_pss_mb": max(r["private_MB"] for r in rows),
            "peak_peers": int(max(r["peers"] for r in rows)),
            "change_second_half_mb": round(half[-1] - half[0], 1),
            "downloaded_mb": rows[-1]["done_MB"],
        }
    finally:
        for p in procs:
            # Windows has no SIGINT for other processes: end them there.
            if os.name == "nt":
                p.terminate()
            else:
                p.send_signal(signal.SIGINT)
        for p in procs:
            try:
                p.wait(10)
            except subprocess.TimeoutExpired:
                p.kill()
        shutil.rmtree(work, ignore_errors=True)

    print(json.dumps(result, indent=1))
    if a.json:
        a.json.write_text(json.dumps(result, indent=1))


if __name__ == "__main__":
    sys.exit(main())
