#!/bin/bash
# Screenshot of the open View menu in vdesk against a private EDS.
#
#   tools/shot-view-menu.sh OUT.png [dark|light]     BIN defaults to the debug build.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=$(realpath -m "${1:?usage: shot-view-menu.sh OUT.png [dark|light]}")
THEME=${2:-dark}
export VDESK_NAME=${VDESK_NAME:-ctmenu}
export BIN=${BIN:-$(dirname "$HERE")/target/debug/cosmic-ext-contacts}
. "$HERE/gui-lib.sh"
gui_init
vi() { echo "$*" >&9; sleep 0.08; }
click() { vi "move $(($1 - 6)) $2"; vi "move $1 $2"; sleep 0.3; vi down; vi up; sleep 0.7; }

# The About page takes its icon from the installed icon theme.
rig_start --local 10 --dav 5 --ro 2
icons=$RIG/data/icons/hicolor/scalable/apps
mkdir -p "$icons"
cp "$GUI_REPO"/res/*.svg "$icons/"
vd_start 1080x720
d=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1
mkdir -p "$d"
[ "$THEME" = dark ] && printf true > "$d/is_dark" || printf false > "$d/is_dark"
mkfifo "$WORK/vi.in"
python3 -I "$HERE/vinput.py" "$SOCK" 1080 720 < "$WORK/vi.in" > "$WORK/vi.out" 2>&1 &
GUI_PIDS+=($!)
exec 9> "$WORK/vi.in"
sleep 1
LOG=$WORK/app.log
app_start "$LOG" --
wait_state "$LOG" '.' 30 || gdie "the app did not come up"
sleep 1
click "${VIEW_X:-170}" 23
mkdir -p "$(dirname "$OUT")"
shot "$OUT"
if [ -n "${THEN_Y:-}" ]; then # click the entry at this height and take a second picture
    click "${VIEW_X:-170}" "$THEN_Y"
    sleep 0.7
    shot "${OUT%.png}-2.png"
fi
gsay "wrote $OUT"
