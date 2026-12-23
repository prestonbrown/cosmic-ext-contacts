#!/usr/bin/env python3
"""A stand-in for GNOME Online Accounts on a private test bus. It holds made-up accounts and no secrets.

  fake-goa.py ID=PROVIDER_NAME...   (an ID is letters, digits and _)

It owns org.gnome.OnlineAccounts on the session bus and serves one Account object per argument, plus:

  /org/cosmic_ext/FakeGoa org.cosmic_ext.FakeGoa
    SetAttention(id, needed)   sets the account's AttentionNeeded
    Add(id, provider_name)     adds an account
    Remove(id)                 removes it

ACCOUNT_NAME in the environment names the accounts' user. It refuses to run on a bus under /run/user, where the real service lives.
"""

import os
import sys

from gi.repository import Gio, GLib

NAME = "org.gnome.OnlineAccounts"
ROOT = "/org/gnome/OnlineAccounts"
ACCOUNT = "org.gnome.OnlineAccounts.Account"
IDENTITY = os.environ.get("ACCOUNT_NAME") or "river@example.test"
MANAGER = "org.freedesktop.DBus.ObjectManager"

XML = """
<node>
  <interface name="org.freedesktop.DBus.ObjectManager">
    <method name="GetManagedObjects">
      <arg type="a{oa{sa{sv}}}" direction="out"/>
    </method>
    <signal name="InterfacesAdded"><arg type="o"/><arg type="a{sa{sv}}"/></signal>
    <signal name="InterfacesRemoved"><arg type="o"/><arg type="as"/></signal>
  </interface>
  <interface name="org.gnome.OnlineAccounts.Account">
    <property name="ProviderType" type="s" access="read"/>
    <property name="ProviderName" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="PresentationIdentity" type="s" access="read"/>
    <property name="Identity" type="s" access="read"/>
    <property name="IsLocked" type="b" access="read"/>
    <property name="IsTemporary" type="b" access="read"/>
    <property name="AttentionNeeded" type="b" access="read"/>
    <property name="CalendarDisabled" type="b" access="readwrite"/>
  </interface>
  <interface name="org.cosmic_ext.FakeGoa">
    <method name="SetAttention"><arg type="s" direction="in"/><arg type="b" direction="in"/></method>
    <method name="Add"><arg type="s" direction="in"/><arg type="s" direction="in"/></method>
    <method name="Remove"><arg type="s" direction="in"/></method>
  </interface>
</node>
"""

address = os.environ.get("DBUS_SESSION_BUS_ADDRESS", "")
if not address or "/run/user/" in address:
    sys.exit("fake-goa: refusing to run outside a private bus")

node = Gio.DBusNodeInfo.new_for_xml(XML)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
accounts = {}  # id -> {"name", "attention", "registration"}


def path(ident):
    return f"{ROOT}/Accounts/{ident}"


def properties(ident):
    a = accounts[ident]
    text = lambda v: GLib.Variant("s", v)
    flag = lambda v: GLib.Variant("b", v)
    return {
        "ProviderType": text("fake"),
        "ProviderName": text(a["name"]),
        "Id": text(ident),
        "PresentationIdentity": text(IDENTITY),
        "Identity": text(IDENTITY),
        "IsLocked": flag(False),
        "IsTemporary": flag(False),
        "AttentionNeeded": flag(a["attention"]),
        "CalendarDisabled": flag(False),
    }


def emit(object_path, interface, signal, args):
    bus.emit_signal(None, object_path, interface, signal, args)


def get_property(_conn, _sender, object_path, _iface, key):
    return properties(object_path.rsplit("/", 1)[1])[key]


def add(ident, name):
    accounts[ident] = {"name": name, "attention": False}
    accounts[ident]["registration"] = bus.register_object(path(ident), node.lookup_interface(ACCOUNT), None, get_property, None)
    emit(ROOT, MANAGER, "InterfacesAdded", GLib.Variant("(oa{sa{sv}})", (path(ident), {ACCOUNT: properties(ident)})))


def remove(ident):
    bus.unregister_object(accounts.pop(ident)["registration"])
    emit(ROOT, MANAGER, "InterfacesRemoved", GLib.Variant("(oas)", (path(ident), [ACCOUNT])))


def set_attention(ident, needed):
    accounts[ident]["attention"] = needed
    changed = {"AttentionNeeded": GLib.Variant("b", needed)}
    emit(path(ident), "org.freedesktop.DBus.Properties", "PropertiesChanged", GLib.Variant("(sa{sv}as)", (ACCOUNT, changed, [])))


def on_call(_conn, _sender, _path, _iface, method, params, invocation):
    args = params.unpack()
    if method == "GetManagedObjects":
        objects = {path(i): {ACCOUNT: properties(i)} for i in accounts}
        invocation.return_value(GLib.Variant("(a{oa{sa{sv}}})", (objects,)))
        return
    {"SetAttention": set_attention, "Add": add, "Remove": remove}[method](*args)
    invocation.return_value(None)


bus.register_object(ROOT, node.lookup_interface(MANAGER), on_call, None, None)
bus.register_object("/org/cosmic_ext/FakeGoa", node.lookup_interface("org.cosmic_ext.FakeGoa"), on_call, None, None)
for argument in sys.argv[1:]:
    add(*argument.split("=", 1))
loop = GLib.MainLoop()
Gio.bus_own_name_on_connection(bus, NAME, Gio.BusNameOwnerFlags.NONE, lambda *_: print("fake-goa: ready", flush=True), lambda *_: loop.quit())
loop.run()
