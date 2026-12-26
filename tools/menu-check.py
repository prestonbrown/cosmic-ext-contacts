#!/usr/bin/env python3
"""The menu bar with pointer and keys: every menu that is asked for stays up, and every way to close one works.

usage: tools/menu-check.py [SHOTS_DIR]     needs a release build (or BIN) and ImageMagick
env:   N = how many menus to open for each check (60); VDESK_NAME
       ONLY=slide,choose,escape,context,outside runs only those checks
       NESTED=1 runs in cosmic-comp (COMP, /usr/bin/cosmic-comp) nested in vdesk, where the window does not fill the
       screen. Only there can a click land outside the window.

The app runs in vdesk against a private EDS with made-up contacts (tools/test-eds.sh). Whether a menu is up is read
from the app's Wayland log: its popup was created and not destroyed since.
"""
import os, re, shutil, subprocess, sys, tempfile, time

for v in ("WAYLAND_DISPLAY", "DISPLAY", "DBUS_SESSION_BUS_ADDRESS"):
    os.environ.pop(v, None)
os.environ.setdefault("VDESK_NAME", "contacts-menus")
NAME = os.environ["VDESK_NAME"]
HERE = os.path.dirname(os.path.abspath(__file__))
BIN = os.environ.get("BIN", f"{HERE}/../target/release/cosmic-ext-contacts")
SHOTS = sys.argv[1] if len(sys.argv) > 1 else None
N = int(os.environ.get("N", 60))
NESTED = bool(os.environ.get("NESTED"))
W, H = 1080, 720

# Positions in the window.
FILE, VIEW, ABOUT = (82, 23), (170, 23), (220, 383)
BOOK = (80, 223)          # an address book in the sidebar, which has a context menu
INSIDE = (600, 400)
OUTSIDE = (700, 560)      # nested only: past the window's corner
TOGGLE = (32, 23)         # nested only: the window is narrow, and this shows the sidebar
# Where the nested compositor puts the window's corner, and the window's size there.
AT, SIZE = ((0, 0), (W, H))
NESTED_AT, NESTED_SIZE = (180, 90), (720, 480)
if NESTED:
    AT, SIZE = NESTED_AT, NESTED_SIZE

work = tempfile.mkdtemp(prefix="contacts-menus.")
app = None
procs, failures, rig = [], [], []


def log(msg):
    print(time.strftime("%H:%M:%S"), msg, file=sys.stderr, flush=True)


def check(cond, what):
    log(("ok   " if cond else "FAIL ") + what)
    if not cond:
        failures.append(what)


def vdesk(*a):
    return subprocess.run(["vdesk", *a], capture_output=True, text=True)


def cleanup():
    if failures and os.path.exists(f"{work}/app.log"):
        lines = [l for l in open(f"{work}/app.log", errors="replace") if not l.startswith("[")]
        print("".join(lines[-20:]), file=sys.stderr)
    for p in reversed(procs):
        p.kill()
        p.wait()
    if os.environ.get("KEEP_LOG"):
        shutil.copy(f"{work}/app.log", os.environ["KEEP_LOG"])
    vdesk("stop")
    for r in rig:
        subprocess.run([f"{HERE}/test-eds.sh", "stop", r], capture_output=True)
    shutil.rmtree(work, ignore_errors=True)


class Pointer:
    """The virtual pointer and keys, in the window's own coordinates."""

    def __init__(self, sock):
        self.p = subprocess.Popen(["python3", "-I", f"{HERE}/vinput.py", sock, str(W), str(H)], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        procs.append(self.p)
        time.sleep(1.0)

    def send(self, line):
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()
        assert self.p.stdout.readline().strip() == "done"

    def move(self, at):
        self.send(f"move {at[0] + AT[0]} {at[1] + AT[1]}")

    def click(self, at, button=None):
        # A compositor can send the first motion after a popup with the old position.
        self.move((at[0] + 1, at[1]))
        self.move(at)
        time.sleep(0.1)
        if button == "right":
            self.send("rightclick")
        else:
            self.send("down")
            time.sleep(0.06)
            self.send("up")
        time.sleep(0.25)

    def escape(self):
        self.send("key esc")
        time.sleep(0.25)


def popups():
    return re.findall(r"get_popup\(new id xdg_popup|-> xdg_popup[#@]\d+\.destroy|xdg_popup[#@]\d+\.popup_done",
                      open(f"{work}/app.log", errors="replace").read())


def menu_up():
    time.sleep(0.2)
    events = popups()
    return bool(events) and events[-1].startswith("get_popup")


def content(name):
    """A picture of the window below its header."""
    path = f"{SHOTS or work}/{name}.png"
    os.makedirs(os.path.dirname(path), exist_ok=True)
    time.sleep(0.6)
    vdesk("shot", path)
    crop = f"{SIZE[0] - 20}x{SIZE[1] - 80}+{AT[0] + 10}+{AT[1] + 60}"
    subprocess.run(["magick", path, "-crop", crop, "+repage", f"{path}.crop.png"], check=True)
    return f"{path}.crop.png"


def picture(name):
    if SHOTS:
        os.makedirs(SHOTS, exist_ok=True)
        time.sleep(0.4)
        vdesk("shot", f"{SHOTS}/{name}.png")


def differ(a, b):
    out = subprocess.run(["compare", "-fuzz", "3%", "-metric", "AE", a, b, "null:"], capture_output=True, text=True).stderr
    return float(out.split()[0]) > 2000


def slide(w):
    w.click(FILE)
    missed = 0
    for i in range(N):
        w.move(FILE if i % 2 else VIEW)
        missed += not menu_up()
    check(missed == 0, f"sliding along the open menu bar shows each menu ({missed} of {N} missing)")
    w.click(INSIDE)
    check(not menu_up(), "a click in the window closes the menu")


def choose(w):
    missed = 0
    for _ in range(N):
        w.click(VIEW)
        if menu_up():
            w.click(ABOUT)
            time.sleep(0.3)
        else:
            missed += 1
        w.escape()
        w.escape()
    check(missed == 0, f"a menu opens after an entry was chosen ({missed} of {N} missing)")


def double(w):
    """Two clicks on an entry: the second can reach the menu while it closes."""
    for i in range(N):
        w.click(VIEW)
        w.move(ABOUT)
        # Both clicks in one go, or the second comes too late to find the menu.
        for step in ("down", "up", "down", "up", "wait 0.3"):
            w.send(step)
        if app.poll() is not None:
            break
        w.escape()
        w.escape()
    check(app.poll() is None, f"the app survives a double click on an entry ({i + 1} of {N} tried)")


def escape(w):
    missed = left = 0
    for i in range(N):
        w.click(FILE if i % 2 else VIEW)
        missed += not menu_up()
        if i == 1:
            picture("menu-open")
        w.escape()
        left += menu_up()
        if i == 1:
            picture("menu-after-escape")
    check(missed == 0, f"a menu opens after Escape closed one ({missed} of {N} missing)")
    check(left == 0, f"Escape closes the menu ({left} of {N} left open)")
    w.click(VIEW)
    w.click(ABOUT)
    w.move(INSIDE)
    drawer = content("drawer")
    w.click(FILE)
    w.escape()
    w.move(INSIDE)
    after = content("drawer-after-menu")
    check(not menu_up() and not differ(drawer, after), "Escape with a menu open leaves the drawer behind it open")
    w.escape()
    check(differ(after, content("drawer-closed")), "the next Escape closes the drawer")


def context(w):
    missed = left = 0
    if NESTED:
        w.click(TOGGLE)
        time.sleep(0.5)
    for i in range(N):
        w.click(BOOK, "right")
        missed += not menu_up()
        if i == 1:
            picture("context-menu")
        w.escape()
        left += menu_up()
    check(missed == 0, f"a context menu opens after Escape closed one ({missed} of {N} missing)")
    check(left == 0, f"Escape closes the context menu ({left} of {N} left open)")
    w.click(VIEW)
    check(menu_up(), "the menu bar opens after a context menu was closed")
    w.escape()


def outside(w):
    unasked = missed = done = 0
    for i in range(N):
        w.click(FILE if i % 2 else VIEW)
        missed += not menu_up()
        before = popups().count("get_popup(new id xdg_popup")
        w.click(OUTSIDE)
        done += any("popup_done" in e for e in popups()[-2:])
        w.move(VIEW)
        w.move(FILE)
        time.sleep(0.2)
        unasked += popups().count("get_popup(new id xdg_popup") != before
    check(done == N, f"the compositor closes the menu for a click outside the window ({done} of {N})")
    check(missed == 0, f"a menu opens after such a click ({missed} of {N} missing)")
    check(unasked == 0, f"no menu opens by itself under the pointer after such a click ({unasked} of {N})")


def nested(env, outer):
    """Starts cosmic-comp inside vdesk with folders of its own; returns the socket of the nested display."""
    for d in ("run", "state", "cache", "share", "comp"):
        os.makedirs(f"{work}/{d}")
    os.chmod(f"{work}/run", 0o700)
    env = {**env, "HOME": f"{work}/comp", "XDG_CONFIG_HOME": f"{work}/comp", "XDG_RUNTIME_DIR": f"{work}/run",
           "XDG_STATE_HOME": f"{work}/state", "XDG_CACHE_HOME": f"{work}/cache", "XDG_DATA_HOME": f"{work}/share",
           "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={work}/none", "WAYLAND_DISPLAY": outer, "COSMIC_BACKEND": "winit"}
    comp = subprocess.Popen([os.environ.get("COMP", "/usr/bin/cosmic-comp")], stdout=open(f"{work}/comp.log", "w"),
                            stderr=subprocess.STDOUT, env=env)
    procs.append(comp)
    for _ in range(100):
        names = [f for f in os.listdir(f"{work}/run") if re.fullmatch(r"wayland-\d+", f)]
        if names:
            time.sleep(2)
            return f"{work}/run/{names[0]}"
        time.sleep(0.1)
    sys.exit("cosmic-comp did not start: " + open(f"{work}/comp.log").read()[-500:])


def main():
    global app
    eds = f"{HERE}/test-eds.sh"
    out = subprocess.run([eds, "start", "--account", "--local", "10", "--dav", "5", "--ro", "2"], capture_output=True, text=True)
    if out.returncode != 0:
        sys.exit("the private EDS did not start: " + out.stderr[-800:])
    r = out.stdout.split()[-1]
    rig.append(r)
    env = dict(l.split("=", 1) for l in subprocess.run([eds, "env", r], capture_output=True, text=True,
                                                       check=True).stdout.splitlines() if "=" in l)
    mode = f"{r}/config/cosmic/com.system76.CosmicTheme.Mode/v1"
    os.makedirs(mode, exist_ok=True)
    open(f"{mode}/is_dark", "w").write("true")
    fakes = f"{work}/fakes"
    os.makedirs(fakes)
    for f in ("xdg-open", "xdg-mime", "gnome-online-accounts-gtk"):
        open(f"{fakes}/{f}", "w").write("#!/bin/sh\nexit 0\n")
        os.chmod(f"{fakes}/{f}", 0o755)
    if vdesk("start", f"{W}x{H}").returncode != 0:
        sys.exit("vdesk did not start")
    run = os.environ["XDG_RUNTIME_DIR"]
    venv = dict(l.split("=", 1) for l in open(f"{run}/vdesk-{NAME}/env").read().splitlines() if "=" in l)
    outer = f"{run}/{venv['WAYLAND_DISPLAY']}"
    w = Pointer(outer)
    sock = outer
    if NESTED:
        sock = nested({"PATH": os.environ["PATH"], "LANG": "en_US.UTF-8",
                       "DBUS_SESSION_BUS_ADDRESS": venv["DBUS_SESSION_BUS_ADDRESS"]}, outer)
    env = {**env, "PATH": f"{fakes}:{os.environ['PATH']}", "WAYLAND_DISPLAY": sock, "CONTACTS_TEST_MODE": "1",
           "CONTACTS_PROBE": "1", "COSMIC_DISABLE_DIRECT_SCANOUT": "1", "WAYLAND_DEBUG": "1"}
    if NESTED:
        env["XDG_CURRENT_DESKTOP"] = "COSMIC"
    app = subprocess.Popen([BIN], env=env, stdout=open(f"{work}/app.log", "w"), stderr=subprocess.STDOUT)
    procs.append(app)
    for _ in range(300):
        if re.search(r" state .*view=rows", open(f"{work}/app.log", errors="replace").read()):
            break
        time.sleep(0.1)
    else:
        sys.exit("the list never showed")
    picture("window")
    if os.environ.get("EXPLORE"):
        if NESTED:
            w.click(TOGGLE)
        w.click(BOOK, "right")
        picture("explore")
        return
    only = os.environ.get("ONLY")
    for step in (slide, choose, double, escape, context) + ((outside,) if NESTED else ()):
        if not only or step.__name__ in only.split(","):
            step(w)
    check(app.poll() is None, "the app is still up")


if __name__ == "__main__":
    try:
        main()
    finally:
        cleanup()
    if failures:
        print(f"{len(failures)} check(s) failed", file=sys.stderr)
        sys.exit(1)
    print("menu-check: ok", file=sys.stderr)
