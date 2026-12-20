//! Randomized edits, presence checks and merges. The expected result is built from the edits made (plain value and
//! label tuples kept beside each card), read back by a separate small parser, never from the code under test.
//! Fixed seeds, so a failure repeats.

// Randomized: the truth is kept as plain (value,label) tuples beside the card; the card is never asked what it should hold.
use contacts_core::raw::*;
use contacts_core::*;
struct R(u64);
impl R {
    fn n(&mut self, k: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as usize) % k
    }
}
const TXT: [&str; 14] = [
    "plain",
    "semi;colon",
    "com,ma",
    "back\\slash",
    "Ünïcode ß",
    "日本語の名前",
    "two\nlines",
    "eq=ual =41",
    "q\"uote",
    "colon: x",
    "trail\\",
    "\\n literal",
    "e\u{301}combining 👩‍👩‍👧",
    "long long long long long long long long long long long long long long long long long ñandú long long long",
];
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\n', "\\n")
}
fn qp(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b == b'=' || !(32..=126).contains(&b) {
                format!("={b:02X}")
            } else {
                (b as char).to_string()
            }
        })
        .collect()
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct E {
    v: String,
    l: String,
    custom: bool,
}
#[derive(Clone, Debug)]
struct Truth {
    ver: usize,
    fam: String,
    giv: String,
    title: String,
    note: String,
    urls: Vec<E>,
    tels: Vec<E>,
    adrs: Vec<E>,
    junk: Vec<String>,
}
fn label(r: &mut R) -> (String, bool) {
    match r.n(5) {
        0 => ("home".into(), false),
        1 => ("work".into(), false),
        2 => ("".into(), false),
        3 => (format!("Cab{}", r.n(99)), true),
        _ => ("Büro, süd".into(), true),
    }
}
fn val(r: &mut R, id: &mut u32) -> String {
    *id += 1;
    format!("{}{}#{}", TXT[r.n(14)], TXT[r.n(14)], id)
}
fn tel(r: &mut R, id: &mut u32) -> String {
    *id += 1;
    format!("+1 555 {:03} {:04}", r.n(999), id)
}
fn gen_(r: &mut R, id: &mut u32) -> Truth {
    let mut t = Truth {
        ver: r.n(3),
        fam: val(r, id),
        giv: val(r, id),
        title: if r.n(2) == 0 {
            val(r, id)
        } else {
            String::new()
        },
        note: if r.n(2) == 0 {
            val(r, id)
        } else {
            String::new()
        },
        urls: vec![],
        tels: vec![],
        adrs: vec![],
        junk: vec![],
    };
    for _ in 0..r.n(4) {
        let (l, custom) = label(r);
        t.urls.push(E {
            v: val(r, id),
            l,
            custom,
        })
    }
    for _ in 0..r.n(4) {
        let (l, custom) = label(r);
        t.tels.push(E {
            v: tel(r, id),
            l,
            custom,
        })
    }
    for _ in 0..r.n(3) {
        let (l, custom) = label(r);
        t.adrs.push(E {
            v: val(r, id),
            l,
            custom,
        })
    }
    for i in 0..r.n(5) {
        t.junk.push(match i {
            0 => "X-EVOLUTION-WEBDAV-ETAG:\"e1\"".into(),
            1 => "X-ODD;A=\"b;c:d\":raw\\,\\q;;x".into(),
            2 => "item77.X-FOO:bar".into(),
            3 => "IMPP;X-SERVICE-TYPE=Jabber:xmpp:a@example.com".into(),
            _ => "garbage with no separator".into(),
        })
    }
    t
}
fn line(r: &mut R, ver: usize, head: &str, v: &str) -> String {
    // v already escaped
    let eol = "\r\n";
    if ver == 0 && !v.is_ascii() {
        return format!(
            "{head};CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:{}{eol}",
            qp(v)
        );
    }
    let s = format!("{head}:{v}");
    if r.n(2) == 0 {
        return s + eol;
    }
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && i % (20 + r.n(1)) == 0 && i > head.len() + 1 {
            o += eol;
            o.push(' ')
        }
        o.push(c)
    }
    o + eol
}
fn write(r: &mut R, t: &Truth) -> String {
    let mut out = vec![];
    let e = |s: &str| {
        if t.ver == 0 {
            s.replace('\\', "\\\\")
                .replace(';', "\\;")
                .replace(',', "\\,")
                .replace('\n', "\\n")
        } else {
            esc(s)
        }
    };
    out.push(line(
        r,
        t.ver,
        "N",
        &format!("{};{};;;", e(&t.fam), e(&t.giv)),
    ));
    if !t.title.is_empty() {
        out.push(line(r, t.ver, "TITLE", &e(&t.title)))
    }
    if !t.note.is_empty() {
        out.push(line(r, t.ver, "NOTE", &e(&t.note)))
    }
    let mut g = r.n(50) + 100;
    for (n, l) in [("URL", &t.urls), ("TEL", &t.tels), ("ADR", &t.adrs)] {
        for x in l {
            let v = if n == "ADR" {
                format!(";;{};Town;;;", e(&x.v))
            } else {
                e(&x.v)
            };
            if x.custom {
                g += 1;
                let a = line(r, t.ver, &format!("item{g}.{n}"), &v);
                let b = line(r, t.ver, &format!("item{g}.X-ABLabel"), &e(&x.l));
                out.push(if r.n(2) == 0 { a + &b } else { b + &a })
            } else if x.l.is_empty() {
                out.push(line(r, t.ver, n, &v))
            } else {
                let ty = if t.ver == 0 {
                    x.l.to_uppercase()
                } else {
                    format!("TYPE={}", x.l)
                };
                out.push(line(r, t.ver, &format!("{n};{ty}"), &v))
            }
        }
    }
    for j in &t.junk {
        out.push(format!("{j}\r\n"))
    }
    for i in (1..out.len()).rev() {
        let j = r.n(i + 1);
        out.swap(i, j)
    }
    format!(
        "BEGIN:VCARD\r\nVERSION:{}\r\n{}END:VCARD\r\n",
        ["2.1", "3.0", "4.0"][t.ver],
        out.concat()
    )
}
// independent reader
fn read(b: &[u8], ver: usize) -> Truth {
    let s = String::from_utf8(b.to_vec()).expect("utf8 output");
    let mut ls: Vec<String> = vec![];
    let mut soft = false;
    for p in s.split("\r\n") {
        if soft {
            let l = ls.last_mut().unwrap();
            l.pop();
            l.push_str(p)
        } else if p.starts_with(' ') && !ls.is_empty() {
            ls.last_mut().unwrap().push_str(&p[1..])
        } else {
            ls.push(p.into())
        }
        let l = ls.last().unwrap();
        soft = l.split(':').next().unwrap().contains("QUOTED-PRINTABLE") && p.ends_with('=');
    }
    let dec = |h: &str, v: &str| -> String {
        if !h.contains("QUOTED-PRINTABLE") {
            return v.into();
        }
        let b = v.as_bytes();
        let mut o = vec![];
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'=' {
                o.push(u8::from_str_radix(&v[i + 1..i + 3], 16).unwrap());
                i += 3
            } else {
                o.push(b[i]);
                i += 1
            }
        }
        String::from_utf8(o).unwrap()
    };
    let parts = |v: &str| {
        let mut o = vec![String::new()];
        let mut c = v.chars();
        while let Some(x) = c.next() {
            match x {
                '\\' => match c.next().unwrap() {
                    'n' => o.last_mut().unwrap().push('\n'),
                    y => o.last_mut().unwrap().push(y),
                },
                ';' => o.push(String::new()),
                x => o.last_mut().unwrap().push(x),
            }
        }
        o
    };
    let mut t = Truth {
        ver,
        fam: String::new(),
        giv: String::new(),
        title: String::new(),
        note: String::new(),
        urls: vec![],
        tels: vec![],
        adrs: vec![],
        junk: vec![],
    };
    let mut labs = std::collections::HashMap::new();
    let junk = ["X-EVO", "X-ODD", "item77.", "IMPP", "garbage"];
    for l in &ls {
        if let Some((h, v)) = l.split_once(':')
            && let Some(g) = h.split(';').next().unwrap().strip_suffix(".X-ABLabel")
        {
            assert!(
                labs.insert(g.to_string(), parts(&dec(h, v))[0].clone())
                    .is_none(),
                "two labels in {g}"
            )
        }
    }
    let mut used = 0;
    for l in &ls {
        if junk.iter().any(|j| l.starts_with(j)) {
            t.junk.push(l.clone());
            continue;
        }
        let Some((h, v)) = l.split_once(':') else {
            continue;
        };
        let f = h.split(';').next().unwrap();
        let (g, n) = f.rsplit_once('.').map_or((None, f), |(g, n)| (Some(g), n));
        let p = parts(&dec(h, v));
        let u = h.to_uppercase();
        let (lb, cu) = match g.and_then(|g| labs.get(g)) {
            Some(x) => {
                if n != "X-ABLabel" {
                    used += 1
                }
                (x.clone(), true)
            }
            None => (
                if u.contains("HOME") {
                    "home".into()
                } else if u.contains("WORK") {
                    "work".into()
                } else {
                    String::new()
                },
                false,
            ),
        };
        match n {
            "N" => {
                t.fam = p[0].clone();
                t.giv = p[1].clone()
            }
            "TITLE" => t.title = p[0].clone(),
            "NOTE" => t.note = p[0].clone(),
            "URL" => t.urls.push(E {
                v: p[0].clone(),
                l: lb,
                custom: cu,
            }),
            "TEL" => t.tels.push(E {
                v: p[0].clone(),
                l: lb,
                custom: cu,
            }),
            "ADR" => t.adrs.push(E {
                v: p[2].clone(),
                l: lb,
                custom: cu,
            }),
            _ => {}
        }
    }
    assert_eq!(used, labs.len(), "label line with no entry");
    t
}
fn canon(t: &Truth) -> Truth {
    let mut t = t.clone();
    t.urls.sort();
    t.tels.sort();
    t.adrs.sort();
    t.junk.sort();
    t
}
fn same(a: &Truth, b: &Truth) -> bool {
    format!("{:?}", canon(a)) == format!("{:?}", canon(b))
}
fn lab(e: &E) -> Label {
    if e.custom {
        Label::custom(&e.l)
    } else {
        Label::known(&e.l)
    }
}
// apply random edits to the truth and the form alike. side: which half of the fields/entries may be edited (2 = all)
fn edit(r: &mut R, id: &mut u32, t: &mut Truth, f: &mut Form, side: usize) {
    let ok = |k: usize| side == 2 || k % 2 == side;
    if ok(0) && r.n(2) == 0 {
        t.fam = val(r, id);
        f.name.family = t.fam.clone()
    }
    if ok(1) && r.n(2) == 0 {
        t.giv = val(r, id);
        f.name.given = t.giv.clone()
    }
    if ok(0) && r.n(2) == 0 {
        t.title = if r.n(3) == 0 {
            String::new()
        } else {
            val(r, id)
        };
        f.title = t.title.clone()
    }
    if ok(1) && r.n(2) == 0 {
        t.note = if r.n(3) == 0 {
            String::new()
        } else {
            val(r, id)
        };
        f.notes = t.note.clone()
    }
    macro_rules! li {
        ($tl:ident,$fl:ident,$get:expr,$set:expr,$new:expr,$gen:ident) => {
            let orig = t.$tl.clone();
            for (k, x) in orig.iter().enumerate() {
                if !ok(k) {
                    continue;
                }
                let p = f
                    .$fl
                    .iter()
                    .position(|i| $get(&i.value) == x.v)
                    .expect("entry in form");
                let q = t.$tl.iter().position(|y| y.v == x.v).unwrap();
                match r.n(6) {
                    0 => {
                        f.$fl.remove(p);
                        t.$tl.remove(q);
                    }
                    1 | 2 => {
                        let v = $gen(r, id);
                        $set(&mut f.$fl[p].value, v.clone());
                        t.$tl[q].v = v
                    }
                    3 => {
                        let (l, c) = label(r);
                        t.$tl[q].l = l;
                        t.$tl[q].custom = c;
                        f.$fl[p].label = lab(&t.$tl[q])
                    }
                    _ => {}
                }
            }
            if side != 1 && r.n(3) == 0 {
                let (l, custom) = label(r);
                let e = E {
                    v: $gen(r, id),
                    l,
                    custom,
                };
                f.$fl.push(Item::new($new(&e.v), lab(&e)));
                t.$tl.push(e)
            }
        };
    }
    li!(
        urls,
        urls,
        |v: &String| v.clone(),
        |d: &mut String, v| *d = v,
        |v: &String| v.clone(),
        val
    );
    li!(
        tels,
        phones,
        |v: &String| v.clone(),
        |d: &mut String, v| *d = v,
        |v: &String| v.clone(),
        tel
    );
    li!(
        adrs,
        addresses,
        |a: &Address| a.street.clone(),
        |d: &mut Address, v| d.street = v,
        |v: &String| Address {
            street: v.clone(),
            locality: "Town".into(),
            ..Address::default()
        },
        val
    );
}
#[test]
fn random_edits_and_presence() {
    let mut fails = vec![];
    let mut lost = 0;
    for seed in 1..4001u64 {
        let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
        let mut id = 0;
        let t = gen_(&mut r, &mut id);
        let c = Card::parse(&write(&mut r, &t));
        assert!(
            same(&t, &read(c.bytes(), t.ver)),
            "generator/reader disagree"
        );
        let mut f = Form::from_card(&c);
        assert_eq!(apply(&c, &f).bytes(), c.bytes());
        let mut u = t.clone();
        edit(&mut r, &mut id, &mut u, &mut f, 2);
        let e = apply(&c, &f);
        let got = read(e.bytes(), t.ver);
        if !same(&u, &got) {
            fails.push(format!(
                "seed {seed}\nwant {:?}\ngot {:?}",
                canon(&u),
                canon(&got)
            ))
        }
        // EDS-like: same meaning, new order, folding, version 3.0
        let mut w = u.clone();
        w.ver = 1;
        let back = Card::parse(&write(&mut r, &w));
        if !edit_present(&c, &e, &back) {
            fails.push(format!(
                "seed {seed}: false missing {:?}",
                edit_missing(&c, &e, &back)
            ))
        }
        if !same(&t, &u) {
            let mut o = t.clone();
            o.ver = 1;
            let old = Card::parse(&write(&mut r, &o));
            lost += 1;
            if edit_present(&c, &e, &old) {
                fails.push(format!("seed {seed}: lost edit called present"))
            }
        }
    }
    println!("lost checked {lost}");
    assert!(
        fails.is_empty(),
        "{} fails\n{}",
        fails.len(),
        fails[..fails.len().min(4)].join("\n")
    );
}
#[test]
fn random_disjoint_merges() {
    let (mut bad, mut clashed, mut n) = (vec![], 0, 0);
    for seed in 1..4001u64 {
        let mut r = R(seed.wrapping_mul(0xD1342543DE82EF95) | 1);
        let mut id = 0;
        let t = gen_(&mut r, &mut id);
        let c = Card::parse(&write(&mut r, &t));
        let mut fm = Form::from_card(&c);
        let mut m = t.clone();
        edit(&mut r, &mut id, &mut m, &mut fm, 0);
        let mut ft = Form::from_card(&c);
        let mut th = t.clone();
        edit(&mut r, &mut id, &mut th, &mut ft, 1);
        if let Some(j) = th.junk.first_mut() {
            *j = j.replace("e1", "e2")
        }
        let tc = Card::parse(&write(&mut r, &th));
        let g = merge(&c, &fm, &tc);
        n += 1;
        let out = read(g.apply(&tc).bytes(), t.ver);
        if out.junk.iter().collect::<std::collections::BTreeSet<_>>() != th.junk.iter().collect() {
            bad.push(format!("seed {seed} junk"));
        }
        if !g.is_clean() {
            clashed += 1;
            continue;
        }
        // no clash: every value either side added or changed must be in the result, and no value invented
        for (b, x, y, o) in [
            (&t.urls, &m.urls, &th.urls, &out.urls),
            (&t.tels, &m.tels, &th.tels, &out.tels),
            (&t.adrs, &m.adrs, &th.adrs, &out.adrs),
        ] {
            for e in x
                .iter()
                .chain(y.iter())
                .filter(|e| !b.iter().any(|z| z.v == e.v))
            {
                if o.iter().filter(|z| z.v == e.v).count() != 1 {
                    bad.push(format!(
                        "seed {seed}: {e:?}\nbase {b:?}\nmine {x:?}\ntheirs {y:?}\nout {o:?}"
                    ))
                }
            }
            for e in b.iter() {
                let keep = x.iter().any(|z| z.v == e.v) && y.iter().any(|z| z.v == e.v);
                if keep != o.iter().any(|z| z.v == e.v) {
                    bad.push(format!("seed {seed}: kept={keep} {e:?}\nbase {b:?}\nmine {x:?}\ntheirs {y:?}\nout {o:?}"))
                }
            }
        }
        if (&out.fam, &out.giv, &out.title, &out.note) != (&m.fam, &th.giv, &m.title, &th.note) {
            bad.push(format!("seed {seed} scalar"))
        }
    }
    println!("merges {n}, false clashes {clashed}");
    assert!(
        bad.is_empty(),
        "{} bad\n{}",
        bad.len(),
        bad[..bad.len().min(4)].join("\n\n")
    );
}
#[test]
fn random_bytes_never_panic() {
    let toks: [&[u8]; 22] = [
        b"BEGIN:VCARD",
        b"END:VCARD",
        b"\r\n",
        b"\n",
        b"\r",
        b" ",
        b"=",
        b"TEL",
        b"item1.",
        b";",
        b":",
        b"\"",
        b"X-ABLabel:x",
        b"PHOTO;ENCODING=b:",
        b"data:",
        b",",
        b"\\",
        b"\xff\xa4",
        b"QUOTED-PRINTABLE",
        b"BDAY:2000-01-01",
        b"N:a;b",
        b"URL:https\\:",
    ];
    for seed in 1..30001u64 {
        let mut r = R(seed * 7919 + 1);
        let b: Vec<u8> = (0..r.n(40)).flat_map(|_| toks[r.n(22)].to_vec()).collect();
        let c = Card::from_bytes(&b);
        let mut f = Form::from_card(&c);
        assert_eq!(apply(&c, &f).bytes(), c.bytes());
        let _ = repair(&c);
        f.title = "é\n".into();
        f.name.given = "q".into();
        for p in &mut f.phones {
            p.label = Label::custom("z")
        }
        f.photo = PhotoEdit::Remove;
        let e = apply(&c, &f);
        let _ = merge(&c, &f, &e).apply(&e);
        let _ = edit_missing(&c, &e, &c);
        let _ = Undo::new(&c, &e).against(&e, &NoPhotos);
    }
}

mod prefs_and_photos {
    //! Preferred flags and pictures, which the generator above leaves out. The expected result is kept as a list
    //! of flags and a byte vector beside the card.
    use contacts_core::raw::*;
    use contacts_core::*;

    struct R(u64);
    impl R {
        fn n(&mut self, k: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 11) as usize) % k
        }
    }

    fn b64(b: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut o = String::new();
        for c in b.chunks(3) {
            let n = c.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x)) << (8 * (3 - c.len()));
            for i in 0..=c.len() {
                o.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
            for _ in c.len()..3 {
                o.push('=');
            }
        }
        o
    }

    /// Phone flags read from the card's own lines.
    fn flags(c: &Card) -> Vec<bool> {
        String::from_utf8_lossy(c.bytes())
            .lines()
            .filter(|l| l.starts_with("TEL"))
            .map(|l| l.split(':').next().unwrap().contains("PREF"))
            .collect()
    }

    #[test]
    fn preferred_and_picture_edits_are_present_when_applied_and_never_when_not() {
        for seed in 1..3001u64 {
            let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
            let n = 1 + r.n(4);
            let start: Vec<bool> = (0..n).map(|_| r.n(2) == 0).collect();
            let photo: Option<Vec<u8>> = match r.n(3) {
                0 => None,
                _ => Some((0..1 + r.n(9)).map(|_| r.n(256) as u8).collect()),
            };
            let mut text = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:R\r\n");
            for (i, p) in start.iter().enumerate() {
                text += &format!(
                    "TEL;TYPE=HOME{}:555 01{i:02}\r\n",
                    if *p { ",PREF" } else { "" }
                );
            }
            if let Some(b) = &photo {
                // Half of the cards hold the picture as EDS stores it: a link to a file.
                if r.n(2) == 0 {
                    text += &format!("PHOTO;ENCODING=b;TYPE=PNG:{}\r\n", b64(b));
                } else {
                    text += "PHOTO;VALUE=uri:file:///tmp/p.png\r\n";
                }
            }
            text += "END:VCARD\r\n";
            let o = Card::parse(&text);
            let mut f = Form::from_card(&o);
            let mut want = start.clone();
            for (i, w) in want.iter_mut().enumerate() {
                if r.n(3) == 0 {
                    *w = !*w;
                    f.phones[i].preferred = *w;
                }
            }
            let new_photo = match r.n(3) {
                0 => PhotoEdit::Keep,
                1 => PhotoEdit::Remove,
                _ => PhotoEdit::Replace {
                    bytes: (0..1 + r.n(9)).map(|_| r.n(256) as u8).collect(),
                    mime: "image/png".into(),
                },
            };
            f.photo = new_photo.clone();
            let e = apply(&o, &f);
            assert_eq!(flags(&e), want, "seed {seed}");
            let edited_flags = want != start;
            let photo_edit_effective = match &new_photo {
                PhotoEdit::Keep => false,
                PhotoEdit::Remove => photo.is_some(),
                PhotoEdit::Replace { bytes, .. } => photo.as_ref() != Some(bytes),
            };
            // The file behind the card's link holds the picture the card started with.
            let behind = photo.clone();
            let disk = move |_: &str| behind.clone();
            let changed = edited_flags || photo_edit_effective;
            // The saved card holds the edit; the unsaved one holds it only if there was nothing to hold.
            assert!(edit_present_with(&o, &e, &e, &disk), "seed {seed}");
            if changed {
                assert!(
                    !edit_present_with(&o, &e, &o, &disk),
                    "seed {seed}: lost edit called present"
                );
            }
            // A merge against a card someone else changed elsewhere keeps both.
            let theirs = Card::parse(&text.replace("FN:R\r\n", "FN:R\r\nTITLE:Boss\r\n"));
            let began = Picture::of(&o, &disk);
            let pics = Pictures {
                reader: &disk,
                base: Some(&began),
            };
            let m = merge_with(&o, &f, &theirs, &pics);
            assert!(m.is_clean(), "seed {seed}: {:?}", m.clashes);
            let out = m.apply(&theirs);
            assert_eq!(flags(&out), want, "seed {seed}");
            assert_eq!(out.contact().title, "Boss");
            match &new_photo {
                PhotoEdit::Remove => assert!(out.contact().photo.is_none(), "seed {seed}"),
                PhotoEdit::Replace { bytes, .. } => {
                    assert_eq!(out.photo_bytes().as_deref(), Some(bytes.as_slice()))
                }
                PhotoEdit::Keep => assert_eq!(out.contact().photo, theirs.contact().photo),
            }
        }
    }
}
