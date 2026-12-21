#!/bin/bash
# End to end for the Accounts entries: the real app in vdesk against a private EDS. A stub gnome-online-accounts-gtk
# on PATH records each start; a second run with no such program on PATH checks the dialog. Never the real tool.
#
#   tools/e2e-accounts.sh        BIN defaults to the debug build; SHOT_DIR keeps the screenshots (default target/shots).
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
export VDESK_NAME=${VDESK_NAME:-ctaccts}
export BIN=${BIN:-$(dirname "$HERE")/target/debug/cosmic-ext-contacts}
. "$HERE/gui-lib.sh"
gui_init
SHOT_DIR=${SHOT_DIR:-$GUI_REPO/target/shots}
mkdir -p "$SHOT_DIR"
THEME=${THEME:-dark}

PASS=0
FAILS=0
ok() { PASS=$((PASS + 1)); gsay "ok: $*"; }
bad() { FAILS=$((FAILS + 1)); gsay "FAIL: $*"; }
check() { local d=$1; shift; if "$@"; then ok "$d"; else bad "$d"; fi; }
vi() { echo "$*" >&9; sleep 0.08; }
click() { # X Y [right]
    vi "move $(($1 - 6)) $2"; vi "move $1 $2"; sleep 0.3
    if [ "${3:-}" = right ]; then vi rightclick; else vi down; vi up; fi
    sleep 0.7
}
keys() { vdesk key "$@" > /dev/null; sleep 0.3; }
shotn() { vdesk shot "$SHOT_DIR/$1-$THEME.png" > /dev/null; }
starts() { grep -c '^gnome-online-accounts-gtk' "$WORK/fake.log"; }
state_is() { grep ' state ' "$LOG" | tail -1 | grep -Eq -- "$1"; }

rig_start --local 10 --dav 5 --ro 2
vd_start 1080x720
d=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1
mkdir -p "$d"
[ "$THEME" = dark ] && printf true > "$d/is_dark" || printf false > "$d/is_dark"
mkfifo "$WORK/vi.in"
python3 -I "$HERE/vinput.py" "$SOCK" 1080 720 < "$WORK/vi.in" > "$WORK/vi.out" 2>&1 &
GUI_PIDS+=($!)
exec 9> "$WORK/vi.in"
# Each scene starts the app anew, so no scene depends on what an earlier one left behind.
NOTOOL=$WORK/no-tool
mkdir -p "$NOTOOL"
for f in xdg-open xdg-mime; do cp "$FAKES/$f" "$NOTOOL/$f"; done
fresh() { # [VAR=value...]
    [ -n "${APP_PID:-}" ] && { kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null; }
    LOG=$WORK/app-$RANDOM.log
    app_start "$LOG" "$@" --
    wait_state "$LOG" 'view=rows' 40 || { bad "the list never showed"; exit 1; }
    sleep 1
}

# ---- the tool is present: each entry starts it once
fresh
before=$(starts)
click 90 686
check "the sidebar entry starts the accounts tool" test "$(starts)" = $((before + 1))
check "no dialog while the tool is present" bash -c "! grep ' state ' '$LOG' | tail -1 | grep -q 'accounts_dialog=true'"

# An account added in the tool shows up with no refresh from the app: EDS reports the new source itself.
books_now() { grep ' state ' "$LOG" | tail -1 | grep -o 'books=[0-9]*'; }
fresh
had=$(books_now)
sed 's/^DisplayName=.*/DisplayName=Added later/' "$RIG/config/evolution/sources/rig-dav.source" > "$RIG/config/evolution/sources/added.source"
for _ in $(seq 60); do [ "$(books_now)" != "$had" ] && break; sleep 0.5; done
check "a source added while the app runs appears in the list (was $had, now $(books_now))" test "$(books_now)" = "books=$(( ${had#books=} + 1 ))"
rm -f "$RIG/config/evolution/sources/added.source"

fresh
before=$(starts)
click 82 23
shotn accounts-1-file-menu
click 110 163
check "the File menu entry starts the accounts tool" test "$(starts)" = $((before + 1))
sleep 1
check "the app is still running after a File menu entry" app_alive

fresh
before=$(starts)
click 80 223 right
shotn accounts-2-book-menu
click 130 242
check "the address book menu entry starts the accounts tool" test "$(starts)" = $((before + 1))
sleep 1
check "the app is still running after an address book menu entry" app_alive

# ---- the tool is missing: a dialog with the install command, nothing started
fresh PATH="$NOTOOL:/nonexistent"
before=$(starts)
click 90 686
sleep 0.5
check "a missing tool shows the dialog" state_is 'accounts_dialog=true'
check "nothing was started" test "$(starts)" = "$before"
shotn accounts-3-missing
click 768 437
check "Copy puts the install command on the clipboard" test "$(WAYLAND_DISPLAY=$SOCK wl-paste --no-newline 2> /dev/null)" = "sudo apt install gnome-online-accounts-gtk"
check "the dialog stays after Copy" state_is 'accounts_dialog=true'
click 694 437
check "Close dismisses the dialog" state_is 'accounts_dialog=false'

fresh PATH="$NOTOOL:/nonexistent"
click 82 23
click 110 163
check "the File menu entry shows the dialog too" state_is 'accounts_dialog=true'

# Quit in the File menu still ends the app.
fresh
click 82 23
click 92 236
for _ in $(seq 50); do app_alive || break; sleep 0.1; done
check "File, Quit ends the app" bash -c "! kill -0 $APP_PID 2> /dev/null"

[ "$FAILS" = 0 ] && gsay "all $PASS checks passed" || { gsay "$FAILS failed, $PASS passed"; exit 1; }
