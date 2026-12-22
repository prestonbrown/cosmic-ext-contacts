#!/bin/bash
# Screenshots of every state of the window at three widths, dark and light, in vdesk against a private EDS.
#
#   tools/screenshots.sh OUTDIR [SCENE...]     SCENEs are names from the list below; none means all
#
# Files are OUTDIR/<scene>-<width>-<theme>.png. Only made-up people. Needs a release build.
# Each width and theme runs on its own virtual desktop and private EDS at the same time (WIDTHS and THEMES narrow it).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ALL_WIDTHS="1080x720 800x640 400x700"
ALL_THEMES="dark light"

if [ -z "${SHOT_CHILD:-}" ]; then
    # The parent starts one child per width and theme and waits for them.
    OUT=${1:?usage: screenshots.sh OUTDIR [SCENE...]}
    OUT=$(cd "$(mkdir -p "$OUT" && echo "$OUT")" && pwd)
    shift || true
    pids=()
    for w in ${WIDTHS:-$ALL_WIDTHS}; do
        for t in ${THEMES:-$ALL_THEMES}; do
            SHOT_CHILD=1 WIDTHS=$w THEMES=$t VDESK_NAME=${VDESK_NAME:-contacts}-${w%%x*}-$t "$0" "$OUT" "$@" &
            pids+=($!)
        done
    done
    fail=0
    for p in "${pids[@]}"; do wait "$p" || fail=1; done
    [ "$fail" = 0 ] && echo "screenshots in $OUT" >&2
    exit "$fail"
fi

. "$HERE/gui-lib.sh"
gui_init
OUT=$1
shift || true
WANT=" $* "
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
    app_start "$log" CONTACTS_TEST_IMPORT="$WORK/friends.vcf" --  "$@"
    wait_state "$log" "$re" 30 || { gsay "FAIL: $name never reached /$re/ at $W $THEME"; tail -3 "$log" >&2; kill "$APP_PID" 2> /dev/null; exit 1; }
    sleep 0.5
    if declare -F "key_$name" > /dev/null; then "key_$name"; sleep 0.5; fi
    shot "$OUT/$name-$W-$THEME.png"
    kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null || true
    sleep 0.2
}

# ---- keys for scenes that need them
key_search() { chord ctrl f; typed "ва"; }
key_search_latin() { chord ctrl f; typed "alder"; }
key_no_matches() { chord ctrl f; typed "zzzzqq"; }
key_settings() { chord ctrl comma; }
key_edit() { chord ctrl e; sleep 0.5; }
key_import() { vdesk sh wtype -M ctrl -M shift -k i -m shift -m ctrl > /dev/null; sleep 1; }
key_shortcuts() { chord ctrl question; }
key_sidebar() { keys F9; }
key_read_only() { keys F6; keys F6; keys Down; keys Down; }
key_locked_book() { keys F6; keys F6; keys Down; }
key_group() { keys F6; keys F6; for _ in 1 2 3 4 5 6; do keys Down; done; }
key_copy_focus() { chord shift Tab; }
# The pointer sits over the first field of the card; the copy button shows on hover.
# Shift+Tab from the top of a long card lands on its last control, far below the first screen.
key_focus_scroll() { chord shift Tab; sleep 0.5; }
key_card_hover() { vdesk sh swaymsg seat seat0 cursor set "$HOVER_X" "$HOVER_Y" > /dev/null; sleep 0.3; vdesk sh swaymsg seat seat0 cursor set $((HOVER_X + 2)) "$HOVER_Y" > /dev/null; }

# The card pane is the active one with the keyboard: a page down, then the End key.
key_card_page() { [ "$W" = 400 ] || keys F6; keys Next; }
key_card_end() { [ "$W" = 400 ] || keys F6; keys End; }
# Arrow keys on the list mark the list; F6 twice on a wide window marks the sidebar.
key_focus_list() { keys Down; }
key_focus_sidebar() { if [ "$W" = 1080 ]; then keys F6; keys F6; else keys F9; fi; keys Down; }
# The first book by name is the one that cannot open.
key_book_failed() { if [ "$W" = 1080 ]; then keys F6; keys F6; else keys F9; fi; keys Down; }

main_rig_scenes() {
    run_scene list 'selected=true' show $BOOK show-p00
    run_scene list_none 'view=rows rows=.* selected=false'
    run_scene readme 'selected=true' show $BOOK show-p04
    run_scene card 'selected=true' show $BOOK show-p02
    run_scene edit 'selected=true' show $BOOK show-p04
    printf '%s\r\n' BEGIN:VCARD VERSION:3.0 'FN:Ottilie Vantongeren' END:VCARD \
        BEGIN:VCARD VERSION:3.0 UID:show-p04 'FN:Already Here' END:VCARD \
        BEGIN:VCARD VERSION:3.0 'FN:Casimir Holloway' END:VCARD > "$WORK/friends.vcf"
    run_scene import 'view=rows rows=.* selected=false'
    run_scene card_portrait 'selected=true' show $BOOK show-p00
    run_scene card_full 'selected=true' show $BOOK show-full
    run_scene card_ru 'selected=true' show $BOOK show-ru
    run_scene card_ar 'selected=true' show $BOOK show-ar
    run_scene card_zh 'selected=true' show $BOOK show-zh
    run_scene card_list 'selected=true' show $BOOK show-list
    run_scene card_group 'selected=true' show $BOOK show-group
    run_scene card_company 'selected=true' show $BOOK show-company
    run_scene card_nameless 'selected=true' show $BOOK show-nameless
    run_scene focus_scroll 'selected=true' show $BOOK show-full
    run_scene card_page 'selected=true' show $BOOK show-full
    run_scene card_end 'selected=true' show $BOOK show-full
    run_scene show_missing 'selected=false gone=true' show $BOOK no-such-contact
    run_scene focus_list 'view=rows rows=.* selected=false'
    run_scene focus_sidebar 'view=rows rows=.* selected=false'
    run_scene copy_focus 'selected=true' show $BOOK show-ru
    case $W in 1080) HOVER_X=800 HOVER_Y=270 ;; 800) HOVER_X=600 HOVER_Y=200 ;; *) HOVER_X=200 HOVER_Y=420 ;; esac
    run_scene card_hover 'selected=true' show $BOOK show-ru
    run_scene search 'view=rows rows=.* selected=false'
    run_scene search_latin 'view=rows rows=.* selected=false'
    run_scene no_matches 'view=rows rows=.* selected=false'
    run_scene settings 'view=rows rows=.* selected=false'
    run_scene shortcuts 'view=rows rows=.* selected=false'
    run_scene sidebar 'view=rows rows=.* selected=false'
    run_scene read_only 'view=rows rows=.* selected=false'
    run_scene locked_book 'view=rows rows=.* selected=false'
    run_scene group 'view=rows rows=.* selected=false'
}

width_theme_loop() { # runs "$@" for this child's width and theme
    local w=${WIDTHS%% *}
    W=${w%%x*}
    THEME=${THEMES%% *}
    vd_start "$w"
    set_theme "$THEME"
    "$@"
    vd_stop
}

wanted_any() { local n; for n in "$@"; do want "$n" && return 0; done; return 1; }

export RIG_VARIED=1
# The books are named as people name them: some of these pictures are in the documentation.
export RIG_NAME_DAV=Family RIG_NAME_RO="Company directory" RIG_NAME_LOCKED=Alumni
rig_start --local 14 --dav 5 --ro 3
"$GUI_REPO/tools/test-eds.sh" ctl "$RIG" exec python3 -I "$GUI_REPO/tools/rig-cards.py" showcase > /dev/null
width_theme_loop main_rig_scenes

if wanted_any book_failed book_failed_rows; then
    # A book that cannot be opened, beside books that can.
    rig_start --local 14 --dav 5 --ro 3
    printf '[Data Source]\nDisplayName=Accounting\nEnabled=true\n\n[Address Book]\nBackendName=no-such-backend\n' \
        > "$RIG/config/evolution/sources/rig-broken.source"
    sleep 5
    failed_scenes() {
        run_scene book_failed_rows 'view=rows rows=.* selected=false'
        run_scene book_failed 'view=rows rows=.* selected=false'
    }
    width_theme_loop failed_scenes
fi

if wanted_any empty; then
    # Nothing in any book and no account that needs a sign-in: the empty state.
    rig_start --local 0 --dav 0 --ro 0
    rm -f "$RIG/config/evolution/sources/rig-locked.source" "$RIG/config/evolution/sources/rig-dav.source" "$RIG/config/evolution/sources/rig-ro.source"
    sleep 1.5
    empty_scenes() { run_scene empty 'view=empty'; }
    width_theme_loop empty_scenes
fi

if wanted_any unavailable; then
    rig_start --no-eds
    none_scenes() { run_scene unavailable 'view=unavailable'; }
    width_theme_loop none_scenes
fi
gsay "done $W $THEME"
