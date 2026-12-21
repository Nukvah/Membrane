#!/usr/bin/env python3
"""The engine gate: has an engine change made any bench scenario better or worse?

    python3 tools/swarmbench/gate.py --save [--repeat 2]       # record main as the baseline
    python3 tools/swarmbench/gate.py [--membrane-target DIR]   # check a build against it
    python3 tools/swarmbench/gate.py --ram                     # also baseline.py's load test

Runs Membrane alone through every scenario (bench.py's), seeds 1-3, and compares every metric
the bench records for a scenario (METRICS: finish, 90 %, rare pieces, first block, first piece,
first copy out, time to ratio 1.2...) and peak memory with docs/engine/baseline.json.

Noise: the baseline runs every seed --repeat times (default 2). Each metric's noise band is the
widest spread between repeats of one seed, at least a floor that depends on the kind of metric:
2 % and 0.3 s for whole-download times, 10 % and 0.05 s for start-up times (a tenth of a second
or so, where 2 % is less than the rounding), and none for counts, where any drop is real. A
change only counts past that band: "better" or "worse"; inside it, "same". Memory counts as
worse past +10 %.

With some 45 checks a run, a few would come out worse on noise alone. So a scenario that came
out worse runs again (--confirm times, default 1), and fails only if the same metric is worse
again. A run the engine's self-checks caught fails at once.

Prints one line per scenario and exits 1 if anything got worse, so it can gate a pull request.
The baseline is a file in the repository: an engine PR that moves a scenario on purpose runs
--save on its branch, so the new numbers go in with the change.
"""

import argparse
import copy
import json
import statistics
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402

ROOT = bench.ROOT
BASELINE = ROOT / "docs/engine/baseline.json"
SCENARIOS = ("rare,mixed,slowtail,tft,start,startin,rough,many,seeder,real-seeds,real-tft,drops,"
             "dht-cold,dht-warm,dht-lossy,utp-clean,utp-loss,utp-seed,seed12,webseed,v2-mixed,hybrid-mixed,v2-start")
# The smallest band, whatever the measured spread, by kind of metric: (percent, seconds).
FLOORS = {"time": (2.0, 0.3), "start": (10.0, 0.05), "count": (0.0, 0.0), "load": (10.0, 5.0)}
RAM_SLACK = 1.10

# What the gate checks in each scenario, the main time first. `start` and `startin` count their
# start-up from the client's launch, which is what a person waits for; the others from the
# first handshake, with less noise from the process starting. `seeder` downloads nothing.
DOWNLOAD = ["finish_s", "t90_s", "first_block_s", "first_piece_s"]
METRICS = {
    "rare": DOWNLOAD + ["rare_done_s", "rare_before_gone"],
    "start": ["finish_s", "t90_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch"],
    "startin": ["finish_s", "t90_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch"],
    "v2-start": ["finish_s", "t90_s", "metadata_s_launch", "first_block_s_launch", "first_piece_s_launch"],
    "many": ["finish_s", "t50_s", "first_block_s"],
    "seeder": ["copy_s", "peers_all_done_s"],
    # Finding the peers on the made-up DHT, from the launch, and how many queries it took.
    **{s: ["finish_s", "dht_peers_s_launch", "metadata_s_launch", "first_piece_s_launch", "dht_queries"]
       for s in ("dht-cold", "dht-warm", "dht-lossy")},
    # uTP: the download, and for seeding how long the client's own packets queued on its line.
    "utp-seed": ["copy_s", "peers_all_done_s", "utp_up_queue_p95_ms"],
    # Seeding back behind CGNAT: the time to ratio 1.2 and to 1.0, and the client's own download.
    "seed12": ["ratio_s", "ratio_1_s", "finish_s"],
}
# Higher is better for these; every other metric is a time, or a load (lower is better too).
COUNTS = {"rare_before_gone"}
LOADS = {"dht_queries", "utp_up_queue_p95_ms"}
SHORT = {"finish_s": "finish", "copy_s": "copy", "t90_s": "t90", "t50_s": "t50", "first_block_s": "1st block",
         "first_piece_s": "1st piece", "metadata_s_launch": "metadata", "first_block_s_launch": "1st block",
         "first_piece_s_launch": "1st piece", "rare_done_s": "rare done", "rare_before_gone": "rare<gone",
         "peers_all_done_s": "peers done", "dht_peers_s_launch": "DHT peers", "dht_queries": "DHT queries",
         "utp_up_queue_p95_ms": "up queue p95", "ratio_s": "ratio 1.2", "ratio_1_s": "ratio 1.0"}


def metrics(scenario):
    return METRICS.get(scenario, DOWNLOAD)


def kind(metric):
    if metric in COUNTS:
        return "count"
    if metric in LOADS:
        return "load"
    return "start" if metric.startswith(("first_", "metadata_", "handshake", "dht_peers")) else "time"


def main_time(r):
    return r.get(metrics(r["scenario"])[0])


def run(scenarios, seeds, repeat, a):
    """{scenario: {seed: [results]}}, clients' turns as bench.py takes them."""
    out = {s: {seed: [] for seed in seeds} for s in scenarios}
    for rep in range(repeat):
        for scenario in scenarios:
            for seed in seeds:
                t = time.time()
                try:
                    r = bench.run_once(bench.Membrane, scenario, seed, a.out / f"rep{rep}", a)
                except Exception as e:  # a failed run counts as not finished
                    print(f"{scenario:9} seed {seed} run {rep + 1}: failed: {e!r}", flush=True)
                    r = {"scenario": scenario, "seed": seed, "finish_s": None, "copy_s": None,
                         "peak_pss_mib": None, "gap_pct": None}
                out[scenario][seed].append(r)
                print(f"{scenario:9} seed {seed} run {rep + 1}: {main_time(r)} s, gap {r.get('gap_pct')} %, "
                      f"pss {r.get('peak_pss_mib')} MiB ({time.time() - t:.0f} s)", flush=True)
    return out


def summarize_metric(metric, by_seed):
    """One metric over the seeds: per-seed medians, the median of those and its noise band.
    A seed where any run lacks the metric (never finished, never got every rare piece) makes
    the whole value None: a hang is no slower time to average out."""
    per_seed, spreads = {}, []
    for seed, rs in by_seed.items():
        vals = [r.get(metric) for r in rs]
        if not vals or any(v is None for v in vals):
            per_seed[str(seed)] = None
            continue
        per_seed[str(seed)] = round(statistics.median(vals), 2)
        spreads.append(max(vals) - min(vals))
    done = [v for v in per_seed.values() if v is not None]
    value = round(statistics.median(done), 2) if done and len(done) == len(per_seed) else None
    band = None
    if value is not None:
        pct, floor = FLOORS[kind(metric)]
        band = round(max(max(spreads, default=0.0), abs(value) * pct / 100, floor), 2)
    return {"value": value, "per_seed": per_seed, "band": band}


def summarize(scenario, by_seed):
    """Every metric of the scenario, its main time (as before, for older readers) and memory."""
    pss, gaps = [], []
    best = None
    checks, first_check = 0, None
    for rs in by_seed.values():
        for r in rs:
            checks += r.get("self_checks") or 0
            first_check = first_check or r.get("self_check_first")
            if r.get("peak_pss_mib") is not None:
                pss.append(r["peak_pss_mib"])
            if r.get("gap_pct") is not None:
                gaps.append(r["gap_pct"])
            best = best or r.get("best_possible_s")
    ms = {m: summarize_metric(m, by_seed) for m in metrics(scenario)}
    main = ms[metrics(scenario)[0]]
    return {
        "time_s": main["value"],
        "per_seed_s": main["per_seed"],
        "band_s": main["band"],
        "metrics": ms,
        "gap_pct": round(statistics.median(gaps), 1) if gaps else None,
        "best_possible_s": best,
        "peak_pss_mib": round(max(pss), 1) if pss else None,
        "self_checks": checks,
        "self_check_first": first_check,
    }


def ram_load(minutes):
    """baseline.py's load test: peak PSS in MB under ~220 peers, capped down and up."""
    out = Path("/tmp/membrane-gate-ram.json")
    subprocess.run([sys.executable, str(ROOT / "tools/interop/baseline.py"), "--load-minutes", str(minutes),
                    "--json", str(out)], cwd=ROOT, check=True)
    data = json.loads(out.read_text())
    return data["load"]["peak_pss_mb"]


def base_metrics(scenario, base):
    """The baseline's metrics; one saved before the gate checked every metric has only its main
    time, and the rest come out "new"."""
    if "metrics" in base:
        return base["metrics"]
    main = metrics(scenario)[0]
    return {main: {"value": base.get("time_s"), "band": base.get("band_s")}} if base.get("time_s") is not None else {}


def compare_metric(metric, base, now):
    """better / worse / same / new for one metric, and a note."""
    name = SHORT.get(metric, metric)
    b, n = (base or {}).get("value"), now.get("value")
    if b is None:
        return ("new", f"{name} {n}") if n is not None else ("skip", "")
    if n is None:
        return "worse", f"{name} {b} -> none"
    diff = n - b
    band = base.get("band") or 0.0
    lower_better = kind(metric) != "count"
    if abs(diff) <= band:
        verdict = "same"
    else:
        verdict = "better" if (diff < 0) == lower_better else "worse"
    if kind(metric) in ("count", "load"):
        return verdict, f"{name} {b:g} -> {n:g}"
    return verdict, f"{name} {b} -> {n} ({diff:+.2f}, band {band})"


def compare(scenario, base, now):
    """The scenario's verdict, a note, and the metrics that came out worse. The main time is
    always in the note; other metrics only when they moved."""
    if now["time_s"] is None:
        return "worse", f"{SHORT.get(metrics(scenario)[0])}: did not finish", {metrics(scenario)[0]}
    if now.get("self_checks"):
        # The engine caught itself in a state that should never last; finishing anyway was luck.
        return "worse", f"{now['self_checks']} self-check errors, first: {now['self_check_first']}", {"self-check"}
    if base.get("time_s") is None:
        return "new", "", set()
    old = base_metrics(scenario, base)
    verdicts, notes, worse = [], [], set()
    for i, m in enumerate(metrics(scenario)):
        v, note = compare_metric(m, old.get(m), now["metrics"][m])
        if v == "skip":
            continue
        verdicts.append(v)
        if v == "worse":
            worse.add(m)
        if i == 0 or v != "same":
            notes.append(note if v in ("same", "new") else f"{note} {v}")
    if base.get("peak_pss_mib") and now.get("peak_pss_mib") and now["peak_pss_mib"] > base["peak_pss_mib"] * RAM_SLACK:
        worse.add("memory")
        notes.append(f"memory {base['peak_pss_mib']} -> {now['peak_pss_mib']} MiB")
    verdict = "worse" if worse else "better" if "better" in verdicts else "same"
    return verdict, "; ".join(notes), worse


def settle(scenario, base, now, rerun, times):
    """compare(), with the noise check: a scenario that came out worse runs again (rerun(n)
    returns a new summary), up to `times` times, and stays worse only if the same metric is worse
    every time. A self-check is never noise."""
    verdict, note, bad = compare(scenario, base, now)
    for tries in range(1, times + 1):
        if verdict != "worse" or "self-check" in bad:
            break
        _, note2, bad2 = compare(scenario, base, rerun(tries))
        if "self-check" in bad2:
            return "worse", note2
        bad &= bad2
        if not bad:
            return "same", f"{note2}; worse once, not again (noise)"
        note = f"{note2}; worse again: {', '.join(SHORT.get(m, m) for m in sorted(bad))}"
    return verdict, note


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--save", action="store_true", help="record this build as the baseline")
    ap.add_argument("--repeat", type=int, default=None, help="runs per seed (default 2 with --save, else 1)")
    ap.add_argument("--scenarios", default=SCENARIOS)
    ap.add_argument("--seeds", default="1,2,3")
    ap.add_argument("--confirm", type=int, default=1,
                    help="re-runs of a scenario that came out worse before it fails (default 1; 0: none)")
    ap.add_argument("--ram", action="store_true", help="also run baseline.py's load test (adds --ram-minutes)")
    ap.add_argument("--ram-minutes", type=int, default=3)
    ap.add_argument("--out", type=Path, default=Path("/tmp/swarmbench-gate"))
    ap.add_argument("--work", default=None)
    ap.add_argument("--membrane-target", help="CARGO_TARGET_DIR of the build to check (default: this repo's)")
    ap.add_argument("--membrane-label", default="membrane")
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    repeat = a.repeat or (2 if a.save else 1)

    subprocess.run(["cargo", "build", "--release", "-q", "-p", "swarmbench"], cwd=ROOT, check=True)
    if not a.membrane_target:
        subprocess.run(["cargo", "build", "--release", "-q", "-p", "membrane-core", "--example", "interop_peer"],
                       cwd=ROOT, check=True)
    a.out.mkdir(parents=True, exist_ok=True)
    scenarios = a.scenarios.split(",")
    seeds = [int(s) for s in a.seeds.split(",")]
    results = run(scenarios, seeds, repeat, a)
    now = {s: summarize(s, results[s]) for s in scenarios}
    ram = ram_load(a.ram_minutes) if a.ram else None

    if a.save:
        old = json.loads(BASELINE.read_text()) if BASELINE.exists() else {}
        commit = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True,
                                text=True).stdout.strip()
        data = {
            "about": "Membrane alone, swarmbench scenarios, written by tools/swarmbench/gate.py --save",
            "commit": commit,
            "date": time.strftime("%Y-%m-%d"),
            "seeds": seeds,
            "repeat": repeat,
            "scenarios": {**old.get("scenarios", {}), **now},
            "load_peak_pss_mb": ram if ram is not None else old.get("load_peak_pss_mb"),
        }
        BASELINE.write_text(json.dumps(data, indent=1) + "\n")
        print(f"\nsaved {BASELINE.relative_to(ROOT)}")
        for s in scenarios:
            n = now[s]
            rest = ", ".join(f"{SHORT.get(m, m)} {v['value']} (band {v['band']})"
                             for m, v in list(n["metrics"].items())[1:])
            print(f"{s:9} {n['time_s']} s  band {n['band_s']}  gap {n['gap_pct']} %  pss {n['peak_pss_mib']} MiB  {rest}")
        return 0

    base = json.loads(BASELINE.read_text())
    worse = False
    print(f"\nagainst {base['commit']} ({base['date']})")
    for s in scenarios:
        b = base["scenarios"].get(s, {})

        def rerun(tries, s=s):
            print(f"{s:9} came out worse; running it again to confirm", flush=True)
            again_a = copy.copy(a)
            again_a.out = a.out / f"confirm{tries}"
            return summarize(s, run([s], seeds, repeat, again_a)[s])

        verdict, note = settle(s, b, now[s], rerun, a.confirm)
        worse |= verdict == "worse"
        print(f"{s:9} {verdict:6} {note}  gap {now[s]['gap_pct']} %")
    if ram is not None:
        b = base.get("load_peak_pss_mb")
        bad = ram >= 90 or (b and ram > b * RAM_SLACK)
        worse |= bool(bad)
        print(f"{'load RAM':9} {'worse' if bad else 'same':6} {b} -> {ram} MB (budget 90 MB)")
    return 1 if worse else 0


if __name__ == "__main__":
    sys.exit(main())
