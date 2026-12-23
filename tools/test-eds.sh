#!/bin/bash
# A private Evolution Data Server for tests and experiments. Nothing here touches the user's own
# session, contacts, accounts or keyring.
#
# What it starts, all inside one scratch folder (/tmp/contacts-rig-XXXXXX, or under $TMPDIR):
#   - a D-Bus daemon from its own --config-file: its own socket, and no service folders but ours,
#     which name only the EDS source registry and address book factory (no prompter, no GOA, no keyring)
#   - EDS itself, started by that bus on first use, with HOME and XDG_* inside the scratch folder
#   - two Radicale CardDAV servers on 127.0.0.1: "open" (no login; a writable and a read-only book)
#     and "locked" (needs a password EDS does not have, so its book needs a sign-in)
#   - books: the local one (system-address-book, "Personal" in the app) with made-up cards and a photo
#     set, plus CardDAV books "dav" and "ro" on the open server and "locked" on the other
#
# Commands (the first line of `start` and `run` prints the bus address; they refuse the live one):
#   test-eds.sh check                  fail, naming what to install, unless every tool is present
#   test-eds.sh setup                  create the Radicale virtual environment (needs the network once)
#   test-eds.sh start [options]        start everything; prints the scratch folder on the last line
#       --local N   cards in the local book (default 12, plus 4 photo cards)
#       --photos N  the first N of the local cards carry a made-up picture (default 0)
#       --dav N     cards in the writable CardDAV book (default 12)
#       --ro N      cards in the read-only CardDAV book (default 3)
#       --proxy     point the "dav" book at a port nothing listens on yet (RIG_PROXY_PORT in ports.env); the
#                   test starts a forwarding proxy there that can refuse, delay or cut requests
#       --account   the account of the "dav" and "ro" books, river@example.test, is one of a fake Online
#                   Accounts (vendor/fake-goa.py, needs python3-gi); there is no "locked" book
#       --no-eds    leave out EDS's bus service files (EDS "not installed"); `ctl install-eds` adds them
#   test-eds.sh env DIR                the scratch folder's environment as VAR=value lines
#   test-eds.sh ctl DIR COMMAND        eds-stop (SIGTERM), eds-kill (SIGKILL), factory-kill, install-eds,
#                                      radicale-stop|radicale-start open|locked, pids
#   test-eds.sh ctl DIR attention true|false   the fake account needs a new sign-in (with --account)
#   test-eds.sh ctl DIR network up|down  tell EDS the network is up or down (a stand-in portal answers)
#   test-eds.sh ctl DIR exec PROGRAM ARGS...   run a program in a started rig's environment
#   test-eds.sh stop DIR               stop every process by pid and delete the scratch folder
#   test-eds.sh run [start options] -- PROGRAM ARGS...
#                                      start, run PROGRAM with the private environment, stop.
#                                      Example: test-eds.sh run -- busctl --user list
#   test-eds.sh test [cargo test args] the EDS crate's rig tests (each starts its own rig): the read tests one
#                                      at a time, then the write tests (WRITE_TEST_THREADS, default 6) side by side
#
# The scratch folder must be named contacts-rig-* and carry a marker file; every command checks that
# HOME and every XDG folder are inside it. Missing EDS, D-Bus, Python with gi or Radicale fails with
# what to install. The Radicale program is $RADICALE, else `radicale` on PATH, else the virtual
# environment that `setup` makes in ~/.cache/cosmic-ext-contacts/radicale-venv.
# RIG_NAME_DAV, RIG_NAME_RO and RIG_NAME_LOCKED rename the CardDAV books, for pictures in the documentation.
# KEEP=1 leaves the scratch folder after `stop` and `run` (the processes are still stopped).
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(dirname "$HERE")
REAL_HOME=$(getent passwd "$(id -u)" | cut -d: -f6)
REAL_UID=$(id -u)
LIBEXEC=/usr/libexec
VENV=${CONTACTS_RIG_VENV:-$REAL_HOME/.cache/cosmic-ext-contacts/radicale-venv}
MARKER=.contacts-rig-scratch

ts() { date +%H:%M:%S.%3N; }
say() { echo "$(ts) rig: $*" >&2; }
die() { echo "$(ts) rig: $*" >&2; exit 1; }

doc_mounted() { grep -q " /run/user/$REAL_UID/doc " /proc/self/mountinfo; }
# The Flatpak document portal's mount belongs to the live session; a lost mount breaks every Flatpak.
DOC_WAS_MOUNTED=0
doc_check() {
    if [ "$DOC_WAS_MOUNTED" = 1 ] && ! doc_mounted; then
        die "/run/user/$REAL_UID/doc is no longer mounted: stop and report this"
    fi
}
doc_note() { if doc_mounted; then DOC_WAS_MOUNTED=1; fi; }

radicale_bin() {
    if [ -n "${RADICALE:-}" ]; then echo "$RADICALE"; return; fi
    if command -v radicale >/dev/null 2>&1; then command -v radicale; return; fi
    if [ -x "$VENV/bin/radicale" ]; then echo "$VENV/bin/radicale"; return; fi
    return 1
}

check_tools() {
    local missing=0
    need() { echo "missing: $1. Install: $2" >&2; missing=1; }
    command -v dbus-daemon >/dev/null || need dbus-daemon "sudo apt install dbus-daemon"
    command -v busctl >/dev/null || need busctl "sudo apt install systemd"
    [ -x $LIBEXEC/evolution-source-registry ] || need evolution-source-registry "sudo apt install evolution-data-server"
    [ -x $LIBEXEC/evolution-addressbook-factory ] || need evolution-addressbook-factory "sudo apt install evolution-data-server"
    [ -x $LIBEXEC/evolution-addressbook-factory-subprocess ] || need evolution-addressbook-factory-subprocess "sudo apt install evolution-data-server"
    command -v python3 >/dev/null || need python3 "sudo apt install python3"
    python3 -I -c 'import gi' 2>/dev/null || need "python3 gi" "sudo apt install python3-gi gir1.2-glib-2.0"
    radicale_bin >/dev/null || need radicale "tools/test-eds.sh setup (or sudo apt install radicale)"
    command -v pgrep >/dev/null || need pgrep "sudo apt install procps"
    [ "$missing" = 0 ] || exit 1
}

cmd_setup() {
    command -v python3 >/dev/null || die "python3 is missing: sudo apt install python3 python3-venv"
    mkdir -p "$(dirname "$VENV")"
    [ -x "$VENV/bin/python" ] || python3 -m venv "$VENV"
    "$VENV/bin/pip" install -q radicale
    say "Radicale ready: $("$VENV/bin/radicale" --version 2>/dev/null)"
}

# ---------------------------------------------------------------------------------------------
# Scratch folder safety

scratch_ok() {
    local d=$1 real
    [ -n "$d" ] && [ -d "$d" ] || die "no scratch folder: '$d'"
    real=$(cd "$d" && pwd -P)
    case "$real" in
        */contacts-rig-??????*) ;;
        *) die "refusing: $real is not a contacts-rig-* folder" ;;
    esac
    [ -f "$real/$MARKER" ] || die "refusing: $real has no $MARKER"
    case "$REAL_HOME/" in
        "$real"/*) die "refusing: the scratch folder contains the real home" ;;
    esac
    [ "$real" != "$REAL_HOME" ] || die "refusing: the scratch folder is the real home"
    echo "$real"
}

# Prints the private environment, one VAR=value per line.
env_lines() {
    local d=$1
    cat <<EOF
EDS_RIG_DIR=$d
HOME=$d/home
XDG_CONFIG_HOME=$d/config
XDG_DATA_HOME=$d/data
XDG_CACHE_HOME=$d/cache
XDG_STATE_HOME=$d/state
XDG_RUNTIME_DIR=$d/run
TMPDIR=$d/tmp
DBUS_SESSION_BUS_ADDRESS=unix:path=$d/run/bus
DBUS_SYSTEM_BUS_ADDRESS=unix:path=$d/no-system-bus
GSETTINGS_BACKEND=memory
GIO_USE_VFS=local
GVFS_DISABLE_FUSE=1
NO_AT_BRIDGE=1
LANG=C.UTF-8
EOF
    # With network control, EDS asks the stand-in portal (rig-network.py) whether the network is up.
    [ -f "$d/net-state" ] && printf "GIO_USE_PORTALS=1\nGIO_USE_PROXY_RESOLVER=dummy\n"
    [ -f "$d/ports.env" ] && cat "$d/ports.env"
    true
}

# Stops if the private bus could be the live one or the folders are not scratch.
guard_env() {
    local d=$1 line k v
    while IFS= read -r line; do
        k=${line%%=*}; v=${line#*=}
        case "$k" in
            HOME|XDG_*|TMPDIR) case "$v" in "$d"/*) ;; *) die "refusing: $k=$v is outside the scratch folder" ;; esac ;;
        esac
    done < <(env_lines "$d")
    local bus="unix:path=$d/run/bus"
    case "$bus" in
        *"/run/user/"*) die "refusing: the bus address looks like the live one: $bus" ;;
    esac
    [ "$bus" != "${REAL_BUS:-}" ] || die "refusing: the bus address is the live one"
    [ "$d/home" != "$REAL_HOME" ] || die "refusing: HOME is the real home"
    say "bus $bus"
}

run_in_env() {
    local d=$1; shift
    local args=()
    while IFS= read -r line; do args+=("$line"); done < <(env_lines "$d")
    env -i PATH="$PATH" CARGO_HOME="${CARGO_HOME:-$REAL_HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$REAL_HOME/.rustup}" \
        "${args[@]}" "$@"
}

# ---------------------------------------------------------------------------------------------
# Processes

descendants() {
    local p kid
    for kid in $(pgrep -P "$1" 2>/dev/null || true); do
        echo "$kid"
        descendants "$kid"
    done
}

alive() { kill -0 "$1" 2>/dev/null; }

kill_pids() { # SIGNAL PID...
    local sig=$1; shift
    local p
    for p in "$@"; do kill "-$sig" "$p" 2>/dev/null || true; done
}

wait_gone() { # seconds PID...
    local limit=$1; shift
    local i p any
    for ((i = 0; i < limit * 20; i++)); do
        any=0
        for p in "$@"; do if alive "$p"; then any=1; fi; done
        [ "$any" = 0 ] && return 0
        sleep 0.05
    done
    return 1
}

pid_of() { cat "$1/pids/$2" 2>/dev/null || true; }

# The processes the bus started: the services that run-service recorded, and everything below them.
eds_pids() {
    local f p
    for f in "$1"/pids/evolution-*; do
        [ -f "$f" ] || continue
        p=$(cat "$f")
        if [ -n "$p" ] && alive "$p"; then
            echo "$p"
            descendants "$p"
        fi
    done
}

stop_eds() { # DIR SIGNAL
    local pids
    pids=$(eds_pids "$1")
    [ -n "$pids" ] || return 0
    # shellcheck disable=SC2086
    kill_pids "$2" $pids
    # shellcheck disable=SC2086
    wait_gone 10 $pids || { kill_pids KILL $pids; wait_gone 5 $pids || true; }
}

radicale_conf() { # DIR NAME PORT AUTH
    local d=$1 n=$2 port=$3 auth=$4
    mkdir -p "$d/radicale-$n"
    {
        echo "[server]"
        echo "hosts = 127.0.0.1:$port"
        echo "[auth]"
        if [ "$auth" = locked ]; then
            echo "type = htpasswd"
            echo "htpasswd_filename = $d/radicale-$n/users"
            echo "htpasswd_encryption = plain"
        else
            echo "type = none"
        fi
        echo "[rights]"
        echo "type = from_file"
        echo "file = $d/radicale-$n/rights"
        echo "[storage]"
        echo "filesystem_folder = $d/radicale-$n/data"
        echo "[logging]"
        echo "level = warning"
    } >"$d/radicale-$n/config"
}

start_radicale() { # DIR NAME
    local d=$1 n=$2 port bin
    port=$(grep "^RIG_RADICALE_${n^^}_PORT=" "$d/ports.env" | cut -d= -f2)
    bin=$(radicale_bin)
    nohup setsid env -i PATH="$PATH" HOME="$d/home" LANG=C.UTF-8 \
        "$bin" --config "$d/radicale-$n/config" >>"$d/radicale-$n/log" 2>&1 </dev/null &
    echo $! >"$d/pids/radicale-$n"
    local i
    for ((i = 0; i < 200; i++)); do
        if (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then return 0; fi
        sleep 0.05
    done
    die "radicale $n did not start; see $d/radicale-$n/log"
}

# The stand-in network monitor. `ctl DIR network up|down` changes the answer.
start_network() {
    local d=$1
    nohup setsid env -i PATH="$PATH" HOME="$d/home" XDG_RUNTIME_DIR="$d/run" LANG=C.UTF-8 \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$d/run/bus" \
        python3 -I "$HERE/rig-network.py" "$d/net-state" >>"$d/network.log" 2>&1 </dev/null &
    echo $! >"$d/pids/network"
    sleep 0.3
}

# Turns the "Rig account" source into the fake Online Accounts' account "rig_goa".
seed_account() { # SOURCES_DIR
    rm "$1/rig-locked.source" "$1/rig-locked-acct.source"
    printf '[Data Source]\nDisplayName=river@example.test\nEnabled=true\n\n[Collection]\nBackendName=none\nContactsEnabled=true\n\n[GNOME Online Accounts]\nAccountId=rig_goa\n' \
        >"$1/rig-acct.source"
}

start_goa() { # DIR
    local d=$1 i args=()
    while IFS= read -r line; do args+=("$line"); done < <(env_lines "$d")
    nohup setsid env -i PATH="$PATH" "${args[@]}" \
        python3 -I -W ignore "$REPO/vendor/fake-goa.py" rig_goa=Google >"$d/fake-goa.log" 2>&1 </dev/null &
    echo $! >"$d/pids/fake-goa"
    for ((i = 0; i < 100; i++)); do grep -q ready "$d/fake-goa.log" && return 0; sleep 0.05; done
    cat "$d/fake-goa.log" >&2
    die "the fake Online Accounts did not start"
}

free_port() { python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }

# ---------------------------------------------------------------------------------------------

source_dav() { # NAME DISPLAY PARENT PORT PATH METHOD USER
    cat >"$XDG_CONFIG_HOME/evolution/sources/$1.source" <<EOF
[Data Source]
DisplayName=$2
Enabled=true
Parent=$3

[Address Book]
BackendName=carddav

[Authentication]
Host=127.0.0.1
Port=$4
Method=$6
User=$7

[Security]
Method=none

[WebDAV Backend]
ResourcePath=$5

[Offline]
StaySynchronized=true

[Refresh]
Enabled=false
EOF
}

# The bus service files that let the bus start EDS on first use.
write_services() {
    local d=$1 svc name exe
    for svc in "Sources5 evolution-source-registry" "AddressBook10 evolution-addressbook-factory"; do
        name=${svc%% *}; exe=${svc##* }
        cat >"$d/services/org.gnome.evolution.dataserver.$name.service" <<EOF
[D-BUS Service]
Name=org.gnome.evolution.dataserver.$name
Exec=$d/bin/run-service $exe $LIBEXEC/$exe
EOF
    done
}

cmd_start() {
    local local_n=12 dav_n=12 ro_n=3 locked_n=1 no_eds=0 photos_n=0 proxy=0 account=0
    while [ $# -gt 0 ]; do
        case "$1" in
            --local) local_n=$2; shift 2 ;;
            --photos) photos_n=$2; shift 2 ;;
            --dav) dav_n=$2; shift 2 ;;
            --ro) ro_n=$2; shift 2 ;;
            --proxy) proxy=1; shift ;;
            --no-eds) no_eds=1; shift ;;
            --account) account=1; shift ;;
            *) die "unknown start option $1" ;;
        esac
    done
    check_tools
    doc_note
    local base=${TMPDIR:-/tmp}
    local d
    d=$(mktemp -d "$base/contacts-rig-XXXXXX")
    : >"$d/$MARKER"
    chmod 700 "$d"
    d=$(scratch_ok "$d")
    REAL_BUS=${DBUS_SESSION_BUS_ADDRESS:-}
    guard_env "$d"

    mkdir -p "$d"/{home,config/evolution/sources,data,cache,state,run,tmp,bin,services,pids}
    chmod 700 "$d/run"
    {
        echo "RIG_RADICALE_OPEN_PORT=$(free_port)"
        echo "RIG_RADICALE_LOCKED_PORT=$(free_port)"
        [ "$proxy" = 1 ] && echo "RIG_PROXY_PORT=$(free_port)"
        echo "RIG_LOCAL_CARDS=$((local_n + 4))"
        echo "RIG_DAV_CARDS=$dav_n"
        echo "RIG_RO_CARDS=$ro_n"
        echo "RIG_LOCKED_CARDS=$locked_n"
    } >"$d/ports.env"
    local open_port locked_port
    open_port=$(grep OPEN_PORT "$d/ports.env" | cut -d= -f2)
    locked_port=$(grep LOCKED_PORT "$d/ports.env" | cut -d= -f2)

    # Bus: its own socket and service folder.
    cat >"$d/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$d/run/bus</listen>
  <auth>EXTERNAL</auth>
  <servicedir>$d/services</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
    cat >"$d/bin/run-service" <<'EOF'
#!/bin/sh
# Records the pid, then becomes the service.
echo $$ > "$EDS_RIG_DIR/pids/$1"
shift
exec "$@"
EOF
    chmod +x "$d/bin/run-service"
    if [ "$no_eds" = 0 ]; then write_services "$d"; fi

    # Sources.
    export XDG_CONFIG_HOME=$d/config
    printf '[Data Source]\nDisplayName=Rig account\nEnabled=true\n' >"$d/config/evolution/sources/rig-acct.source"
    printf '[Data Source]\nDisplayName=%s\nEnabled=true\n' "${RIG_NAME_LOCKED:-Locked} account" >"$d/config/evolution/sources/rig-locked-acct.source"
    local dav_port=$open_port
    if [ "$proxy" = 1 ]; then dav_port=$(grep PROXY_PORT "$d/ports.env" | cut -d= -f2); fi
    source_dav rig-dav "${RIG_NAME_DAV:-Writable}" rig-acct "$dav_port" /u/book/ none ""
    source_dav rig-ro "${RIG_NAME_RO:-Read only}" rig-acct "$open_port" /u/ro/ none ""
    source_dav rig-locked "${RIG_NAME_LOCKED:-Locked}" rig-locked-acct "$locked_port" /u/book/ none ""

    [ "$account" = 0 ] || seed_account "$d/config/evolution/sources"

    # Radicale: the collections and their cards are written before the servers start.
    radicale_conf "$d" open "$open_port" open
    radicale_conf "$d" locked "$locked_port" locked
    printf '[ro]\nuser: .*\ncollection: u/ro\npermissions: Rr\n[all]\nuser: .*\ncollection: .*\npermissions: RrWw\n' >"$d/radicale-open/rights"
    printf '[all]\nuser: .+\ncollection: .*\npermissions: RrWw\n' >"$d/radicale-locked/rights"
    printf 'rigger:rigpass\n' >"$d/radicale-locked/users"
    local coll
    for coll in open/u/book open/u/ro locked/u/book; do
        mkdir -p "$d/radicale-${coll%%/*}/data/collection-root/${coll#*/}"
        printf '{"tag":"VADDRESSBOOK","D:displayname":"%s"}' "${coll##*/}" \
            >"$d/radicale-${coll%%/*}/data/collection-root/${coll#*/}/.Radicale.props"
    done
    python3 -I "$HERE/rig-cards.py" dav "$d/radicale-open/data/collection-root/u/book" "$dav_n" rig-dav
    python3 -I "$HERE/rig-cards.py" dav "$d/radicale-open/data/collection-root/u/ro" "$ro_n" rig-ro
    python3 -I "$HERE/rig-cards.py" dav "$d/radicale-locked/data/collection-root/u/book" "$locked_n" rig-locked

    echo up >"$d/net-state"

    # The bus, started with the private environment only.
    local args=()
    while IFS= read -r line; do args+=("$line"); done < <(env_lines "$d")
    nohup setsid env -i PATH="$PATH" "${args[@]}" \
        dbus-daemon --config-file="$d/bus.conf" --nofork --nopidfile >"$d/dbus-daemon.log" 2>&1 </dev/null &
    echo $! >"$d/pids/dbus-daemon"
    local i
    for ((i = 0; i < 100; i++)); do [ -S "$d/run/bus" ] && break; sleep 0.05; done
    [ -S "$d/run/bus" ] || die "the private bus did not start; see $d/dbus-daemon.log"

    start_radicale "$d" open
    start_radicale "$d" locked
    # Before EDS, so the registry finds the account it belongs to.
    [ "$account" = 0 ] || start_goa "$d"
    if [ "$no_eds" = 0 ]; then start_network "$d"; fi

    # Seed the local book; this also leaves EDS running (warm).
    if [ "$no_eds" = 0 ]; then
        run_in_env "$d" python3 -I "$HERE/rig-cards.py" local "$local_n" "$photos_n"
    fi
    doc_check
    say "started: local=$((local_n + 4)) dav=$dav_n ro=$ro_n locked=$locked_n"
    echo "$d"
}

cmd_ctl() {
    local d
    d=$(scratch_ok "$1"); shift
    case "$1" in
        eds-stop) stop_eds "$d" TERM ;;
        eds-kill) stop_eds "$d" KILL ;;
        factory-kill)
            local p
            p=$(pid_of "$d" evolution-addressbook-factory)
            if [ -n "$p" ] && alive "$p"; then
                local all="$p $(descendants "$p")"
                # shellcheck disable=SC2086
                kill_pids KILL $all
                # shellcheck disable=SC2086
                wait_gone 5 $all || true
            fi ;;
        radicale-stop)
            local p
            p=$(pid_of "$d" "radicale-$2")
            if [ -n "$p" ] && alive "$p"; then kill "$p"; wait_gone 5 "$p" || kill -KILL "$p"; fi ;;
        radicale-start) start_radicale "$d" "$2" ;;
        exec) shift; run_in_env "$d" "$@" ;;
        install-eds) write_services "$d" ;;
        network) echo "$2" >"$d/net-state" ;;
        attention)
            run_in_env "$d" busctl --user call org.gnome.OnlineAccounts /org/cosmic_ext/FakeGoa \
                org.cosmic_ext.FakeGoa SetAttention sb rig_goa "$2" >/dev/null ;;
        pids)
            local f
            for f in "$d"/pids/*; do echo "$(basename "$f") $(cat "$f")"; done
            eds_pids "$d" ;;
        *) die "unknown ctl command $1" ;;
    esac
}

cmd_stop() {
    local d
    d=$(scratch_ok "$1")
    local pids=() f p
    pids+=($(eds_pids "$d"))
    for f in "$d"/pids/*; do
        [ -f "$f" ] || continue
        p=$(cat "$f")
        [ -n "$p" ] && pids+=("$p")
    done
    pids+=($(eds_pids "$d"))
    if [ ${#pids[@]} -gt 0 ]; then
        kill_pids TERM "${pids[@]}"
        wait_gone 8 "${pids[@]}" || { kill_pids KILL "${pids[@]}"; wait_gone 5 "${pids[@]}" || true; }
    fi
    if [ "${KEEP:-0}" != 1 ]; then
        # scratch_ok has checked the name and the marker.
        rm -rf -- "$d"
    fi
    doc_check
}

cmd_run() {
    local start_args=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do start_args+=("$1"); shift; done
    [ "${1:-}" = -- ] || die "usage: run [start options] -- PROGRAM ARGS..."
    shift
    [ $# -gt 0 ] || die "no program given"
    local out d
    out=$(cmd_start "${start_args[@]}")
    d=$(echo "$out" | tail -n 1)
    trap 'cmd_stop "$d"' EXIT
    local rc=0
    run_in_env "$d" "$@" || rc=$?
    exit $rc
}

cmd_test() {
    check_tools
    cd "$REPO"
    # cargo and the rigs it starts keep the real HOME; every rig makes its own scratch folder.
    # The read tests measure timing and run one at a time; the write tests each have their own EDS
    # and run side by side.
    cargo test -p eds --features rig --test rig "$@" -- --test-threads=1
    cargo test -p eds --features rig --test write_rig "$@" -- --test-threads="${WRITE_TEST_THREADS:-6}"
    cargo test -p eds --features rig --test write_review "$@" -- --test-threads="${WRITE_TEST_THREADS:-6}"
}

case "${1:-}" in
    check) check_tools; say "all tools present" ;;
    setup) cmd_setup ;;
    start) shift; cmd_start "$@" ;;
    env) shift; d=$(scratch_ok "$1"); env_lines "$d" ;;
    ctl) shift; cmd_ctl "$@" ;;
    stop) shift; cmd_stop "$1" ;;
    run) shift; cmd_run "$@" ;;
    test) shift; cmd_test "$@" ;;
    *) sed -n '2,40p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
