#!/usr/bin/env python3
"""The engine gate: has an engine change made any bench scenario better or worse?

    python3 tools/swarmbench/gate.py --save [--repeat 2]       # record main as the baseline
    python3 tools/swarmbench/gate.py [--membrane-target DIR]   # check a build against it
    python3 tools/swarmbench/gate.py --ram                     # also baseline.py's load test

Runs Membrane alone through every scenario (bench.py's), seeds 1-3, and compares each
scenario's main time (finish; first full copy for `seeder`) and peak memory with
docs/engine/baseline.json.

Noise: the baseline runs every seed --repeat times (default 2). A scenario's noise band is the
widest spread between repeats of one seed, at least 2 % of its time and 0.3 s. A change only
counts past that band: "better" or "worse"; inside it, "same". Memory counts as worse past
+10 %.

Prints one line per scenario and exits 1 if anything got worse, so it can gate a pull request.
The baseline is a file in the repository: an engine PR that moves a scenario on purpose runs
--save on its branch, so the new numbers go in with the change.
"""

import argparse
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
SCENARIOS = "rare,mixed,slowtail,tft,start,startin,rough,many,seeder,real-seeds,real-tft,drops"
# The smallest band, whatever the measured spread: 2 % of the time, and 0.3 s.
MIN_BAND_PCT = 2.0
MIN_BAND_S = 0.3
RAM_SLACK = 1.10


def main_time(r):
    return r.get("copy_s") if r["scenario"] == "seeder" else r.get("finish_s")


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


def summarize(scenario, by_seed):
    """Per-seed medians, the scenario's median of those, its band and memory."""
    per_seed, spreads, pss, gaps = {}, [], [], []
    best = None
    checks, first_check = 0, None
    for seed, rs in by_seed.items():
        for r in rs:
            checks += r.get("self_checks") or 0
            first_check = first_check or r.get("self_check_first")
        times = [main_time(r) for r in rs]
        if any(t is None for t in times):
            per_seed[str(seed)] = None
            continue
        per_seed[str(seed)] = round(statistics.median(times), 2)
        spreads.append(max(times) - min(times))
        pss += [r["peak_pss_mib"] for r in rs if r.get("peak_pss_mib") is not None]
        gaps += [r["gap_pct"] for r in rs if r.get("gap_pct") is not None]
        best = best or rs[0].get("best_possible_s")
    done = [t for t in per_seed.values() if t is not None]
    # One run that never finished fails the scenario: a hang is no slower time to average out.
    median = round(statistics.median(done), 2) if done and len(done) == len(per_seed) else None
    band = None
    if median is not None:
        band = round(max(max(spreads, default=0.0), median * MIN_BAND_PCT / 100, MIN_BAND_S), 2)
    return {
        "time_s": median,
        "per_seed_s": per_seed,
        "band_s": band,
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


def compare(base, now):
    """better / worse / same for the time, and whether memory grew past the slack."""
    if now["time_s"] is None:
        return "worse", "did not finish"
    if now.get("self_checks"):
        # The engine caught itself in a state that should never last; finishing anyway was luck.
        return "worse", f"{now['self_checks']} self-check errors, first: {now['self_check_first']}"
    if base.get("time_s") is None:
        return "new", ""
    diff = now["time_s"] - base["time_s"]
    band = base["band_s"]
    verdict = "better" if diff < -band else "worse" if diff > band else "same"
    note = f"{base['time_s']} -> {now['time_s']} s ({diff:+.2f}, band {band})"
    if base.get("peak_pss_mib") and now.get("peak_pss_mib") and now["peak_pss_mib"] > base["peak_pss_mib"] * RAM_SLACK:
        verdict = "worse"
        note += f"; memory {base['peak_pss_mib']} -> {now['peak_pss_mib']} MiB"
    return verdict, note


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--save", action="store_true", help="record this build as the baseline")
    ap.add_argument("--repeat", type=int, default=None, help="runs per seed (default 2 with --save, else 1)")
    ap.add_argument("--scenarios", default=SCENARIOS)
    ap.add_argument("--seeds", default="1,2,3")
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
            print(f"{s:9} {n['time_s']} s  band {n['band_s']}  gap {n['gap_pct']} %  pss {n['peak_pss_mib']} MiB")
        return 0

    base = json.loads(BASELINE.read_text())
    worse = False
    print(f"\nagainst {base['commit']} ({base['date']})")
    for s in scenarios:
        verdict, note = compare(base["scenarios"].get(s, {}), now[s])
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
