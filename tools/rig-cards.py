#!/usr/bin/python3 -I
"""Made-up contacts for the private test EDS (tools/test-eds.sh).

  rig-cards.py dav DIR COUNT PREFIX   write COUNT .vcf files into a Radicale collection folder
  rig-cards.py dump BOOKUID           print every card of a book, sorted by UID (what EDS holds)
  rig-cards.py local COUNT [PHOTOS]   create COUNT cards plus the photo set in the local
                                      address book, over the bus named by DBUS_SESSION_BUS_ADDRESS;
                                      the first PHOTOS of the COUNT cards carry a made-up picture
  rig-cards.py showcase               add people in many alphabets and the odd kinds of card (list, group,
                                      company, no name, one very long card) to the local book
  rig-cards.py modify BOOKUID UID OLD NEW
                                      replace the text OLD with NEW in one card of a book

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


def picture(i):
    """A 96 px square PNG whose colors depend on i."""
    import struct
    import zlib

    w = 96
    r, g, b = (i * 53) % 200 + 40, (i * 97) % 200 + 40, (i * 29) % 200 + 40
    rows = []
    for y in range(w):
        row = bytearray([0])
        for x in range(w):
            inside = (x - 48) ** 2 + (y - 40) ** 2 < 18 ** 2 or (x - 48) ** 2 / 2.2 + (y - 100) ** 2 < 40 ** 2
            row += bytes((230, 190, 160) if inside else (r, g, b))
        rows.append(bytes(row))

    def chunk(kind, data):
        c = struct.pack(">I", len(data)) + kind + data
        return c + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, w, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows), 6)) + chunk(b"IEND", b""))


def with_photo(text, i):
    data = base64.b64encode(picture(i)).decode()
    return text.replace("END:VCARD", "PHOTO;ENCODING=b;TYPE=PNG:%s\r\nEND:VCARD" % data)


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


def create_in_local(make_cards):
    """Opens the local address book over the bus named by DBUS_SESSION_BUS_ADDRESS and creates make_cards()."""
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
    cards = make_cards()
    for start in range(0, len(cards), 500):
        call(name, path, d + "AddressBook", "CreateContacts",
             GLib.Variant("(asu)", (cards[start:start + 500], 0)))
    call(name, path, d + "AddressBook", "Close")


def local(count, photos=0):
    def make():
        if count == 0:
            return []
        cards = [card("rig-local", i)[1] for i in range(count)]
        return [with_photo(c, i) if i < photos else c for i, c in enumerate(cards)] + photo_cards()

    create_in_local(make)


def vcard(*lines):
    return "\r\n".join(("BEGIN:VCARD", "VERSION:3.0") + lines + ("END:VCARD",)) + "\r\n"


def showcase_cards():
    """People in several alphabets, and the odd kinds of card: a long full card, a list, a group, a company."""
    people = [
        ("show-ru", "Анастасия Волкова", "Волкова;Анастасия;;;", "Вега Технологии"),
        ("show-zh", "李小龙", "李;小龙;;;", "星河科技"),
        ("show-ar", "ليلى الحسن", "الحسن;ليلى;;;", "شركة النخيل"),
        ("show-el", "Αθηνά Παπαδοπούλου", "Παπαδοπούλου;Αθηνά;;;", "Εταιρεία Ελιά"),
        ("show-ja", "山田 花子", "山田;花子;;;", "桜デザイン"),
        ("show-he", "נועה כהן", "כהן;נועה;;;", "חברת הזית"),
        ("show-hi", "प्रिया शर्मा", "शर्मा;प्रिया;;;", "कमल सॉफ्टवेयर"),
        ("show-ko", "김민준", "김;민준;;;", "별빛 연구소"),
        ("show-th", "สมชาย ใจดี", "ใจดี;สมชาย;;;", "บริษัท ดอกไม้"),
        ("show-fr", "Élodie Brûlé-Lefèvre", "Brûlé-Lefèvre;Élodie;;;", "Atelier Étoile"),
    ]
    cards = []
    for uid, fn, n, org in people:
        cards.append(vcard("UID:" + uid, "FN:" + fn, "N:" + n, "ORG:" + org, "EMAIL;TYPE=WORK:%s@example.test" % uid,
                           "TEL;TYPE=CELL:+1 555 01%02d" % len(cards)))
    cards.append(vcard(
        "UID:show-full", "FN:Dr. Maximiliana Featherstonehaugh-Ravenscroft III", "N:Featherstonehaugh-Ravenscroft;Maximiliana;;Dr.;III",
        "NICKNAME:Max", "ORG:Ravenscroft Institute for Extremely Long Organization Names;Department of Made-Up Studies",
        "TITLE:Director of Imaginary Research and Fictional Development",
        "EMAIL;TYPE=WORK:maximiliana.featherstonehaugh-ravenscroft@institute-of-made-up-studies.example.test",
        "EMAIL;TYPE=HOME:max@example.test", "TEL;TYPE=CELL:+1 555 0142", "TEL;TYPE=WORK:+1 555 0143",
        "ADR;TYPE=HOME:;;12 Imaginary Lane;Springfield;IL;62704;USA",
        "ADR;TYPE=WORK:;;1 Institute Plaza\\, Suite 400;Shelbyville;IL;62565;USA",
        "URL:https://example.test/max", "BDAY:1984-03-09", "ANNIVERSARY:2010-06-12",
        "X-EVOLUTION-SPOUSE:Pat Featherstonehaugh", "CATEGORIES:Work,Chess",
        "NOTE:A long note that wraps over several lines so the card shows how notes flow: the quick brown fox jumps "
        "over the lazy dog, and then does it again because the first time went unnoticed. Made-up person.",
    ))
    cards.append(vcard("UID:show-list", "FN:Book club list", "X-EVOLUTION-LIST:TRUE",
                       "EMAIL:show-fr@example.test", "EMAIL:outsider@example.test", "EMAIL:show-ru@example.test"))
    cards.append(vcard("UID:show-group", "FN:Chess night", "X-ADDRESSBOOKSERVER-KIND:group",
                       "X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:show-ru", "X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:show-zh"))
    cards.append(vcard("UID:show-company", "FN:Dunmere Hardware", "ORG:Dunmere Hardware",
                       "TEL;TYPE=WORK:+1 555 0100", "URL:https://example.test/dunmere"))
    cards.append(vcard("UID:show-nameless", "EMAIL:nobody@example.test"))
    return cards


def showcase():
    create_in_local(showcase_cards)


def modify(book, uid, old, new):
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
    text = call(name, path, d + "AddressBook", "GetContact", GLib.Variant("(s)", (uid,)))[0]
    if old not in text:
        sys.exit("the card has no text %r" % old)
    call(name, path, d + "AddressBook", "ModifyContacts", GLib.Variant("(asu)", ([text.replace(old, new)], 0)))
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
    elif len(sys.argv) in (3, 4) and sys.argv[1] == "local":
        local(int(sys.argv[2]), int(sys.argv[3]) if len(sys.argv) == 4 else 0)
    elif len(sys.argv) == 2 and sys.argv[1] == "showcase":
        showcase()
    elif len(sys.argv) == 6 and sys.argv[1] == "modify":
        modify(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5])
    else:
        sys.exit(__doc__)
