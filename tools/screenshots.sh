#!/bin/bash
# Screenshots of every state of the window at three widths, dark and light, in vdesk against a private EDS.
#
#   tools/screenshots.sh OUTDIR [SCENE...]     SCENEs are names from the list below; none means all
#
# Files are OUTDIR/<scene>-<width>-<theme>.png. Only made-up people. Needs a release build.
set -euo pipefail
. "$(dirname "$0")/gui-lib.sh"
gui_init
OUT=${1:?usage: screenshots.sh OUTDIR [SCENE...]}
shift || true
WANT=" $* "
mkdir -p "$OUT"
BOOK=system-address-book

keys() { vdesk key "$@" > /dev/null; sleep 0.3; }
chord() { vdesk sh wtype -M "$1" -k "$2" -m "$1" > /dev/null; sleep 0.3; }
typed() { vdesk type "$1" > /dev/null; sleep 0.5; }
want() { [ "$WANT" = "  " ] || case "$WANT" in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# set_theme dark|light: the app follows the COSMIC theme mode in its (scratch) config.
set_theme() {
    local d=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1
    mkdir -p "$d"
    [ "$1" = dark ] && echo -n true > "$d/is_dark" || echo -n false > "$d/is_dark"
}

# scene NAME STATE_REGEX [app args...] -- then the keys to press are read from the function key_NAME if it exists.
run_scene() {
    local name=$1 re=$2; shift 2
    want "$name" || return 0
    local log=$WORK/scene.log
    app_start "$log" CONTACTS_TEST_MODE=1 --  "$@"
    wait_state "$log" "$re" 30 || { gsay "FAIL: $name never reached /$re/ at $W $THEME"; tail -3 "$log" >&2; kill "$APP_PID" 2> /dev/null; exit 1; }
    sleep 0.8
    if declare -F "key_$name" > /dev/null; then "key_$name"; sleep 0.8; fi
    shot "$OUT/$name-$W-$THEME.png"
    kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null || true
    sleep 0.3
}

# ---- keys for scenes that need them
key_search() { chord ctrl f; typed "ва"; }
key_search_latin() { chord ctrl f; typed "alder"; }
key_no_matches() { chord ctrl f; typed "zzzzqq"; }
key_settings() { chord ctrl comma; }
key_sidebar() { keys F9; }
key_read_only() { keys F6; keys F6; keys Down; keys Down; keys Down; }
key_locked_book() { keys F6; keys F6; keys Down; }
key_group() { keys F6; keys F6; for _ in 1 2 3 4 5 6; do keys Down; done; }
key_copy_focus() { chord shift Tab; }
# The pointer sits over the first field of the card; the copy button shows on hover.
key_card_hover() { vdesk sh swaymsg seat seat0 cursor set "$HOVER_X" "$HOVER_Y" > /dev/null; sleep 0.3; vdesk sh swaymsg seat seat0 cursor set $((HOVER_X + 2)) "$HOVER_Y" > /dev/null; }

main_rig_scenes() {
    run_scene list 'view=rows rows=.* selected=false'
    run_scene card_full 'selected=true' show $BOOK show-full
    run_scene card_ru 'selected=true' show $BOOK show-ru
    run_scene card_ar 'selected=true' show $BOOK show-ar
    run_scene card_zh 'selected=true' show $BOOK show-zh
    run_scene card_list 'selected=true' show $BOOK show-list
    run_scene card_group 'selected=true' show $BOOK show-group
    run_scene card_company 'selected=true' show $BOOK show-company
    run_scene card_nameless 'selected=true' show $BOOK show-nameless
    run_scene copy_focus 'selected=true' show $BOOK show-ru
    case $W in 1080) HOVER_X=800 HOVER_Y=270 ;; 800) HOVER_X=600 HOVER_Y=200 ;; *) HOVER_X=200 HOVER_Y=420 ;; esac
    run_scene card_hover 'selected=true' show $BOOK show-ru
    run_scene search 'view=rows rows=.* selected=false'
    run_scene search_latin 'view=rows rows=.* selected=false'
    run_scene no_matches 'view=rows rows=.* selected=false'
    run_scene settings 'view=rows rows=.* selected=false'
    run_scene sidebar 'view=rows rows=.* selected=false'
    run_scene read_only 'view=rows rows=.* selected=false'
    run_scene locked_book 'view=rows rows=.* selected=false'
    run_scene group 'view=rows rows=.* selected=false'
}

width_theme_loop() { # runs "$@" for each width and theme
    local w
    for w in 1080x720 800x640 400x700; do
        W=${w%%x*}
        vd_start "$w"
        for THEME in dark light; do
            set_theme "$THEME"
            "$@"
        done
        vd_stop
    done
}

rig_start --local 14 --dav 6 --ro 3
"$GUI_REPO/tools/test-eds.sh" ctl "$RIG" exec python3 -I "$GUI_REPO/tools/rig-cards.py" showcase > /dev/null
width_theme_loop main_rig_scenes

# Nothing in any book and no account that needs a sign-in: the empty state.
rig_start --local 0 --dav 0 --ro 0
rm -f "$RIG/config/evolution/sources/rig-locked.source" "$RIG/config/evolution/sources/rig-dav.source" "$RIG/config/evolution/sources/rig-ro.source"
sleep 1.5
empty_scenes() {
    run_scene empty 'view=empty'
}
width_theme_loop empty_scenes

# No EDS at all.
rig_start --no-eds
none_scenes() { run_scene unavailable 'view=unavailable'; }
width_theme_loop none_scenes
gsay "screenshots in $OUT"
