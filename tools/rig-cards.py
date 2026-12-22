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
  rig-cards.py remove BOOKUID UID     delete one card of a book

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


# With RIG_VARIED set the other books draw their names from other places in the lists, so no two people share a name.
SHIFT = {"rig-dav": 17, "rig-ro": 25, "rig-locked": 31}


def card(prefix, i):
    if os.environ.get("RIG_VARIED"):
        i += SHIFT.get(prefix, 0)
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


def portrait(k):
    """A 160 px drawn portrait (head, hair, shoulders, maybe glasses): nobody real, made by this script."""
    import struct
    import zlib

    w = 160
    looks = [
        # background, skin, hair, shirt, hair style, glasses
        ((196, 214, 235), (236, 192, 160), (60, 40, 30), (70, 90, 140), "short", False),
        ((240, 214, 190), (150, 100, 70), (25, 20, 20), (180, 70, 80), "long", False),
        ((205, 230, 210), (245, 205, 175), (190, 140, 70), (60, 120, 90), "bun", True),
        ((225, 205, 235), (110, 72, 50), (20, 18, 18), (230, 190, 70), "curly", False),
        ((250, 232, 200), (230, 180, 140), (150, 150, 155), (100, 80, 130), "short", True),
        ((200, 225, 230), (200, 150, 115), (40, 30, 25), (200, 110, 60), "bald", False),
        ((235, 210, 210), (240, 200, 170), (160, 70, 40), (50, 60, 70), "long", True),
        ((215, 220, 245), (175, 125, 90), (35, 25, 20), (120, 160, 120), "curly", True),
    ]
    bg, skin, hair, shirt, style, glasses = looks[k % len(looks)]

    def inside_ellipse(x, y, cx, cy, rx, ry):
        return ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1.0

    def color_at(x, y):
        c = bg
        if style in ("long", "curly") and (inside_ellipse(x, y, 80, 70, 50, 56) and y < 130):
            c = hair
        if style == "bun" and inside_ellipse(x, y, 80, 22, 16, 14):
            c = hair
        if inside_ellipse(x, y, 80, 168, 72, 52):
            c = shirt
        if inside_ellipse(x, y, 80, 112, 13, 20):
            c = skin
        if inside_ellipse(x, y, 80, 74, 34, 42):
            c = skin
        if style != "bald" and inside_ellipse(x, y, 80, 58, 36, 30) and y < 60:
            c = hair
        if style == "curly" and (inside_ellipse(x, y, 52, 60, 14, 18) or inside_ellipse(x, y, 108, 60, 14, 18)):
            c = hair
        if inside_ellipse(x, y, 67, 76, 3.5, 4.5) or inside_ellipse(x, y, 93, 76, 3.5, 4.5):
            c = (40, 35, 35)
        if glasses and (abs(((x - 67) ** 2 + (y - 76) ** 2) ** 0.5 - 11) < 1.6 or abs(((x - 93) ** 2 + (y - 76) ** 2) ** 0.5 - 11) < 1.6
                        or (72 < x < 88 and 74 < y < 76)):
            c = (50, 50, 60)
        if inside_ellipse(x, y, 80, 95, 10, 4) and y > 95:
            c = (175, 90, 90)
        return c

    rows = []
    for y in range(w):
        row = bytearray([0])
        for x in range(w):
            acc = [0, 0, 0]
            for dy in (0.25, 0.75):
                for dx in (0.25, 0.75):
                    cc = color_at(x + dx, y + dy)
                    for n in range(3):
                        acc[n] += cc[n]
            row += bytes(v // 4 for v in acc)
        rows.append(bytes(row))

    def chunk(kind, data):
        c = struct.pack(">I", len(data)) + kind + data
        return c + struct.pack(">I", zlib.crc32(kind + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, w, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(rows), 6)) + chunk(b"IEND", b""))


def with_portrait(text, k):
    data = base64.b64encode(portrait(k)).decode()
    return text.replace("END:VCARD", "PHOTO;ENCODING=b;TYPE=PNG:%s\r\nEND:VCARD" % data)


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


def more_people():
    """Thirty people with different names, jobs and places; the first eight carry a drawn portrait."""
    rows = [
        ("Mirela", "Antonescu", "Hartwell Dental", "Dentist"),
        ("Tobias", "Lindqvist", "Nordlys Bakery", "Head baker"),
        ("Amara", "Okafor", "Riverside Library", "Librarian"),
        ("Haruto", "Tanaka", "Tanaka Cycles", "Owner"),
        ("Greta", "Vandenberg", "Vandenberg Orchards", "Grower"),
        ("Mateo", "Salazar", "Salazar Woodworks", "Carpenter"),
        ("Ingrid", "Halvorsen", "Fjord Physio", "Physiotherapist"),
        ("Kofi", "Mensah", "Mensah & Daughters", "Accountant"),
        ("Priya", "Raghunathan", "Lakeside Clinic", "Pediatrician"),
        ("Lucian", "Moreau", "Moreau Printing", ""),
        ("Zofia", "Kowalczyk", "Pine Street Cafe", "Barista"),
        ("Declan", "Fitzgerald", "Fitzgerald Plumbing", "Plumber"),
        ("Noor", "Al-Farsi", "Dunes Travel", "Agent"),
        ("Bjorn", "Eriksen", "Eriksen Boatyard", "Boatwright"),
        ("Chiara", "Benedetti", "Benedetti Pottery", "Potter"),
        ("Oluwaseun", "Adeyemi", "Adeyemi Realty", "Broker"),
        ("Sven", "Karlsson", "Karlsson Electric", "Electrician"),
        ("Ximena", "Castillo", "Casa Castillo", "Chef"),
        ("Dmitri", "Volkov", "Volkov Chess Club", "Coach"),
        ("Aiko", "Nakamura", "Nakamura Tea House", "Owner"),
        ("Fatima", "Zahra", "Zahra Tailoring", "Tailor"),
        ("Henrik", "Johansson", "Harbor Hardware", "Manager"),
        ("Lena", "Hoffmann", "Hoffmann Optics", "Optician"),
        ("Tariq", "Hussain", "Hussain Pharmacy", "Pharmacist"),
        ("Sofia", "Papadakis", "Papadakis Olive Oil", "Producer"),
        ("Emeka", "Obi", "Obi Studio", "Photographer"),
        ("Wanjiru", "Kamau", "Kamau Coffee", "Roaster"),
        ("Rafael", "Montenegro", "Montenegro Guitars", "Luthier"),
        ("Ingeborg", "Svensson", "Svensson Dairy", ""),
        ("Yuki", "Hashimoto", "Hashimoto Ceramics", "Designer"),
    ]
    out = []
    for n, (first, last, org, job) in enumerate(rows):
        slug = "%s.%s" % (first.lower(), last.lower().replace(" ", "").replace("&", ""))
        lines = ["UID:show-p%02d" % n, "FN:%s %s" % (first, last), "N:%s;%s;;;" % (last, first),
                 "EMAIL;TYPE=HOME:%s@example.test" % slug, "TEL;TYPE=CELL:+1 555 02%02d" % n, "ORG:" + org]
        if job:
            lines.append("TITLE:" + job)
        if n < 8:
            lines += ["URL:https://example.test/" + slug, "ADR;TYPE=WORK:;;%d Mill Road;Riverton;;;" % (10 + n)]
        c = vcard(*lines)
        out.append(with_portrait(c, n) if n < 8 else c)
    return out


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
    cards.extend(more_people())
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


def remove(book, uid):
    modify(book, uid, None, None)


def modify(book, uid, old, new):
    """Replaces OLD with NEW in a card; with OLD None, removes the card."""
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
    if old is None:
        call(name, path, d + "AddressBook", "RemoveContacts", GLib.Variant("(asu)", ([uid], 0)))
    else:
        text = call(name, path, d + "AddressBook", "GetContact", GLib.Variant("(s)", (uid,)))[0]
        if old not in text:
            sys.exit("the card has no text %r" % old)
        call(name, path, d + "AddressBook", "ModifyContacts",
             GLib.Variant("(asu)", ([text.replace(old, new)], 0)))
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
    elif len(sys.argv) == 4 and sys.argv[1] == "remove":
        remove(sys.argv[2], sys.argv[3])
    else:
        sys.exit(__doc__)
