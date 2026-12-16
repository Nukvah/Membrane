#!/usr/bin/env python3
"""Measure a prototype's memory: idle, then while its list scrolls.

Usage: measure.py LABEL BINARY [ENV=VALUE ...]
Linux only (reads /proc). Needs a display (run under xvfb-run or a desktop session).
"""
import os, subprocess, sys, time

def mem(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in ("VmRSS", "VmHWM"):
                out[k] = int(v.split()[0])
    with open(f"/proc/{pid}/smaps_rollup") as f:
        for line in f:
            k, _, v = line.partition(":")
            if k in ("Pss", "Private_Clean", "Private_Dirty", "Anonymous"):
                out[k] = int(v.split()[0])
    out["Private"] = out["Private_Clean"] + out["Private_Dirty"]
    return out

def cpu(pid):
    with open(f"/proc/{pid}/stat") as f:
        parts = f.read().rsplit(")", 1)[1].split()
    return (int(parts[11]) + int(parts[12])) / os.sysconf("SC_CLK_TCK")

def run(binary, extra_env, seconds, settle):
    env = dict(os.environ, **extra_env)
    env.pop("WAYLAND_DISPLAY", None)
    p = subprocess.Popen([binary], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(settle)
    samples, c0 = [], cpu(p.pid)
    for _ in range(seconds):
        samples.append(mem(p.pid))
        time.sleep(1)
    used = cpu(p.pid) - c0
    hwm = mem(p.pid)["VmHWM"]
    p.terminate(); p.wait()
    return samples, used / seconds, hwm

def mb(kb):
    return f"{kb / 1024:.1f}"

label, binary = sys.argv[1], sys.argv[2]
extra = dict(a.split("=", 1) for a in sys.argv[3:])
idle, idle_cpu, _ = run(binary, extra, 5, 6)
scroll, scroll_cpu, hwm = run(binary, dict(extra, MEMBRANE_PROTO_SCROLL="1"), 20, 3)
last = idle[-1]
print(f"{label}: idle RSS {mb(last['VmRSS'])} MB, private {mb(last['Private'])} MB, anon {mb(last['Anonymous'])} MB, PSS {mb(last['Pss'])} MB, cpu {idle_cpu:.0%}")
print(f"{label}: scrolling RSS avg {mb(sum(s['VmRSS'] for s in scroll) / len(scroll))} MB, max {mb(max(s['VmRSS'] for s in scroll))} MB, "
      f"private max {mb(max(s['Private'] for s in scroll))} MB, peak (HWM) {mb(hwm)} MB, cpu {scroll_cpu:.0%}")
