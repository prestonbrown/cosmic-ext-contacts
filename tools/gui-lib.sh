#!/bin/bash
# Shared by e2e.sh, screenshots.sh and speed-gate.sh: a private EDS, a virtual desktop (vdesk), the app inside
# both, and fake programs for every action. Nothing here touches the live desktop, session bus or contacts.
#
# Source it, then call gui_init. Everything it starts is stopped by pid in gui_cleanup (an EXIT trap).

GUI_HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
GUI_REPO=$(dirname "$GUI_HERE")
BIN=${BIN:-$GUI_REPO/target/release/cosmic-ext-contacts}
export VDESK_NAME=${VDESK_NAME:-contacts}

gts() { date +%H:%M:%S.%3N; }
gsay() { echo "$(gts) $*" >&2; }
gdie() { gsay "FAIL: $*"; exit 1; }

GUI_PIDS=()
RIG=""
VD_UP=0

gui_init() {
    command -v vdesk > /dev/null || gdie "vdesk is not installed"
    [ -x "$BIN" ] || gdie "build first: cargo build --release ($BIN)"
    WORK=$(mktemp -d "${TMPDIR:-/tmp}/contacts-gui.XXXXXX")
    trap gui_cleanup EXIT
    FAKES=$WORK/fakes
    mkdir -p "$FAKES"
    : > "$WORK/fake.log"
    # Every action opens one of these; each writes its arguments to fake.log.
    cat > "$FAKES/xdg-open" <<EOF
#!/bin/bash
echo "xdg-open \$*" >> "$WORK/fake.log"
EOF
    cat > "$FAKES/gnome-online-accounts-gtk" <<EOF
#!/bin/bash
echo "gnome-online-accounts-gtk \$*" >> "$WORK/fake.log"
EOF
    # xdg-mime answers for tel, sms and geo from FAKE_HANDLERS (default: none).
    cat > "$FAKES/xdg-mime" <<EOF
#!/bin/bash
scheme=\${3#x-scheme-handler/}
case " \${FAKE_HANDLERS:-} " in *" \$scheme "*) echo "fake-\$scheme.desktop" ;; esac
exit 0
EOF
    chmod +x "$FAKES"/*
}

gui_cleanup() {
    local p
    for p in "${GUI_PIDS[@]}"; do
        kill "$p" 2> /dev/null || true
    done
    for p in "${GUI_PIDS[@]}"; do
        for _ in $(seq 50); do kill -0 "$p" 2> /dev/null || break; sleep 0.1; done
        kill -9 "$p" 2> /dev/null || true
    done
    [ "$VD_UP" = 1 ] && vdesk stop > /dev/null 2>&1 || true
    [ -n "$RIG" ] && "$GUI_REPO/tools/test-eds.sh" stop "$RIG" > /dev/null 2>&1 || true
    [ -n "${WORK:-}" ] && rm -rf "$WORK"
}

rig_start() {
    [ -z "$RIG" ] || "$GUI_REPO/tools/test-eds.sh" stop "$RIG" > /dev/null 2>&1 || true
    local out
    out=$("$GUI_REPO/tools/test-eds.sh" start "$@" 2> "$WORK/rig.log") || { cat "$WORK/rig.log" >&2; gdie "the rig did not start"; }
    RIG=$(echo "$out" | tail -1)
    gsay "rig $RIG"
}

rig_stop() {
    [ -z "$RIG" ] || "$GUI_REPO/tools/test-eds.sh" stop "$RIG" > /dev/null 2>&1 || true
    RIG=""
}

vd_start() { # WxH [SCALE]: WxH is in device pixels
    vdesk start "$1" > /dev/null 2>&1 || gdie "vdesk did not start"
    VD_UP=1
    if [ -n "${2:-}" ] && [ "$2" != 1 ]; then
        vdesk sh swaymsg output HEADLESS-1 scale "$2" > /dev/null || gdie "could not set the scale"
    fi
    local env=$XDG_RUNTIME_DIR/vdesk-$VDESK_NAME/env
    SOCK=$XDG_RUNTIME_DIR/$(sed -n 's/^WAYLAND_DISPLAY=//p' "$env")
    [ -S "$SOCK" ] || gdie "no Wayland socket at $SOCK"
}

vd_stop() {
    vdesk stop > /dev/null 2>&1 || true
    VD_UP=0
}

# The rig's environment as arguments for `env -i`.
rig_env() { "$GUI_REPO/tools/test-eds.sh" env "$RIG"; }

# app_start LOGFILE [VAR=value...] -- [app arguments]: runs the app in the rig's environment inside vdesk, in the
# background. Sets APP_PID.
app_start() {
    local log=$1; shift
    local vars=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do vars+=("$1"); shift; done
    [ "${1:-}" = -- ] && shift
    local rigvars=()
    while IFS= read -r l; do rigvars+=("$l"); done < <(rig_env)
    env -i PATH="$FAKES:$PATH" "${rigvars[@]}" CONTACTS_TEST_MODE=1 CONTACTS_PROBE=1 WAYLAND_DISPLAY="$SOCK" \
        COSMIC_DISABLE_DIRECT_SCANOUT=1 "${vars[@]}" "$BIN" "$@" > "$log" 2>&1 &
    APP_PID=$!
    GUI_PIDS+=("$APP_PID")
}

# app_run_once [VAR=value...] -- args: the same, in the foreground (a second start for `show`).
app_run_once() {
    local vars=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do vars+=("$1"); shift; done
    [ "${1:-}" = -- ] && shift
    local rigvars=()
    while IFS= read -r l; do rigvars+=("$l"); done < <(rig_env)
    env -i PATH="$FAKES:$PATH" "${rigvars[@]}" CONTACTS_TEST_MODE=1 CONTACTS_PROBE=1 WAYLAND_DISPLAY="$SOCK" \
        "${vars[@]}" "$BIN" "$@"
}

app_alive() { kill -0 "$APP_PID" 2> /dev/null; }

# wait_for LOGFILE REGEX SECONDS: succeeds when a line matches.
wait_for() {
    local log=$1 re=$2 secs=${3:-20} i
    for i in $(seq $((secs * 10))); do
        grep -Eq -- "$re" "$log" && return 0
        sleep 0.1
    done
    return 1
}

# wait_state LOGFILE REGEX SECONDS: the newest state line must match.
wait_state() {
    local log=$1 re=$2 secs=${3:-20} i
    for i in $(seq $((secs * 10))); do
        grep ' state ' "$log" 2> /dev/null | tail -1 | grep -Eq -- "$re" && return 0
        sleep 0.1
    done
    return 1
}

# wait_window SECONDS: succeeds when the app's window has the keyboard. Keys sent before that are lost.
wait_window() {
    local i
    for i in $(seq $((${1:-20} * 10))); do
        vdesk sh swaymsg -t get_tree 2> /dev/null | python3 -I -c '
import json, sys
def focused(n):
    if n.get("focused"):
        return n
    for c in n.get("nodes", []) + n.get("floating_nodes", []):
        f = focused(c)
        if f:
            return f
n = focused(json.load(sys.stdin))
sys.exit(0 if n and n.get("app_id") == sys.argv[1] else 1)
' io.github.prestonbrown.cosmic_ext_contacts 2> /dev/null && return 0
        sleep 0.1
    done
    return 1
}

shot() { vdesk shot "$1" > /dev/null; }
