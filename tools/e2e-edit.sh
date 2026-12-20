#!/bin/bash
# End to end for editing: the real app in vdesk against a private EDS, driven with real keys. Every scene reads the
# card back from the rig's server or book and checks which lines changed. Made-up people only.
#
#   tools/e2e-edit.sh [SCENE...]     scenes: edit new delete draft conflict offline refused picture
#
# BIN defaults to the debug build; SHOT_DIR keeps the screenshots (default target/shots).
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
export VDESK_NAME=${VDESK_NAME:-ctform}
export BIN=${BIN:-$(dirname "$HERE")/target/debug/cosmic-ext-contacts}
. "$HERE/gui-lib.sh"
gui_init
SHOT_DIR=${SHOT_DIR:-$GUI_REPO/target/shots}
mkdir -p "$SHOT_DIR"
WANT=" $* "
want() { [ "$WANT" = "  " ] || case "$WANT" in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

PASS=0
FAILS=0
ok() { PASS=$((PASS + 1)); gsay "ok: $*"; }
bad() { FAILS=$((FAILS + 1)); gsay "FAIL: $*"; }
check() { # DESCRIPTION CONDITION...
    local d=$1; shift
    if "$@"; then ok "$d"; else bad "$d"; fi
}
keys() { vdesk key "$@" > /dev/null; sleep 0.3; }
chord() { vdesk sh wtype -M "$1" -k "$2" -m "$1" > /dev/null; sleep 0.4; }
typed() { vdesk type "$1" > /dev/null; sleep 0.4; }
tab() { local n=${1:-1}; for _ in $(seq "$n"); do keys Tab; done; }
state_is() { grep ' state ' "$LOG" | tail -1 | grep -Eq -- "$1"; }
expect() { # REGEX DESCRIPTION [SECONDS]
    if wait_state "$LOG" "$1" "${3:-15}"; then ok "$2"; else grep ' edit: ' "$LOG" | tail -5 >&2; bad "$2 (wanted /$1/, last: $(grep ' state ' "$LOG" | tail -1 | cut -c1-230))"; fi
}
shotn() { shot "$SHOT_DIR/$1.png"; }

# card BOOK UID: the card as the book holds it, one line per line.
card() { (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py dump "$1") 2> /dev/null | python3 -I -c '
import sys
uid = sys.argv[1]
text = sys.stdin.read().replace("\r\n", "\n")
for block in text.split("BEGIN:VCARD")[1:]:
    if ("UID:" + uid + "\n") in block:
        print("BEGIN:VCARD" + block.split("END:VCARD")[0] + "END:VCARD")
        break
' "$2"; }
# changed_lines BEFORE AFTER: property names whose lines differ, ignoring REV.
changed_lines() { python3 -I -c '
import sys
a = [l for l in open(sys.argv[1]).read().split("\n") if l and not l.startswith("REV:")]
b = [l for l in open(sys.argv[2]).read().split("\n") if l and not l.startswith("REV:")]
gone = [l for l in a if l not in b]
new = [l for l in b if l not in a]
print(" ".join(sorted({l.split(":")[0].split(";")[0] for l in gone + new})))
' "$1" "$2"; }
count_cards() { (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py dump "$1") 2> /dev/null | grep -c '^BEGIN:VCARD'; }
drafts_dir() { echo "$RIG/state/cosmic-ext-contacts/drafts"; }
draft_files() { ls "$(drafts_dir)"/*.draft 2> /dev/null | wc -l; }

start_app() { # [args after --]
    LOG=$WORK/app-$RANDOM.log
    app_start "$LOG" -- "$@"
    wait_state "$LOG" 'view=rows' 40 || { bad "the list never showed"; tail -5 "$LOG" >&2; return 1; }
    sleep 0.6
}
stop_app() { kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null || true; }
BOOK=system-address-book

rig_start --local 20 --dav 12 --ro 3 --proxy --photos 3
. <(grep -E '^RIG_' "$RIG/ports.env" | sed 's/^/export /')
echo pass > "$RIG/proxy-mode"
python3 -I "$GUI_REPO/tools/rig-proxy.py" "$RIG_PROXY_PORT" "$RIG_RADICALE_OPEN_PORT" "$RIG/proxy-mode" &
GUI_PIDS+=($!)
vd_start 1080x720

# ---- edit: change one field, everything else stays byte for byte
if want edit; then
    UID1=rig-local-00003
    card $BOOK $UID1 > "$WORK/before.vcf"
    start_app show $BOOK $UID1
    expect 'selected=true' "the contact is shown"
    shotn 01-card
    chord ctrl e
    expect 'edit=open' "Ctrl+E opens the form"
    shotn 02-form
    typed "Zed"
    sleep 1.5
    check "a draft is on disk within 1.5 s of typing" test "$(draft_files)" = 1
    mode=$(stat -c %a "$(drafts_dir)"/*.draft | head -1)
    check "the draft is mode 600" test "$mode" = 600
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "Ctrl+S saves, closes the form and deletes the draft" 20
    card $BOOK $UID1 > "$WORK/after.vcf"
    check "only the name lines changed (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" test "$(changed_lines "$WORK/before.vcf" "$WORK/after.vcf")" = "FN N"
    check "the new name is in the card" grep -q '^FN:DaraZed ' "$WORK/after.vcf"
    shotn 03-saved
    # Escape asks first when something changed, and not when nothing did.
    keys Return
    expect 'edit=open' "Enter on the card opens the form"
    keys Escape
    expect 'edit=none' "Escape on an unchanged form closes it"
    chord ctrl e
    expect 'edit=open' "the form opens again"
    typed "x"
    keys Escape
    expect 'edit=asking' "Escape on a changed form asks"
    sleep 0.8
    shotn 04-discard-dialog
    keys Escape
    expect 'edit=open' "Escape again keeps editing"
    keys Escape
    expect 'edit=asking' "asks again"
    tab 1
    sleep 0.3
    shotn 04b-discard-focus
    keys Return
    expect 'edit=none notice=none drafts=0' "Discard closes the form and deletes the draft"
    card $BOOK $UID1 > "$WORK/after2.vcf"
    check "the card is untouched by a discarded edit" test "$(changed_lines "$WORK/after.vcf" "$WORK/after2.vcf")" = ""
    stop_app
fi

# ---- new: Ctrl+N, a name and a phone, Done
if want new; then
    n0=$(count_cards $BOOK)
    start_app
    chord ctrl n
    expect 'edit=open' "Ctrl+N opens a new form"
    shotn 05-new
    typed "Newton"
    tab 2
    typed "Placeholder"
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the new contact is saved" 20
    sleep 1
    check "the book has one more card" test "$(count_cards $BOOK)" = "$((n0 + 1))"
    stop_app
fi

# ---- delete: undo within the toast, then let one go through
if want delete; then
    UID2=rig-local-00005
    start_app show $BOOK $UID2
    expect 'selected=true' "a contact is shown"
    n0=$(count_cards $BOOK)
    keys Delete
    expect 'selected=false .*pending_deletes=1' "Delete hides the contact and starts the wait"
    shotn 06-delete-toast
    chord ctrl z
    expect 'selected=true .*pending_deletes=0' "Ctrl+Z brings it back"
    sleep 12
    check "an undone delete never reached the book" test "$(count_cards $BOOK)" = "$n0"
    keys Delete
    expect 'pending_deletes=1' "Delete again"
    sleep 14
    expect 'pending_deletes=0' "the wait ends"
    sleep 2
    check "the book lost the card" test "$(count_cards $BOOK)" = "$((n0 - 1))"
    stop_app
fi

# ---- draft: kill the app mid-edit, start it again, find the changes
if want draft; then
    UID3=rig-local-00007
    card $BOOK $UID3 > "$WORK/before.vcf"
    start_app show $BOOK $UID3
    expect 'selected=true' "a contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Q"
    sleep 1.5
    kill -9 "$APP_PID"; wait "$APP_PID" 2> /dev/null || true
    check "the draft survived the crash" test "$(draft_files)" = 1
    card $BOOK $UID3 > "$WORK/after.vcf"
    check "the card is untouched" test "$(changed_lines "$WORK/before.vcf" "$WORK/after.vcf")" = ""
    start_app show $BOOK $UID3
    expect 'selected=true .*drafts=1' "the draft is found again at the next start"
    sleep 0.5
    shotn 07-draft-banner
    chord ctrl e
    expect 'edit=open' "Ctrl+E continues the draft"
    sleep 0.5
    shotn 08-draft-reopened
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "saving it deletes the draft" 20
    card $BOOK $UID3 > "$WORK/after.vcf"
    check "the draft's change is in the card (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" grep -q 'Q' "$WORK/after.vcf"
    # A new contact's draft comes back through the sidebar entry's key.
    chord ctrl n
    expect 'edit=open' "a new form"
    typed "Draftling"
    sleep 1.5
    kill -9 "$APP_PID"; wait "$APP_PID" 2> /dev/null || true
    start_app
    expect 'drafts=1' "the new contact's draft is found again"
    n0=$(count_cards $BOOK)
    vdesk sh wtype -M ctrl -M shift -k d -m shift -m ctrl > /dev/null; sleep 0.8
    expect 'edit=open' "Ctrl+Shift+D opens the unsaved new contact"
    shotn 09-new-draft
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the new contact saves" 20
    sleep 1
    check "it is in the book" test "$(count_cards $BOOK)" = "$((n0 + 1))"
    stop_app
fi

# ---- conflict: a second client changes the card while the form is open
if want conflict; then
    UID4=rig-local-00009
    card $BOOK $UID4 > "$WORK/before.vcf"
    start_app show $BOOK $UID4
    expect 'selected=true' "a contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Mix"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py modify $BOOK $UID4 "Works" "Labs") > /dev/null 2>&1
    sleep 1.5
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "a change to another field merges and saves" 25
    card $BOOK $UID4 > "$WORK/after.vcf"
    check "both changes are in the card (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" bash -c "grep -q 'Mix' '$WORK/after.vcf' && grep -q 'Labs' '$WORK/after.vcf'"
    sleep 0.5
    shotn 10-combined
    # The same field on both sides: the form shows Mine and Theirs.
    FAMILY=$(sed -n 's/^N:\([^;]*\);.*/\1/p' "$WORK/after.vcf" | head -1)
    GIVEN=$(sed -n 's/^N:[^;]*;\([^;]*\).*/\1/p' "$WORK/after.vcf" | head -1)
    chord ctrl e
    expect 'edit=open' "the form opens again"
    typed "One"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py modify $BOOK $UID4 "N:$FAMILY;$GIVEN" "N:$FAMILY;Theirgiven") > /dev/null 2>&1
    sleep 1.5
    chord ctrl s
    expect 'edit=clash' "the same field on both sides shows the clash" 25
    sleep 0.5
    shotn 13-clash
    check "the draft is kept while clashing" test "$(draft_files)" -ge 1
    tab 1
    keys Return
    sleep 0.4
    shotn 14-clash-theirs
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "choosing Theirs and saving writes their value" 25
    card $BOOK $UID4 > "$WORK/after3.vcf"
    check "their given name won (got: $(grep '^N:' "$WORK/after3.vcf"))" grep -q "N:$FAMILY;Theirgiven" "$WORK/after3.vcf"
    stop_app
fi

# ---- offline: the book is unreachable, the edit waits, then the server gets it
if want offline; then
    DAV=rig-dav
    UID5=rig-dav-00002
    card $DAV $UID5 > "$WORK/before.vcf"
    test -s "$WORK/before.vcf" || bad "no dav card $UID5"
    start_app show $DAV $UID5
    expect 'selected=true' "a writable server contact is shown"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" network down) > /dev/null 2>&1
    sleep 3
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Off"
    chord ctrl s
    expect 'edit=none notice=none drafts=1' "offline: saved here, the draft stays" 40
    sleep 0.5
    shotn 11-waiting
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" network up) > /dev/null 2>&1
    expect 'edit=none notice=none drafts=0' "back online: the server has it and the draft is gone" 90
    card $DAV $UID5 > "$WORK/after.vcf"
    check "the server card holds the edit (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" grep -q 'Off' "$WORK/after.vcf"
    stop_app
fi

# ---- refused: the server answers 400 to every write
if want refused; then
    DAV=rig-dav
    UID6=rig-dav-00004
    card $DAV $UID6 > "$WORK/before.vcf"
    start_app show $DAV $UID6
    expect 'selected=true' "a writable server contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Ref"
    echo refuse > "$RIG/proxy-mode"
    chord ctrl s
    expect 'edit=open notice=(refused|not-saved)' "a refused save leaves the form open with the reason" 90
    sleep 0.5
    shotn 12-refused
    check "the draft is kept" test "$(draft_files)" -ge 1
    echo pass > "$RIG/proxy-mode"
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the same form saves once the server accepts" 90
    card $DAV $UID6 > "$WORK/after.vcf"
    check "the server card holds the edit" grep -q 'Ref' "$WORK/after.vcf"
    stop_app
fi

[ "$FAILS" = 0 ] && gsay "all $PASS checks passed" || { gsay "$FAILS failed, $PASS passed"; exit 1; }
