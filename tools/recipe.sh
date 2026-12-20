#!/bin/bash
# Runs a list of steps against the app in vdesk and a private EDS, for looking at states.
#
#   tools/recipe.sh WIDTHxHEIGHT [SCALE] < steps
#
# Steps, one per line: `start ARGS...` (the app, after --), `key NAMES`, `chord MOD KEY`, `type TEXT`, `sleep SECS`,
# `shot NAME` (to SHOT_DIR, default target/shots), `tab N`, `shifttab N`, `theme dark|light`, `kill`.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
export VDESK_NAME=${VDESK_NAME:-ctform}
export BIN=${BIN:-$(dirname "$HERE")/target/debug/cosmic-ext-contacts}
. "$HERE/gui-lib.sh"
gui_init
SHOT_DIR=${SHOT_DIR:-$GUI_REPO/target/shots}
mkdir -p "$SHOT_DIR"
rig_start --local 20 --dav 12 --ro 3 --photos 3
vd_start "${1:-1080x720}" "${2:-}"
THEME=dark
while read -r cmd rest; do
    case "$cmd" in
        start) LOG=$WORK/app-$RANDOM.log; app_start "$LOG" CONTACTS_TEST_PICTURE="${PIC:-}" -- $rest; wait_state "$LOG" 'view=' 40 || gdie "no list"; sleep 1 ;;
        key) vdesk key $rest > /dev/null; sleep 0.35 ;;
        chord) set -- $rest; vdesk sh wtype -M "$1" -k "$2" -m "$1" > /dev/null; sleep 0.4 ;;
        type) vdesk type "$rest" > /dev/null; sleep 0.4 ;;
        tab) for _ in $(seq "$rest"); do vdesk key Tab > /dev/null; sleep 0.25; done ;;
        shifttab) for _ in $(seq "$rest"); do vdesk sh wtype -M shift -k Tab -m shift > /dev/null; sleep 0.25; done ;;
        sleep) sleep "$rest" ;;
        shot) sleep 0.5; shot "$SHOT_DIR/$rest.png" ;;
        theme) d=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1; mkdir -p "$d"; [ "$rest" = dark ] && echo -n true > "$d/is_dark" || echo -n false > "$d/is_dark" ;;
        rich) # a card with an address, a link, a birthday, a date and a related person
            (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py modify system-address-book "$rest" "END:VCARD" $'ADR;TYPE=HOME:;;1 Main Street;Springfield;IL;62701;USA\r\nURL;TYPE=WORK:https://example.test\r\nBDAY:1980-04-02\r\nX-ABDATE;TYPE=PREF:2010-06-05\r\nX-ABLabel:Moved\r\nTITLE:Engineer\r\nNICKNAME:Dee\r\nEND:VCARD') > /dev/null 2>&1; sleep 1 ;;
        kill) kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null || true ;;
        '#'*|'') ;;
        *) gdie "unknown step $cmd" ;;
    esac
done
