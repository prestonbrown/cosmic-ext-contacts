#!/bin/bash
# Speed gate: 5,000 made-up contacts (1,000 with photos) through a private EDS, the real app in vdesk, driven by
# its own script (CONTACTS_PERF) which scrolls, searches and selects on a timer. Fails when a number is over its
# goal from docs/DESIGN.md. Takes about a minute. Needs a release build.
#
#   tools/speed-gate.sh [OUT.json]       SCALE=2 runs the window at scale 2 (2160 x 1440 device pixels)
#
# The load average is printed beside the numbers; a busy machine makes them worse, never better.
set -euo pipefail
. "$(dirname "$0")/gui-lib.sh"
gui_init
OUT=${1:-$WORK/speed.json}

# Goals (DESIGN.md, Performance goals): ms unless noted.
G_FIRST_FRAME=300 G_READY_RUNNING=500 G_READY_COLD=1500 G_SEARCH=25 G_WORK=16.7 G_SPACING=20 G_SELECT=50 G_RSS_MB=150 G_IDLE=0.3

load() { cut -d' ' -f1-3 /proc/loadavg; }
gsay "load before: $(load), $(nproc) cores"
rig_start --local 5000 --photos 1000
# No account that needs a sign-in: EDS retries such a book on a timer, which is not idle time of the window.
rm -f "$RIG/config/evolution/sources/rig-locked.source"
sleep 1.5
SCALE=${SCALE:-1}
vd_start $((1080 * SCALE))x$((720 * SCALE)) "$SCALE"

LOG=$WORK/run.log
SPAWN=$(date +%s%6N)
app_start "$LOG" CONTACTS_PERF=1 CONTACTS_PROBE_EXPECT=5004 ${GATE_ENV:-} --
for _ in $(seq 900); do app_alive || break; sleep 0.1; done
app_alive && { kill "$APP_PID"; gdie "the perf script did not finish in 90 s"; }
gsay "load after: $(load)"
[ -z "${KEEP_LOG:-}" ] || cp "$LOG" "$KEEP_LOG"
python3 -I "$GUI_REPO/tools/speed-parse.py" "$LOG" "$SPAWN" > "$OUT"

# EDS not running: stop it, then start the app, which starts EDS through the bus.
vdesk sh true > /dev/null
"$GUI_REPO/tools/test-eds.sh" ctl "$RIG" eds-stop > /dev/null 2>&1 || true
sleep 1
LOG2=$WORK/cold.log
SPAWN2=$(date +%s%6N)
app_start "$LOG2" CONTACTS_PROBE_EXPECT=5004 --
wait_for "$LOG2" "list-full" 40 || { kill "$APP_PID" 2> /dev/null; gdie "no list with EDS stopped first"; }
kill "$APP_PID"; wait "$APP_PID" 2> /dev/null || true
COLD=$(python3 -I "$GUI_REPO/tools/speed-parse.py" "$LOG2" "$SPAWN2" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)["list_full_ms"])')

python3 -I - "$OUT" "$COLD" <<EOF
import json, sys
r = json.load(open(sys.argv[1]))
cold = float(sys.argv[2])
G = dict(first=$G_FIRST_FRAME, ready=$G_READY_RUNNING, cold=$G_READY_COLD, search=$G_SEARCH, work=$G_WORK,
         spacing=$G_SPACING, select=$G_SELECT, rss=$G_RSS_MB, idle=$G_IDLE)
rows = [
    ("window drawn after start (ms)", r["first_frame_ms"], G["first"]),
    ("full list shown, EDS running (ms)", r["list_full_ms"], G["ready"]),
    ("full list shown, EDS started by the app (ms)", cold, G["cold"]),
    ("search key to redraw p95 (ms)", r["search_p95_ms"], G["search"]),
    ("scroll work per frame p95, steady (ms)", r["steady"]["work_p95_ms"], G["work"]),
    ("scroll work per frame p95, fling (ms)", r["fling"]["work_p95_ms"], G["work"]),
    ("scroll frame spacing p95, steady (ms)", r["steady"]["spacing_p95_ms"], G["spacing"]),
    ("scroll frame spacing p95, fling (ms)", r["fling"]["spacing_p95_ms"], G["spacing"]),
    ("select to card drawn p95 (ms)", r["select_p95_ms"], G["select"]),
    ("typing in the form, key to redraw p95 (ms)", r["typed_p95_ms"], G["search"]),
    ("typing in the form, work per frame p95 (ms)", r["typing"]["work_p95_ms"], G["work"]),
    ("memory, peak (MB)", r["rss_peak_mb"], G["rss"]),
    ("idle CPU (% of one core)", r["idle_cpu_percent"], G["idle"]),
]
bad = 0
for name, v, goal in rows:
    flag = "ok  " if v is not None and v <= goal else "OVER"
    bad += flag == "OVER"
    print("%s %-44s %8s  (goal %s)" % (flag, name, "n/a" if v is None else "%.2f" % v, goal))
print("all books settled (the unreachable one gave up) at %.0f ms" % r["list_ready_ms"])
print("frames: steady %s, fling %s; searches %s, selections %s" % (
    r["steady"]["frames"], r["fling"]["frames"], r["search_n"], r["select_n"]))
sys.exit(1 if bad else 0)
EOF
