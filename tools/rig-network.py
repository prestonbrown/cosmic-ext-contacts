"""A stand-in for the desktop portal's network monitor, on the rig's private bus only.

EDS asks the portal whether the network is up (GIO_USE_PORTALS=1). This answers from a state file
that holds "up" or "down", so a test can put EDS offline and bring it back without touching any
real network. Usage: rig-network.py STATE_FILE
"""
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

XML = """
<node>
  <interface name="org.freedesktop.portal.NetworkMonitor">
    <method name="GetAvailable"><arg type="b" direction="out"/></method>
    <method name="GetMetered"><arg type="b" direction="out"/></method>
    <method name="GetConnectivity"><arg type="u" direction="out"/></method>
    <method name="GetStatus"><arg type="a{sv}" direction="out"/></method>
    <method name="CanReach">
      <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="b" direction="out"/>
    </method>
    <signal name="changed"/>
    <property name="version" type="u" access="read"/>
  </interface>
</node>
"""

state_file = sys.argv[1]


def is_up():
    try:
        return open(state_file).read().strip() != "down"
    except OSError:
        return True


def status():
    up = is_up()
    return {
        "available": GLib.Variant("b", up),
        "metered": GLib.Variant("b", False),
        "connectivity": GLib.Variant("u", 4 if up else 1),
    }


def on_call(conn, sender, path, iface, method, params, invocation):
    up = is_up()
    if method == "GetAvailable":
        invocation.return_value(GLib.Variant("(b)", (up,)))
    elif method == "GetMetered":
        invocation.return_value(GLib.Variant("(b)", (False,)))
    elif method == "GetConnectivity":
        invocation.return_value(GLib.Variant("(u)", (4 if up else 1,)))
    elif method == "GetStatus":
        invocation.return_value(GLib.Variant("(a{sv})", (status(),)))
    elif method == "CanReach":
        invocation.return_value(GLib.Variant("(b)", (up,)))


def on_prop(conn, sender, path, iface, name):
    return GLib.Variant("u", 3) if name == "version" else None


last = [None]


def poll(conn):
    up = is_up()
    if last[0] is not None and up != last[0]:
        conn.emit_signal(None, "/org/freedesktop/portal/desktop",
                         "org.freedesktop.portal.NetworkMonitor", "changed", None)
    last[0] = up
    return True


def on_bus(conn, name):
    node = Gio.DBusNodeInfo.new_for_xml(XML)
    conn.register_object("/org/freedesktop/portal/desktop", node.interfaces[0], on_call, on_prop, None)
    GLib.timeout_add(50, poll, conn)


Gio.bus_own_name(Gio.BusType.SESSION, "org.freedesktop.portal.Desktop", Gio.BusNameOwnerFlags.NONE,
                 on_bus, None, None)
GLib.MainLoop().run()
