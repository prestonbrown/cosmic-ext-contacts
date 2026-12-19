#!/usr/bin/python3 -I
"""Made-up contacts for the private test EDS (tools/test-eds.sh).

  rig-cards.py dav DIR COUNT PREFIX   write COUNT .vcf files into a Radicale collection folder
  rig-cards.py dump BOOKUID           print every card of a book, sorted by UID (what EDS holds)
  rig-cards.py local COUNT            create COUNT cards plus the photo set in the local
                                      address book, over the bus named by DBUS_SESSION_BUS_ADDRESS

Every person is invented; addresses end in .test.
"""
import base64
import os
import sys

FIRST = ("Alder Bryn Corin Dara Elwin Fenna Garrick Hesper Isolde Jory Kestrel Lysa Marrow Nerys Orrin Perrin "
         "Quill Rowan Sable Tamsin Ulric Vesper Wren Xanthe Yarrow Zephyr Ansel Briar Caspian Delphine Emrys "
         "Fable Gwyn Hollis Ivo Juniper Kit Linnea Merrick").split()
LAST = ("Ashgrove Brindle Coppermill Dunmere Eastwick Fernsby Gladewater Hartsedge Ironbridge Juniperis "
        "Kettlewell Larkspur Moorcroft Nettlefold Oakhallow Pennywhistle Quarrington Ravensmoor Stonebrook "
        "Thistledown Underhill Valewood Wetherby Yarrowby Zindel Applegarth Bellweather Cobblestone "
        "Dewhurst Elderberry Foxglove Greenhalgh Hawksworth Inglenook Jessamine Knightley Lavender "
        "Mistral").split()
CATS = ("Book club", "Neighbors", "Chess", "Work")

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")


def card(prefix, i):
    first = FIRST[i % len(FIRST)]
    last = LAST[(i // len(FIRST) + i * 7) % len(LAST)]
    uid = "%s-%05d" % (prefix, i)
    lines = [
        "BEGIN:VCARD",
        "VERSION:3.0",
        "UID:" + uid,
        "FN:%s %s" % (first, last),
        "N:%s;%s;;;" % (last, first),
        "EMAIL;TYPE=INTERNET;TYPE=HOME:%s.%s%d@example.test" % (first.lower(), last.lower(), i),
        "TEL;TYPE=CELL:+1 555 %04d" % (i % 10000),
        "ORG:%s Works" % last,
        "CATEGORIES:" + CATS[i % len(CATS)],
        "NOTE:Made-up contact number %d." % i,
        "END:VCARD",
    ]
    return uid, "\r\n".join(lines) + "\r\n"


def photo_cards():
    inline = base64.b64encode(PNG).decode()
    return [
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:rig-photo-inline\r\nFN:Pixel Inline\r\nN:Inline;Pixel;;;\r\n"
        "PHOTO;ENCODING=b;TYPE=PNG:%s\r\nEND:VCARD\r\n" % inline,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:rig-photo-web\r\nFN:Pixel Web\r\nN:Web;Pixel;;;\r\n"
        "PHOTO;VALUE=uri:http://127.0.0.1:9/never-fetched.png\r\nEND:VCARD\r\n",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:rig-photo-outside\r\nFN:Pixel Outside\r\nN:Outside;Pixel;;;\r\n"
        "PHOTO;VALUE=uri:file:///etc/hostname\r\nEND:VCARD\r\n",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:rig-photo-none\r\nFN:Pixel None\r\nN:None;Pixel;;;\r\nEND:VCARD\r\n",
    ]


def dav(folder, count, prefix):
    os.makedirs(folder, exist_ok=True)
    for i in range(count):
        uid, text = card(prefix, i)
        with open(os.path.join(folder, uid + ".vcf"), "w", newline="") as f:
            f.write(text)


def local(count):
    import gi

    gi.require_version("Gio", "2.0")
    from gi.repository import Gio, GLib

    d = "org.gnome.evolution.dataserver."
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)

    def call(name, path, iface, method, args=None):
        return bus.call_sync(name, path, iface, method, args, None, 0, 120000, None).unpack()

    last = None
    for _ in range(100):
        try:
            path, name = call(d + "AddressBook10", "/org/gnome/evolution/dataserver/AddressBookFactory",
                              d + "AddressBookFactory", "OpenAddressBook", GLib.Variant("(s)", ("system-address-book",)))
            break
        except GLib.Error as e:
            last = e
            import time
            time.sleep(0.2)
    else:
        sys.exit("cannot open the local book: %s" % last)
    call(name, path, d + "AddressBook", "Open")
    cards = [card("rig-local", i)[1] for i in range(count)] + photo_cards()
    for start in range(0, len(cards), 500):
        call(name, path, d + "AddressBook", "CreateContacts",
             GLib.Variant("(asu)", (cards[start:start + 500], 0)))
    call(name, path, d + "AddressBook", "Close")


def dump(book):
    import gi

    gi.require_version("Gio", "2.0")
    from gi.repository import Gio, GLib

    d = "org.gnome.evolution.dataserver."
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)

    def call(name, path, iface, method, args=None):
        return bus.call_sync(name, path, iface, method, args, None, 0, 120000, None).unpack()

    path, name = call(d + "AddressBook10", "/org/gnome/evolution/dataserver/AddressBookFactory",
                      d + "AddressBookFactory", "OpenAddressBook", GLib.Variant("(s)", (book,)))
    call(name, path, d + "AddressBook", "Open")
    cards = call(name, path, d + "AddressBook", "GetContactList",
                 GLib.Variant("(s)", ('(contains "x-evolution-any-field" "")',)))[0]
    call(name, path, d + "AddressBook", "Close")
    for c in sorted(cards):
        sys.stdout.write(c.replace("\r", "") + "\f\n")


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "dav":
        dav(sys.argv[2], int(sys.argv[3]), sys.argv[4])
    elif len(sys.argv) == 3 and sys.argv[1] == "dump":
        dump(sys.argv[2])
    elif len(sys.argv) == 3 and sys.argv[1] == "local":
        local(int(sys.argv[2]))
    else:
        sys.exit(__doc__)
