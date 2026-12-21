#!/usr/bin/env python3
"""Runs seed_library(.exe) against a tiny local HTTP tracker that counts announces.

    python seed_library.py EXE WORK_DIR [COUNT=1000] [SECS=300] [INTERVAL=120]

The tracker hands out no peers and an announce interval of INTERVAL seconds. Writes
WORK_DIR/announces.csv (time, info hash, event) and prints a summary. Local only.
"""
import csv, subprocess, sys, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

exe, work = sys.argv[1], Path(sys.argv[2])
count = int(sys.argv[3]) if len(sys.argv) > 3 else 1000
secs = int(sys.argv[4]) if len(sys.argv) > 4 else 300
interval = int(sys.argv[5]) if len(sys.argv) > 5 else 120
work.mkdir(parents=True, exist_ok=True)
log, lock = [], threading.Lock()

class T(BaseHTTPRequestHandler):
    def do_GET(self):
        q = urllib.parse.urlparse(self.path).query
        args = dict(urllib.parse.parse_qsl(q, encoding="latin-1"))
        ih = args.get("info_hash", "").encode("latin-1").hex()
        with lock:
            log.append((time.time(), ih, args.get("event", "")))
        body = b"d8:intervali%de12:min intervali%de5:peers0:e" % (interval, interval)
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass

srv = ThreadingHTTPServer(("127.0.0.1", 0), T)
url = f"http://127.0.0.1:{srv.server_port}/announce"
threading.Thread(target=srv.serve_forever, daemon=True).start()
fresh = not (work / "state").exists()
if fresh:
    # The library is made with this tracker's URL in it: keep the port for later runs.
    (work / "tracker_port.txt").write_text(str(srv.server_port))
else:
    port = int((work / "tracker_port.txt").read_text())
    srv.shutdown(); srv.server_close()
    srv = ThreadingHTTPServer(("127.0.0.1", port), T)
    url = f"http://127.0.0.1:{port}/announce"
    threading.Thread(target=srv.serve_forever, daemon=True).start()

t_launch = time.time()
p = subprocess.run([exe, str(work), str(count), url, str(secs)], text=True,
                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
print(p.stdout)
with lock:
    rows = list(log)
with open(work / "announces.csv", "w", newline="") as f:
    csv.writer(f).writerows(rows)
# Only the measured start (the last one in the output) counts: from its first announce on.
run = [r for r in rows if r[0] >= t_launch]
starts = [r for r in run if r[2] == "started"]
if starts:
    t0 = starts[0][0]
    # The measured engine is the last start: take announces after the engine-alone pause.
    first = {}
    for t, ih, ev in run:
        if ev == "started":
            first[ih] = t
    ts = sorted(first.values())
    t0 = ts[0]
    print(f"announces this run: {len(run)}, torrents that sent 'started': {len(first)} of {count}")
    for q in (0.5, 0.9, 1.0):
        print(f"  {int(q*100)}% had announced {ts[max(0, int(q*len(ts))-1)] - t0:.1f} s after the first")
    per = {}
    for t, ih, ev in run:
        per.setdefault(ih, []).append(t)
    gaps = sorted(b - a for v in per.values() for a, b in zip(v, v[1:]))
    if gaps:
        print(f"  re-announce gap: min {gaps[0]:.1f} s, median {gaps[len(gaps)//2]:.1f} s (interval {interval} s)")
    tl = [r[0] - t0 for r in run if r[0] >= t0]
    peak = max(sum(1 for x in tl if s <= x < s + 1) for s in range(int(max(tl)) + 1))
    print(f"  busiest second: {peak} announces; steady rate after the first round: "
          f"{sum(1 for x in tl if x > interval) / max(1, max(tl) - interval):.1f}/s")
srv.shutdown()
