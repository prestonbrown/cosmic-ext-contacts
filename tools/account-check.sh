#!/bin/bash
# A signed-out account in the window, against a private EDS and a fake Online Accounts, in vdesk. The account is
# signed out and in again while the window runs.
#
#   tools/account-check.sh [SHOTDIR]    needs `cargo build --release`, python3-gi and tools/vinput.py's needs
#
# Coordinates are for a 1100x720 window.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/gui-lib.sh"
SHOTS=${1:-}
[ -z "$SHOTS" ] || { mkdir -p "$SHOTS"; SHOTS=$(cd "$SHOTS" && pwd); }
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
gui_init

PASS=0
check() { # NAME COMMAND...
    local name=$1; shift
    if "$@"; then PASS=$((PASS + 1)); gsay "ok   $name"; else gsay "FAIL $name"; tail -30 "$WORK/app.log" >&2; exit 1; fi
}
logged_n() { local i; for i in $(seq 300); do [ "$(grep -c -- "$1" "$WORK/app.log")" -ge "$2" ] && return 0; sleep 0.1; done; return 1; }
opened() { sleep 0.5; [ "$(grep -c '^gnome-online-accounts-gtk' "$WORK/fake.log")" -eq "$1" ]; }
vin() { local c; for c in "$@"; do echo "$c" >&9; sleep 0.08; done; }
click() { vin "move $(($1 - 6)) $2" "move $1 $2"; sleep 0.3; vin down up; sleep 0.8; }
attention() { "$GUI_REPO/tools/test-eds.sh" ctl "$RIG" attention "$1" > /dev/null; }
shotas() { [ -z "$SHOTS" ] || shot "$SHOTS/$1.png"; }
stop_app() { [ -z "${APP_PID:-}" ] || { kill "$APP_PID" 2> /dev/null || true; wait "$APP_PID" 2> /dev/null || true; }; }

vd_start 1100x720
mkfifo "$WORK/vi.in"
python3 -I "$HERE/vinput.py" "$SOCK" 1100 720 < "$WORK/vi.in" > "$WORK/vi.out" 2>&1 &
GUI_PIDS+=($!)
exec 9> "$WORK/vi.in"
for theme in dark light; do
    stop_app
    rig_start --account
    mode=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1
    mkdir -p "$mode"
    [ "$theme" = dark ] && printf true > "$mode/is_dark" || printf false > "$mode/is_dark"
    : > "$WORK/app.log"
    : > "$WORK/fake.log"
    app_start "$WORK/app.log" --
    check "the window loads its contacts ($theme)" wait_for "$WORK/app.log" "list ready" 30
    check "the account works ($theme)" logged_n "accounts: 1, 0 not working" 1
    sleep 1.5
    shotas "account-fine-$theme"
    attention true
    check "the sign-out is noticed while running ($theme)" logged_n "accounts: 1, 1 not working" 1
    sleep 1.5
    shotas "account-signed-out-$theme"
    click ${SIGNIN_X:-340} ${SIGNIN_Y:-132}
    check "Sign in… on the bar opens Online Accounts ($theme)" opened 1
    # The first contact of a signed-out account, and its edit form.
    click ${BOOK_X:-90} ${BOOK_Y:-272}
    click ${ROW_X:-380} ${ROW_Y:-228}
    vdesk sh wtype -M ctrl -k e -m ctrl > /dev/null; sleep 1.2
    shotas "account-edit-$theme"
    vdesk key Escape > /dev/null; sleep 1.0
    click ${CLOSE_X:-430} ${SIGNIN_Y:-132}
    shotas "account-bar-closed-$theme"
    click ${LINK_X:-74} ${LINK_Y:-264}
    check "with the bar closed, Sign in… under the account's book opens Online Accounts ($theme)" opened 2
    attention false
    check "signing in again is noticed ($theme)" logged_n "an account works again" 1
    sleep 2
    shotas "account-back-$theme"
    check "the window stays up ($theme)" app_alive
done
stop_app
gsay "$PASS checks passed"
