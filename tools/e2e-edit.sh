#!/bin/bash
# End to end for editing: the real app in vdesk against a private EDS, driven with real keys. Every scene reads the
# card back from the rig's server or book and checks which lines changed. Made-up people only.
#
#   tools/e2e-edit.sh [SCENE...]     scenes: edit new delete messages close quit draft conflict offline refused
#                                      denied bar deleted import picture import-server dialogs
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
# after_tab COMMAND...: sends a Tab and waits until the focus has moved; a letter sent earlier would go nowhere. The
# app does not say so while the import dialog is open.
after_tab() {
    local n i
    n=$(grep -c '^P [0-9]* tab ' "$LOG")
    "$@"
    state_is 'import=none' || return 0
    for i in $(seq 100); do
        [ "$(grep -c '^P [0-9]* tab ' "$LOG")" -gt "$n" ] && return 0
        sleep 0.1
    done
    bad "Tab did not move the focus"
}
tab() { local n=${1:-1}; for _ in $(seq "$n"); do after_tab keys Tab; done; }
back_tab() { local n=${1:-1}; for _ in $(seq "$n"); do after_tab chord shift Tab; done; }
state_is() { grep ' state ' "$LOG" | tail -1 | grep -Eq -- "$1"; }
expect() { # REGEX DESCRIPTION [SECONDS]
    if wait_state "$LOG" "$1" "${3:-15}"; then ok "$2"; else grep ' edit: ' "$LOG" | tail -5 >&2; bad "$2 (wanted /$1/, last: $(grep ' state ' "$LOG" | tail -1 | cut -c1-230))"; fi
}
shotn() { shot "$SHOT_DIR/$1.png"; }
pointer_start() {
    rm -f "$WORK/vi.in"
    mkfifo "$WORK/vi.in"
    python3 -I "$HERE/vinput.py" "$SOCK" 1080 720 < "$WORK/vi.in" > "$WORK/vi.out" 2>&1 &
    GUI_PIDS+=($!)
    exec 9> "$WORK/vi.in"
    sleep 1
}
vi() { echo "$*" >&9; sleep 0.1; }
click() { vi "move $(($1 - 6)) $2"; vi "move $1 $2"; sleep 0.3; vi down; vi up; sleep 0.7; }
# pixels PY [FILE...]: runs PY with `img(path)` giving (width, height, at(x, y) -> (r, g, b)) of a PPM.
ppm() { vdesk sh grim -t ppm "$1" > /dev/null; }
pixels() { local code=$1; shift; python3 -I -c '
import sys
def img(path):
    data = open(path, "rb").read()
    head = data.split(b"\n", 3)
    w, h = map(int, head[1].split())
    body = head[3]
    return w, h, lambda x, y: tuple(body[(y * w + x) * 3:(y * w + x) * 3 + 3])
'"$code" "$@"; }
# A message with Undo sits at the bottom middle of the window. These compare that strip with a shot taken without one.
MESSAGE_PY='
_, h, a = img(sys.argv[1])
_, _, b = img(sys.argv[2])
changed = [(x, y) for y in range(h - 160, h - 14) for x in range(300, 800) if a(x, y) != b(x, y)]
'
# no_message BEFORE: nothing lies over the card side of the strip now. The list beside it may have scrolled.
no_message() { ppm "$WORK/now.ppm"; [ "$(pixels "$MESSAGE_PY"'print(int(sum(x >= 565 for x, y in changed) < 800))' "$1" "$WORK/now.ppm")" = 1 ]; }
# click_undo BEFORE: clicks Undo of the lowest message over the strip, which is the oldest.
click_undo() {
    local at
    ppm "$WORK/now.ppm"
    at=$(pixels "$MESSAGE_PY"'
link = [(x, y) for x, y in changed if b(x, y)[0] < 140 and b(x, y)[1] > 150 and b(x, y)[2] > 150 and 480 < x < 760]
# A focused pane has a ring of the same color: its sides are far taller than a letter.
link = [(x, y) for x, y in link if sum(1 for p in link if p[0] == x) < 40]
low = max(y for _, y in link)
word = [(x, y) for x, y in link if y > low - 20]
xs = [p[0] for p in word]
print((min(xs) + max(xs)) // 2, low - 5)
' "$1" "$WORK/now.ppm") || { bad "no Undo to click"; return 1; }
    click $at
}
# imported ADDED REPLACED SKIPPED DESCRIPTION: an import that finished closes its dialog and logs its counts.
imported() {
    check "$4" wait_for "$LOG" "import: Finished added $1 replaced $2 skipped $3 failed 0" 40
    expect 'import=none' "$4: the dialog is gone"
}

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
    wait_window || { bad "the window never got the keyboard"; return 1; }
    sleep 0.6
}
stop_app() { kill "$APP_PID" 2> /dev/null; wait "$APP_PID" 2> /dev/null || true; }
# ends_well WHAT: the app ends by itself within a second, without a crash.
ends_well() {
    local i code
    for i in $(seq 20); do app_alive || break; sleep 0.05; done
    if app_alive; then bad "$1 ends the app at once"; return; fi
    wait "$APP_PID"; code=$?
    check "$1 ends the app at once and without a crash (exit code $code)" test "$code" = 0
}
BOOK=system-address-book

# The books are named as people name them: some of these pictures are in the documentation.
export RIG_NAME_DAV=Family RIG_NAME_RO="Company directory" RIG_NAME_LOCKED=Alumni
rig_start --local 20 --dav 12 --ro 3 --proxy --photos 3
. <(grep -E '^RIG_' "$RIG/ports.env" | sed 's/^/export /')
echo pass > "$RIG/proxy-mode"
proxy_start() {
    python3 -I "$GUI_REPO/tools/rig-proxy.py" "$RIG_PROXY_PORT" "$RIG_RADICALE_OPEN_PORT" "$RIG/proxy-mode" &
    PROXY_PID=$!
    GUI_PIDS+=("$PROXY_PID")
}
proxy_start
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
    # Escape discards at once, and Ctrl+Z brings the edit back.
    keys Return
    expect 'edit=open' "Enter on the card opens the form"
    keys Escape
    expect 'edit=none' "Escape on an unchanged form closes it"
    chord ctrl e
    expect 'edit=open' "the form opens again"
    typed "x"
    keys Escape
    expect 'edit=none notice=none drafts=0' "Escape on a changed form discards it at once"
    sleep 0.5
    shotn 04-discarded
    chord ctrl z
    expect 'edit=open notice=none drafts=1' "Ctrl+Z brings the discarded edit back, with its draft"
    keys Escape
    expect 'edit=none notice=none drafts=0' "discarding again deletes the draft"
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
    new=$( (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py dump $BOOK) 2> /dev/null | tr -d '\r' | awk -v RS='END:VCARD' '/FN:Newton Placeholder/')
    check "the empty phone and email of a new contact are not saved" bash -c '[[ $1 == *Newton* && $1 != *TEL* && $1 != *EMAIL* ]]' _ "$new"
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

# ---- messages: a message with Undo leaves once it has nothing to take back. Every delete here is taken back.
if want messages; then
    UID2=rig-local-00017
    start_app show $BOOK $UID2
    expect 'selected=true' "a contact is shown"
    n0=$(count_cards $BOOK)
    pointer_start
    ppm "$WORK/quiet.ppm"
    keys Delete
    expect 'pending_deletes=1' "Delete"
    chord ctrl z
    expect 'selected=true .*pending_deletes=0' "Ctrl+Z brings it back"
    sleep 0.5
    check "the message leaves with Ctrl+Z" no_message "$WORK/quiet.ppm"
    keys Delete
    expect 'pending_deletes=1' "Delete, to click Undo"
    sleep 0.5
    click_undo "$WORK/quiet.ppm"
    expect 'selected=true .*pending_deletes=0' "Undo on the message brings it back"
    sleep 0.5
    shotn 06b-undone
    check "the message leaves with its Undo" no_message "$WORK/quiet.ppm"
    # Two deletes: each message's Undo is for the contact it names.
    total=$(grep ' state ' "$LOG" | tail -1 | grep -o ' contacts=[0-9]*' | cut -d= -f2)
    keys Delete
    expect 'pending_deletes=1' "Delete the first of two"
    keys Down
    expect 'selected=true' "the next contact is picked"
    keys Delete
    expect 'selected=false .*pending_deletes=1' "Delete the second"
    sleep 0.5
    click_undo "$WORK/quiet.ppm"
    expect "contacts=$total .*selected=true .*pending_deletes=1" "the older message's Undo leaves the second delete waiting"
    shotn 06c-two
    chord ctrl z
    expect 'pending_deletes=0' "Ctrl+Z brings the second back"
    check "the first of the two is still in the book" test -n "$(card $BOOK $UID2)"
    check "nothing left the book" test "$(count_cards $BOOK)" = "$n0"
    # A form closed with changes: Ctrl+Z reopens it, and its message leaves.
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Zz"
    sleep 1
    ppm "$WORK/form.ppm"
    keys Escape
    expect 'edit=none' "Escape discards"
    chord ctrl z
    expect 'edit=open' "Ctrl+Z reopens the form"
    sleep 0.5
    check "the message about the closed form leaves too" no_message "$WORK/form.ppm"
    shotn 06d-reopened
    keys Escape
    expect 'edit=none notice=none drafts=0' "and the form is discarded again"
    stop_app
    exec 9>&-
fi

# ---- close: the window is closed by the compositor while a delete waits
if want close; then
    DAV6=rig-dav
    UID6=rig-dav-00006
    start_app show $DAV6 $UID6
    expect 'selected=true' "a server contact is shown"
    n0=$(count_cards $DAV6)
    keys Delete
    expect 'selected=false .*pending_deletes=1' "Delete starts the wait"
    sleep 1
    vdesk sh swaymsg kill > /dev/null 2>&1
    ends_well "closing the window"
    check "the delete is finished without the window" wait_for "$LOG" 'deletes finished after the window closed: 1 of 1' 20
    check "the server lost the card" test "$(count_cards $DAV6)" = "$((n0 - 1))"
fi

# ---- quit: Ctrl+Q with a delete waiting and a stopped server: the window goes at once, a second start works and the delete is finished
if want quit; then
    DAV7=rig-dav
    UID7Q=rig-dav-00007
    start_app show $DAV7 $UID7Q
    expect 'selected=true' "a server contact is shown"
    keys Delete
    expect 'selected=false .*pending_deletes=1' "Delete starts the wait"
    RPID=$(cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" pids 2> /dev/null | awk '/radicale-open/ {print $2}' | head -1)
    check "the open server's pid is known" test -n "$RPID"
    kill -STOP "$RPID"
    check "the window is on screen before" bash -c "vdesk sh swaymsg -t get_tree 2> /dev/null | grep -q app_id.*contacts"
    vdesk sh wtype -M ctrl -k q -m ctrl > /dev/null
    ends_well "Ctrl+Q with the server stopped"
    check "the window is gone" bash -c "! vdesk sh swaymsg -t get_tree 2> /dev/null | grep -q app_id.*contacts"
    check "the delete still waits for its server" bash -c "! grep -q 'deletes finished' '$LOG'"
    FIRST_LOG=$LOG
    start_app
    check "a second start shows its window meanwhile" bash -c "vdesk sh swaymsg -t get_tree 2> /dev/null | grep -q app_id.*contacts"
    shotn 18-second-start
    kill -CONT "$RPID"
    check "the delete is finished once the server answers" wait_for "$FIRST_LOG" 'deletes finished after the window closed: 1 of 1' 40
    check "the server lost the card" test -z "$(card $DAV7 $UID7Q)"
    check "the second window is still there" app_alive
    # Quitting with a menu open.
    pointer_start
    click 170 23
    shotn 18-quit-menu
    chord ctrl q
    ends_well "Ctrl+Q with the View menu open"
    exec 9>&-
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
    typed "ZZZ"
    sleep 3
    kill -9 "$APP_PID"; wait "$APP_PID" 2> /dev/null || true
    check "typing after reopening reached the draft file" grep -q ZZZ "$(drafts_dir)"/*.draft
    start_app show $BOOK $UID3
    expect 'selected=true .*drafts=1' "the draft is found a second time"
    chord ctrl e
    expect 'edit=open' "Ctrl+E continues it again"
    sleep 0.5
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "saving it deletes the draft" 20
    card $BOOK $UID3 > "$WORK/after.vcf"
    check "the draft's change is in the card (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" grep -q 'QZZZ' "$WORK/after.vcf"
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
    typed "dan"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py modify $BOOK $UID4 "Works" "Labs") > /dev/null 2>&1
    sleep 1.5
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "a change to another field merges and saves" 25
    card $BOOK $UID4 > "$WORK/after.vcf"
    check "both changes are in the card (got: $(changed_lines "$WORK/before.vcf" "$WORK/after.vcf"))" bash -c "grep -q 'Jorydan' '$WORK/after.vcf' && grep -q 'Labs' '$WORK/after.vcf'"
    sleep 0.5
    shotn 10-combined
    sleep 4 # the toast goes away
    # The same field on both sides: the form shows Mine and Theirs.
    FAMILY=$(sed -n 's/^N:\([^;]*\);.*/\1/p' "$WORK/after.vcf" | head -1)
    GIVEN=$(sed -n 's/^N:[^;]*;\([^;]*\).*/\1/p' "$WORK/after.vcf" | head -1)
    chord ctrl e
    expect 'edit=open' "the form opens again"
    typed " Lee"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py modify $BOOK $UID4 "N:$FAMILY;$GIVEN" "N:$FAMILY;Jordan") > /dev/null 2>&1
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
    check "their given name won (got: $(grep '^N:' "$WORK/after3.vcf"))" grep -q "N:$FAMILY;Jordan" "$WORK/after3.vcf"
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

# ---- denied: the server forbids the write; the banner offers a copy in another account
if want denied; then
    DAV=rig-dav
    UID8=rig-dav-00009
    start_app show $DAV $UID8
    expect 'selected=true' "a writable server contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed "Den"
    echo refuse-403 > "$RIG/proxy-mode"
    chord ctrl s
    expect 'edit=open notice=(refused|not-saved)' "a forbidden save leaves the form open with the reason" 90
    sleep 0.5
    shotn 19-denied
    n0=$(count_cards $BOOK)
    # Shift+Tab from the first name: Choose picture, then the banner's "Copy to another account".
    back_tab 2
    keys Return
    expect 'edit=none notice=none drafts=0' "Copy to another account saves the edit there and closes the form" 30
    check "the other book has the copy" test "$(count_cards $BOOK)" = "$((n0 + 1))"
    sleep 0.3
    shotn 19b-copied
    echo pass > "$RIG/proxy-mode"
    stop_app
fi

# ---- bar: the account bar comes while a field other than the first holds half a word
if want bar; then
    UID10=rig-local-00013
    start_app show $BOOK $UID10
    expect 'selected=true' "a contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    tab 1
    typed "Haxy"
    keys Left Left
    check "no bar yet" state_is 'sign_in=0'
    expect 'sign_in=[1-9]' "the bar of the account without a password comes" 60
    sleep 0.5
    shotn 19c-bar
    typed "lf"
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the form saves" 20
    card $BOOK $UID10 > "$WORK/after.vcf"
    check "the keyboard and the cursor stayed in the field (got: $(grep '^N:' "$WORK/after.vcf"))" grep -q '^N:[^;]*;[^;]*;Halfxy;' "$WORK/after.vcf"
    stop_app
fi

# ---- deleted: the card is removed elsewhere while the form is open
if want deleted; then
    UID9=rig-local-00011
    start_app show $BOOK $UID9
    expect 'selected=true' "a contact is shown"
    chord ctrl e
    expect 'edit=open' "the form opens"
    typed " Anne"
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py remove $BOOK $UID9) > /dev/null 2>&1
    sleep 1.5
    chord ctrl s
    expect 'edit=open notice=deleted' "saving a deleted contact says so" 25
    sleep 0.5
    shotn 20-deleted
    n0=$(count_cards $BOOK)
    # Shift+Tab from the first name: Choose picture, Discard, then "Save as new".
    back_tab 3
    keys Return
    expect 'edit=none notice=none drafts=0' "Save as new writes the contact again" 30
    check "the book has it again" test "$(count_cards $BOOK)" = "$((n0 + 1))"
    sleep 0.3
    shotn 20b-saved-as-new
    stop_app
fi

# ---- import: a file with a new card, one already in the book, one pointing at a local file and one cut off
if want import; then
    VCF=$WORK/import.vcf
    JPEG=/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAgICAgICAgI/9k=
    printf '%s\r\n' BEGIN:VCARD VERSION:3.0 'FN:Ottilie Importsdottir' 'TEL:+1 555 0100' END:VCARD \
        BEGIN:VCARD VERSION:3.0 UID:rig-local-00013 'FN:Replaced Person' 'TEL:+1 555 0199' END:VCARD \
        BEGIN:VCARD VERSION:3.0 'FN:Zed Sample' 'PHOTO;VALUE=uri:file:///etc/hostname' END:VCARD \
        BEGIN:VCARD 'FN:Cut Off' \
        BEGIN:VCARD VERSION:2.1 'N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:F=C3=A4rber;J=C3=B6rn' \
        'NOTE;ENCODING=QUOTED-PRINTABLE:first=0D=0Asecond, long=' ' line' "PHOTO;JPEG;ENCODING=BASE64:$JPEG" END:VCARD > "$VCF"
    UIDI=rig-local-00013
    card $BOOK $UIDI > "$WORK/before.vcf"
    n0=$(count_cards $BOOK)
    start_import() { LOG=$WORK/app-$RANDOM.log; app_start "$LOG" CONTACTS_TEST_IMPORT="$VCF" --; wait_state "$LOG" 'view=rows' 40 || bad "the list never showed"; wait_window || bad "the window never got the keyboard"; sleep 1; }
    start_import
    vdesk sh wtype -M ctrl -M shift -k i -m shift -m ctrl > /dev/null; sleep 0.8
    expect 'import=confirm cards=4' "Ctrl+Shift+I reads the file and says what is in it"
    shotn 21-import-confirm
    keys Return
    imported 3 0 1 "importing adds the new ones and leaves the one there"
    check "the book has three more cards" test "$(count_cards $BOOK)" = "$((n0 + 3))"
    card $BOOK $UIDI > "$WORK/after.vcf"
    check "the card already there is untouched" test "$(changed_lines "$WORK/before.vcf" "$WORK/after.vcf")" = ""
    (cd "$GUI_REPO" && ./tools/test-eds.sh ctl "$RIG" exec python3 -I tools/rig-cards.py dump $BOOK) 2> /dev/null > "$WORK/dump.txt"
    zed=$(awk -v RS='END:VCARD' '/FN:Zed Sample/' "$WORK/dump.txt")
    check "the imported card with a file link was stored without it" bash -c '[[ $1 == *"Zed Sample"* && $1 != *PHOTO* ]]' _ "$zed"
    old=$(awk -v RS='END:VCARD' '/long line/' "$WORK/dump.txt")
    check "a 2.1 card keeps its letters, its joined note and its JPEG picture" \
        bash -c '[[ $1 == *Färber* && $1 == *"NOTE:first\nsecond\, long line"* && $1 == *PHOTO* ]]' _ "$old"
    shotn 22-import-done
    # Again, replacing: Shift+Tab from Import is Cancel, then "Replace".
    vdesk sh wtype -M ctrl -M shift -k i -m shift -m ctrl > /dev/null; sleep 0.8
    expect 'import=confirm' "the file is read again"
    back_tab 2
    keys Return
    shotn 23-import-replace
    tab 2
    keys Return
    imported 3 1 0 "Replace writes the file's version over the card"
    card $BOOK $UIDI > "$WORK/after.vcf"
    check "the card holds the file's version" grep -q '^FN:Replaced Person' "$WORK/after.vcf"
    check "the old card was kept" bash -c "grep -q '^UID:$UIDI' '$RIG'/state/cosmic-ext-contacts/replaced-*.vcf"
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

# ---- picture: choose a file, place the square, use it; then remove it
if want picture; then
    UID7=rig-local-00004
    python3 -I - "$WORK/pic.png" <<'PY'
import struct, sys, zlib
w, h = 600, 300
rows = b"".join(b"\x00" + b"".join(bytes((int(255 * x / w), 80, int(255 * y / h))) for x in range(w)) for y in range(h))
def chunk(t, d):
    c = struct.pack(">I", len(d)) + t + d
    return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
open(sys.argv[1], "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
PY
    card $BOOK $UID7 > "$WORK/before.vcf"
    LOG=$WORK/app-pic.log
    app_start "$LOG" CONTACTS_TEST_PICTURE="$WORK/pic.png" -- show $BOOK $UID7
    wait_state "$LOG" 'selected=true' 40 || bad "no list"
    wait_window || bad "the window never got the keyboard"
    sleep 0.6
    chord ctrl e
    expect 'edit=open' "the form opens"
    # The picture buttons come right before the name inputs: Shift+Tab from the first name reaches Choose picture.
    back_tab
    keys Return
    sleep 1.5
    shotn 15-crop
    keys Return
    sleep 1.5
    shotn 16-picture-chosen
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the picture saves" 25
    card $BOOK $UID7 > "$WORK/after.vcf"
    changed=$(changed_lines "$WORK/before.vcf" "$WORK/after.vcf")
    check "no line but the picture changed (got: $changed)" bash -c "! echo '$changed' | grep -qE '(^| )(FN|N|TEL|EMAIL|ORG|NOTE|CATEGORIES|UID)( |$)'"
    size=$(grep -c . "$WORK/after.vcf")
    pic=$(python3 -I - "$WORK/after.vcf" "$RIG" <<'PY'
import base64, glob, os, re, sys
t = open(sys.argv[1]).read().replace("\r", "").replace("\n ", "")
line = next((l for l in t.split("\n") if l.startswith("PHOTO")), "")
m = re.search(r":([A-Za-z0-9+/=]{100,})$", line)
if m:
    d = base64.b64decode(m.group(1))
else:
    name = line.rsplit("/", 1)[-1]
    files = glob.glob(os.path.join(sys.argv[2], "**", name), recursive=True)
    d = open(files[0], "rb").read() if files else b""
kind = "jpeg" if d[:2] == b"\xff\xd8" else "png" if d[:4] == b"\x89PNG" else "other"
w = h = 0
if kind == "jpeg":
    i = 2
    while i < len(d):
        if d[i] != 0xFF:
            break
        mk = d[i + 1]
        n = int.from_bytes(d[i + 2:i + 4], "big")
        if mk in (0xC0, 0xC2):
            h = int.from_bytes(d[i + 5:i + 7], "big")
            w = int.from_bytes(d[i + 7:i + 9], "big")
            break
        i += 2 + n
print(kind, w, h, len(d))
PY
)
    check "the stored picture is a square JPEG of at most 720 px (got: $pic)" bash -c "set -- $pic; [ \"\$1\" = jpeg ] && [ \"\$2\" = \"\$3\" ] && [ \"\$2\" -le 720 ] && [ \"\$2\" -ge 100 ]"
    keys Return
    expect 'edit=open' "the form opens again"
    # With a picture the buttons are Change and Remove: Shift+Tab from the first name reaches Remove.
    back_tab
    keys Return
    expect 'edit=open' "remove picture"
    sleep 0.5
    shotn 17-picture-removed
    chord ctrl s
    expect 'edit=none notice=none drafts=0' "the removal saves" 25
    card $BOOK $UID7 > "$WORK/after2.vcf"
    check "the card has no picture again" bash -c "! grep -q '^PHOTO' '$WORK/after2.vcf'"
    stop_app
fi

# ---- import-server: identifiers a server refuses, cards it refuses, and a server that goes away in the middle
if want import-server; then
    VCF=$WORK/server.vcf
    vcard_with() { printf '%s\r\n' BEGIN:VCARD VERSION:3.0 "UID:$1" "FN:$2" "EMAIL:$3@example.test" END:VCARD; }
    # The import dialog opens on the chosen default book; Family is the server's.
    cfg=$RIG/config/cosmic/io.github.prestonbrown.cosmic_ext_contacts/v1
    mkdir -p "$cfg"
    printf '"rig-dav"' > "$cfg/default_book"
    # import_to_family: opens the file and presses Enter, which is Import.
    import_to_family() {
        LOG=$WORK/app-$RANDOM.log
        app_start "$LOG" CONTACTS_TEST_IMPORT="$VCF" --
        wait_state "$LOG" 'view=rows' 40 || bad "the list never showed"
        wait_window || bad "the window never got the keyboard"
        sleep 1
        vdesk sh wtype -M ctrl -M shift -k i -m shift -m ctrl > /dev/null; sleep 0.8
        expect 'import=confirm' "the file is read"
        keys Return
    }
    { vcard_with urn:uuid:5f1c2a00-1111 "Colette Marchetti" colette; vcard_with 'left\,right' "Osric Pemberton" osric
      vcard_with plain-1 "Wilma Thornfield" wilma; } > "$VCF"
    n0=$(count_cards rig-dav)
    import_to_family
    imported 3 0 0 "a server takes cards whose identifiers it refuses as they are"
    check "the server's book has three more" test "$(count_cards rig-dav)" = "$((n0 + 3))"
    check "a refused identifier lost only what the server refuses" test -n "$(card rig-dav 5f1c2a00-1111)"
    check "an identifier that was not refused is kept" test -n "$(card rig-dav plain-1)"
    stop_app
    import_to_family
    imported 0 0 3 "importing again finds all three"
    stop_app

    i=0
    for n in "Ada Winslow" "Bruno Castellan" "Cleo Marchbanks" "Dorian Achterberg" "Edda Ravnsborg" "Felix Oduya" "Gwen Tarrant"; do
        i=$((i + 1)); vcard_with "refused-$i" "$n" "refused$i"
    done > "$VCF"
    echo refuse > "$RIG/proxy-mode"
    import_to_family
    expect 'import=done cards=7 added=0 replaced=0 skipped=0 failed=7' "refused cards are counted" 60
    shotn 24-import-refused
    stop_app
    echo pass > "$RIG/proxy-mode"

    for i in $(seq 400); do vcard_with "many-$i" "Person Number$i" "many$i"; done > "$VCF"
    n0=$(count_cards rig-dav)
    import_to_family
    for _ in $(seq 100); do grep -Eq 'import=running .*added=[1-9]' "$LOG" && break; sleep 0.05; done
    kill "$PROXY_PID"
    expect 'import=lost cards=400 .*failed=0' "the import stops when the server is gone" 40
    added=$(grep ' state ' "$LOG" | tail -1 | grep -o 'added=[0-9]*' | cut -d= -f2)
    check "it stopped part way ($added of 400)" test "$added" -gt 0 -a "$added" -lt 400
    shotn 25-import-lost
    proxy_start
    sleep 1
    keys Return
    check "Try again adds the rest" wait_for "$LOG" 'import: Finished added 400 replaced 0 skipped 0 failed 0' 90
    expect 'import=none' "Try again adds the rest: the dialog is gone"
    check "the server's book has all 400" test "$(count_cards rig-dav)" = "$((n0 + 400))"
    stop_app
    rm "$cfg/default_book"
fi

# ---- dialogs: what Escape and Enter do, where the focus and the panes are afterward
if want dialogs; then
    python3 -I - "$WORK/pic.png" <<'PY'
import struct, sys, zlib
w, h = 600, 300
rows = b"".join(b"\x00" + b"".join(bytes((int(255 * x / w), 80, 200)) for x in range(w)) for y in range(h))
def chunk(t, d):
    c = struct.pack(">I", len(d)) + t + d
    return c + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
open(sys.argv[1], "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
PY
    UID11=rig-local-00015
    LOG=$WORK/app-dlg.log
    app_start "$LOG" CONTACTS_TEST_PICTURE="$WORK/pic.png" -- show $BOOK $UID11
    wait_state "$LOG" 'selected=true' 40 || bad "no list"
    wait_window || bad "the window never got the keyboard"
    sleep 0.6
    chord ctrl e
    expect 'top=Form' "the form opens"
    back_tab
    keys Return
    expect 'top=Picture' "Choose picture opens the crop dialog"
    sleep 1
    ppm "$WORK/crop.ppm"
    # The picture is the only thing with a green of exactly 80: its middle is the window's, and its corners are not
    # picture, so it is round.
    shape=$(pixels '
w, h, at = img(sys.argv[1])
hit = [(x, y) for y in range(100, h - 100) for x in range(260, w - 260) if at(x, y)[1] == 80 and at(x, y)[2] == 200]
xs, ys = [p[0] for p in hit], [p[1] for p in hit]
left, right, top, bottom = min(xs), max(xs), min(ys), max(ys)
corner = (left + 4, top + 4) in set(hit)
print((left + right + 1) // 2, right - left + 1, int(corner))
' "$WORK/crop.ppm")
    check "the picture to cut is centered and round (middle x, width, corner: $shape)" bash -c 'set -- $1; [ $(($1 - 540)) -ge -1 ] && [ $(($1 - 540)) -le 1 ] && [ "$2" -ge 250 ] && [ "$3" = 0 ]' _ "$shape"
    keys Left Left Left
    ppm "$WORK/crop-left.ppm"
    moved='
a, b = img(sys.argv[1]), img(sys.argv[2])
sys.exit(0 if any(a[2](x, y) != b[2](x, y) for y in range(260, 400, 4) for x in range(470, 610, 4)) else 1)
'
    check "the arrow keys move the square" pixels "$moved" "$WORK/crop.ppm" "$WORK/crop-left.ppm"
    keys Escape
    expect 'edit=open .*top=Form' "Escape closes the crop dialog and leaves the form"
    keys Return
    expect 'top=Picture' "the focus is back on Choose picture: Enter opens the dialog again"
    sleep 1
    keys Return
    expect 'edit=open notice=none drafts=1 .*top=Form' "Enter uses the picture" 20
    keys Escape
    expect 'edit=none notice=none drafts=0' "Escape discards the form"
    stop_app

    pointer_start
    start_app
    chord ctrl n
    expect 'top=Form' "a new form"
    typed "Menu"
    click 640 631
    expect 'top=Menu' "Add field opens its list"
    keys Escape
    expect 'edit=open .*top=Form' "Escape closes the list and nothing else"
    chord ctrl comma
    expect 'top=Drawer' "settings over the form"
    keys Escape
    expect 'edit=open .*top=Form' "Escape closes the settings and nothing else"
    keys Escape
    expect 'edit=none notice=none drafts=0' "then it discards the form"
    sleep 0.5
    # The toast's Undo.
    click 593 680
    expect 'edit=open notice=none drafts=1' "Undo on the toast brings the new contact back"
    click 364 165
    expect 'edit=none notice=none drafts=1' "another contact closes the form and keeps the draft"
    sleep 0.5
    shotn 26-draft-kept
    click 565 680
    expect 'edit=open notice=none drafts=1' "Undo on that toast goes back to the form"
    stop_app

    # A card scrolled down does not carry over: each contact, and the form, starts at the top.
    start_app
    click 364 165
    sleep 0.5
    vi "move 560 30"; sleep 0.3
    ppm "$WORK/top.ppm"
    vi "move 800 400"; vi "scroll 5"; sleep 0.5
    click 364 301
    click 364 165
    sleep 0.5
    vi "move 560 30"; sleep 0.3
    ppm "$WORK/again.ppm"
    same='
a, b = img(sys.argv[1]), img(sys.argv[2])
sys.exit(0 if all(a[2](x, y) == b[2](x, y) for y in range(48, 620) for x in range(580, 1040, 2)) else 1)
'
    check "the next card starts at its top" pixels "$same" "$WORK/top.ppm" "$WORK/again.ppm"
    vi "move 800 400"; vi "scroll 5"; sleep 0.5
    chord ctrl e
    expect 'top=Form' "the form opens over a scrolled card"
    sleep 0.8
    ppm "$WORK/form.ppm"
    keys Escape
    chord ctrl e
    sleep 0.8
    ppm "$WORK/form2.ppm"
    check "the form starts at its top" pixels "$same" "$WORK/form.ppm" "$WORK/form2.ppm"
    stop_app
    exec 9>&-
fi

[ "$FAILS" = 0 ] && gsay "all $PASS checks passed" || { gsay "$FAILS failed, $PASS passed"; exit 1; }
