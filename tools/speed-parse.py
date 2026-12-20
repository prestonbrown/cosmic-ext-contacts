#!/usr/bin/python3 -I
"""Reads the timing marks of one speed-gate run and prints the numbers.

  speed-parse.py LOG SPAWN_US [--json]

SPAWN_US is the wall clock (µs since the epoch) just before the app was started. Marks are lines
`P <wall µs> <name> <fields>`; `frame` lines come from the window being drawn.
"""
import json
import re
import sys


def pct(values, p):
    if not values:
        return None
    v = sorted(values)
    return v[min(len(v) - 1, int(round(p / 100.0 * (len(v) - 1))))]


def fields(rest):
    return dict(kv.split("=", 1) for kv in rest.split() if "=" in kv)


def parse(path, spawn):
    marks = []
    for line in open(path, errors="replace"):
        m = re.match(r"P (\d+) (\S+) ?(.*)$", line.rstrip("\n"))
        if m:
            marks.append((int(m.group(1)), m.group(2), m.group(3)))
    out = {}
    frames = [(t, fields(r)) for t, n, r in marks if n == "frame"]
    ready = [t for t, n, r in marks if n == "list-ready"]
    full = [t for t, n, r in marks if n == "list-full"]
    out["first_frame_ms"] = (frames[0][0] - spawn) / 1000 if frames else None
    out["list_ready_ms"] = (ready[0] - spawn) / 1000 if ready else None
    out["list_full_ms"] = (full[0] - spawn) / 1000 if full else None

    def window(name_from, name_to):
        a = [t for t, n, r in marks if n == "phase" and r == name_from]
        b = [t for t, n, r in marks if n == "phase" and r == name_to]
        return (a[0], b[0]) if a and b else None

    for label, a, b in (("steady", "scroll-steady", "scroll-fling"), ("fling", "scroll-fling", "search-run"), ("typing", "type-run", "done")):
        w = window(a, b)
        if not w:
            out[label] = None
            continue
        fr = [(t, int(f["cpu"])) for t, f in frames if w[0] <= t < w[1]]
        work = [(fr[i][1] - fr[i - 1][1]) / 1000 for i in range(1, len(fr))]
        gap = [(fr[i][0] - fr[i - 1][0]) / 1000 for i in range(1, len(fr))]
        out[label] = {
            "frames": len(fr),
            "work_p95_ms": pct(work, 95),
            "work_max_ms": max(work) if work else None,
            "spacing_p95_ms": pct(gap, 95),
            "spacing_max_ms": max(gap) if gap else None,
        }

    def latency(kind):
        lat = []
        for t, n, r in marks:
            if n != kind:
                continue
            seq = int(r.split()[0])
            for ft, f in frames:
                if ft >= t and int(f[kind]) >= seq:
                    lat.append((ft - t) / 1000)
                    break
        return lat

    s = latency("search")
    c = latency("select")
    t = latency("typed")
    out["typed_n"] = len(t)
    out["typed_p95_ms"] = pct(t, 95)
    out["typed_max_ms"] = max(t) if t else None
    out["search_n"] = len(s)
    out["search_p95_ms"] = pct(s, 95)
    out["search_max_ms"] = max(s) if s else None
    out["select_n"] = len(c)
    out["select_p95_ms"] = pct(c, 95)
    out["select_max_ms"] = max(c) if c else None

    idle = {n: (t, fields(r)) for t, n, r in marks if n in ("idle-start", "idle-end")}
    if len(idle) == 2:
        (t0, f0), (t1, f1) = idle["idle-start"], idle["idle-end"]
        out["idle_cpu_percent"] = (int(f1["cpu"]) - int(f0["cpu"])) / (t1 - t0) * 100
        out["idle_seconds"] = (t1 - t0) / 1e6
        out["rss_idle_mb"] = int(f1["rss_kb"]) / 1024
    peak = [r for t, n, r in marks if n == "rss-peak"]
    if peak:
        out["rss_peak_mb"] = int(peak[-1].split()[0]) / 1024
    done = [r for t, n, r in marks if n == "rss"]
    if done:
        out["rss_end_mb"] = int(fields(done[-1])["kb"]) / 1024
    return out


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    res = parse(sys.argv[1], int(sys.argv[2]))
    print(json.dumps(res, indent=1, sort_keys=True))
