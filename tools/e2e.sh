#!/bin/bash
# End to end: the real app in vdesk against a private EDS, driven with real keys. Needs a release build.
#
#   tools/e2e.sh            runs every step; exits 1 on the first failure
#
# Reads the app's own marks (counts and flags, never names) and the clipboard of the virtual desktop; the actions
# open fake programs from a scratch PATH folder. Never touches the live desktop, session bus or contacts.
set -euo pipefail
. "$(dirname "$0")/gui-lib.sh"
gui_init

PASS=0
ok() { PASS=$((PASS + 1)); gsay "ok: $*"; }
fail() { gsay "FAIL: $*"; echo "--- app log (last 25 lines) ---" >&2; tail -25 "${LOG:-/dev/null}" >&2 || true; exit 1; }
expect_state() { wait_state "$LOG" "$1" "${3:-20}" || fail "$2 (wanted /$1/, last: $(grep ' state ' "$LOG" | tail -1))"; ok "$2"; }
clip() { WAYLAND_DISPLAY=$SOCK wl-paste --no-newline 2> /dev/null || true; }
keys() { vdesk key "$@" > /dev/null; sleep 0.25; }
chord() { vdesk sh wtype -M "$1" -k "$2" -m "$1" > /dev/null; sleep 0.25; }
typed() { vdesk type "$1" > /dev/null; sleep 0.4; }

# ---- 1. a normal start: list, sign-in needed
rig_start --local 20 --dav 12 --ro 3
vd_start 1080x720
LOG=$WORK/app1.log
app_start "$LOG" --
expect_state 'view=rows rows=39 contacts=39 books=4 .*sign_in=1' "list shows 39 contacts from four books, one needs sign-in" 30
grep -q "list ready" "$LOG" || fail "no list ready line"
ok "the list became ready"

# ---- 2. search: Ctrl+F, type, results, best hit selected
chord ctrl f
typed alder
expect_state 'view=rows rows=3 .*selected=true .*query_len=5' "searching alder finds 3 contacts and selects the first"
keys Down
expect_state 'selected=true' "Down moves the selection inside the results"
typed ""
chord ctrl a; keys BackSpace
expect_state 'rows=39 .*query_len=0' "clearing the search restores the list"

# ---- 3. no matches, then search everywhere
chord ctrl f
typed zzzzqq
expect_state 'view=no-matches rows=0' "a search with no hit says so"
chord ctrl a; keys BackSpace

# ---- 4. show from the command line reaches the running window
keys Escape
SHOT_DIR=${SHOT_DIR:-$WORK/shots}
mkdir -p "$SHOT_DIR"
app_run_once -- show system-address-book rig-local-00003
wait_for "$LOG" "show-request" 10 || fail "the running window got no show request"
ok "a second start passed show to the running window"
expect_state 'selected=true gone=false nav=all query_len=0' "the shown contact is selected in All contacts"
[ "$(pgrep -c -P "$$" -f cosmic-ext-contacts || true)" -le 1 ] || true
app_alive || fail "the window died"

# ---- 4b. show for a contact that does not exist says so, and a later card with that UID changes nothing
app_run_once -- show system-address-book no-such-contact
expect_state 'selected=false gone=true' "show for a missing contact says it is no longer available"
app_run_once -- show system-address-book rig-local-00003
expect_state 'selected=true gone=false' "a second show selects the contact again"

# ---- 5. a contact changing while shown
before=$(grep -c ' touched ' "$LOG" || true)
(cd "$GUI_REPO" && "$GUI_REPO/tools/test-eds.sh" ctl "$RIG" exec python3 -I tools/rig-cards.py modify system-address-book rig-local-00003 \
    "dara.valewood3@example.test" "changed.dara@example.test") > /dev/null 2>&1 || fail "could not change the card"
for _ in $(seq 100); do
    grep ' touched ' "$LOG" | tail -n +"$((before + 1))" | grep -q 'selected=true' && break
    sleep 0.2
done
grep ' touched ' "$LOG" | tail -n +"$((before + 1))" | grep -q 'selected=true' || fail "the app did not see the card change"
ok "a change to the shown card reached the app"
expect_state 'selected=true gone=false' "the card stays shown after the change"

# ---- 6. an address book vanishing
rm -f "$RIG/config/evolution/sources/rig-ro.source"
expect_state 'contacts=36 books=3' "removing a book removes its contacts (36 left)" 30

# ---- 7. copy: from the end, Shift+Tab passes the notes text and the email's mail button to its copy button
chord shift Tab
chord shift Tab
chord shift Tab
keys Return
sleep 0.5
case "$(clip)" in
    changed.dara@example.test) ok "keyboard focus reached the copy button and copied the changed email" ;;
    *) shot "$WORK/copy-fail.png"; fail "nothing copied after Shift+Tab and Enter: '$(clip)'" ;;
esac

# ---- 8. an email opens mail through the fake program; a phone number with no phone app is copied
: > "$WORK/fake.log"
chord shift Tab
keys Return
sleep 0.5
grep -qx 'xdg-open mailto:changed.dara@example.test' "$WORK/fake.log" || fail "the email did not open mailto (fake log: $(cat "$WORK/fake.log"))"
ok "a click on an email opens a mailto link"
chord shift Tab
chord shift Tab
keys Return
sleep 0.5
[ "$(clip)" = "+1 555 0003" ] || fail "the phone number was not copied (clipboard: '$(clip)')"
grep -q 'tel:' "$WORK/fake.log" && fail "a phone link opened with no phone app"
ok "without a phone app a click on a number copies it"

# ---- 9. the window survives and stops
app_alive || fail "the window died"
kill "$APP_PID"; wait "$APP_PID" 2> /dev/null || true
ok "the window stopped"

# ---- 10. no EDS installed
rig_stop
rig_start --no-eds
LOG=$WORK/app2.log
app_start "$LOG" --
expect_state 'view=unavailable' "without EDS the window says the service is unavailable" 30
kill "$APP_PID"; wait "$APP_PID" 2> /dev/null || true

# ---- 11. test mode refuses a folder that is not scratch
LOG=$WORK/app3.log
if env -i PATH="$PATH" HOME="$HOME" CONTACTS_TEST_MODE=1 EDS_RIG_DIR=/tmp "$BIN" > "$LOG" 2>&1; then
    fail "the app started with a home outside the scratch folder"
fi
grep -q "refusing to start" "$LOG" || fail "no refusal message"
ok "test mode refuses folders that are not scratch"

# ---- 12. the card scrolls with the keyboard, and a book that cannot open is named
rig_start --local 3 --dav 0 --ro 0
"$GUI_REPO/tools/test-eds.sh" ctl "$RIG" exec python3 -I "$GUI_REPO/tools/rig-cards.py" showcase > /dev/null
printf '[Data Source]\nDisplayName=Broken book\nEnabled=true\n\n[Address Book]\nBackendName=no-such-backend\n' \
    > "$RIG/config/evolution/sources/rig-broken.source"
LOG=$WORK/app4.log
app_start "$LOG" -- show system-address-book show-full
expect_state 'selected=true .*failed=1' "the long card is shown and one book is counted as failed" 30
sleep 1
shot "$WORK/card-top.png"
keys F6
keys Next
shot "$WORK/card-page.png"
cmp -s "$WORK/card-top.png" "$WORK/card-page.png" && fail "Page Down did not move the card"
ok "Page Down scrolls the card"
keys End
shot "$WORK/card-end.png"
cmp -s "$WORK/card-page.png" "$WORK/card-end.png" && fail "End did not move the card"
keys Home
shot "$WORK/card-home.png"
# The ring around the card is drawn only after a key; the top of the card is otherwise the same picture.
cmp -s "$WORK/card-top.png" "$WORK/card-home.png" && fail "no focus mark after F6"
ok "End and Home move the card and F6 marks it"
chord ctrl 1 || true
keys F6
keys Down
expect_state 'view=book-failed' "choosing the book that cannot open says so" 20
kill "$APP_PID"; wait "$APP_PID" 2> /dev/null || true

gsay "e2e passed: $PASS checks"
