//! Randomized checks for what real servers do to a card: pictures whose file changes behind one link, phone numbers
//! reformatted, text mislabeled with a character set, twin entries with parameters nobody reads, and undo or a
//! reopened draft on top of all of it. The truth is plain data kept beside the cards.

use contacts_core::raw::*;
use contacts_core::*;
use std::collections::HashMap;

struct R(u64);
impl R {
    fn new(seed: u64) -> R {
        R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn n(&mut self, k: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as usize) % k
    }
    fn bytes(&mut self) -> Vec<u8> {
        (0..1 + self.n(8)).map(|_| self.n(256) as u8).collect()
    }
}

fn card(version: &str, body: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:{version}\r\nFN:R\r\n{body}END:VCARD\r\n"
    ))
}
fn text(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
/// The card's lines with each line's parameters sorted: moving TYPE within a line is not a change.
fn lines_sorted_params(c: &Card) -> Vec<String> {
    text(c)
        .split("\r\n")
        .map(|l| match l.split_once(':') {
            Some((head, rest)) => {
                let mut p: Vec<&str> = head.split(';').collect();
                p[1..].sort();
                format!("{}:{rest}", p.join(";"))
            }
            None => l.to_string(),
        })
        .collect()
}

/// A folder of pictures: the bytes behind each link.
struct Disk(HashMap<String, Vec<u8>>);
impl PhotoReader for Disk {
    fn read(&self, link: &str) -> Option<Vec<u8>> {
        self.0.get(link).cloned()
    }
}
fn photo_card(link: &str) -> Card {
    card("3.0", &format!("PHOTO;VALUE=uri:{link}\r\n"))
}

#[test]
fn pictures_are_judged_by_the_bytes_behind_their_links() {
    for seed in 1..2001u64 {
        let mut r = R::new(seed);
        let dav = r.n(2) == 0;
        let old = r.bytes();
        let mut new = r.bytes();
        if r.n(4) == 0 {
            new = old.clone();
        }
        let intent = r.n(3); // 0 keep, 1 remove, 2 replace
        let l0 = "file:///d/a0.png".to_string();
        let o = photo_card(&l0);
        let mut f = Form::from_card(&o);
        f.photo = match intent {
            0 => PhotoEdit::Keep,
            1 => PhotoEdit::Remove,
            _ => PhotoEdit::Replace {
                bytes: new.clone(),
                mime: "image/png".into(),
            },
        };
        let e = apply(&o, &f);
        let effective = match intent {
            0 => false,
            1 => true,
            _ => new != old,
        };
        // The disk when the edit began, and after the server stored it: the same link (CardDAV) or a new one.
        let before = Disk(HashMap::from([(l0.clone(), old.clone())]));
        let l1 = if dav {
            l0.clone()
        } else {
            "file:///d/a1.png".into()
        };
        let stored = match intent {
            1 => None,
            2 => Some(new.clone()),
            _ => Some(old.clone()),
        };
        let read_back = if stored.is_none() {
            card("3.0", "")
        } else {
            photo_card(&l1)
        };
        let after = Disk(
            stored
                .iter()
                .map(|b| (l1.clone(), b.clone()))
                .collect::<HashMap<_, _>>(),
        );
        assert!(
            edit_present_with(&o, &e, &read_back, &after),
            "seed {seed}: saved edit not seen (dav {dav}, intent {intent})"
        );
        // The save was lost: the card still shows the original, bytes and all.
        let lost = edit_missing_with(&o, &e, &o, &before);
        assert_eq!(
            lost.is_empty(),
            !effective,
            "seed {seed}: lost save {lost:?}"
        );
        // Someone else's picture behind the link is not my edit.
        let mut other = r.bytes();
        if Some(&other) == stored.as_ref() || other == old {
            other.push(7);
        }
        if effective && intent == 2 {
            let theirs = Disk(HashMap::from([(l1.clone(), other.clone())]));
            let m = edit_missing_with(&o, &e, &photo_card(&l1), &theirs);
            assert_eq!(m, vec![Field::Photo], "seed {seed}: foreign picture");
            // Unreadable: neither held nor lost.
            let m = edit_missing_with(&o, &e, &photo_card(&l1), &Disk(HashMap::new()));
            assert_eq!(m, vec![Field::PhotoUnknown], "seed {seed}");
        }
        // Merge: theirs is the base card; the file behind its link may have been replaced by someone else.
        let base_pic = Picture::of(&o, &before);
        let changed = r.n(2) == 0;
        let now = if changed { other.clone() } else { old.clone() };
        let disk = Disk(HashMap::from([(l0.clone(), now.clone())]));
        let m = merge_with(
            &o,
            &f,
            &o,
            &Pictures {
                reader: &disk,
                base: Some(&base_pic),
            },
        );
        let wanted_now = match intent {
            1 => false,
            2 => now == new,
            _ => true,
        };
        let expect_clean = intent == 0 || !changed || wanted_now;
        assert_eq!(
            m.is_clean(),
            expect_clean,
            "seed {seed}: merge {:?}",
            m.clashes
        );
    }
}

fn type_word(label: &str) -> &'static str {
    match label {
        "home" => "HOME",
        "work" => "WORK",
        _ => "CELL",
    }
}

fn digits(r: &mut R, n: usize) -> String {
    (0..n).map(|_| char::from(b'0' + r.n(10) as u8)).collect()
}
/// The same digits with other punctuation.
fn reformat(r: &mut R, d: &str) -> String {
    match r.n(4) {
        0 => format!("({}) {}-{}", &d[..3], &d[3..6], &d[6..]),
        1 => format!("{}.{}.{}", &d[..3], &d[3..6], &d[6..]),
        2 => format!("{}-{}{}", &d[..3], &d[3..6], &d[6..]),
        _ => format!("[{}] {} {}", &d[..3], &d[3..6], &d[6..]),
    }
}

#[test]
fn a_server_reformatting_numbers_never_clashes_with_my_real_edit() {
    for seed in 1..3001u64 {
        let mut r = R::new(seed);
        let n = 1 + r.n(4);
        let nums: Vec<String> = (0..n).map(|_| digits(&mut r, 10)).collect();
        let labels = ["home", "work", "mobile"];
        let lab = |i: usize| labels[i % 3];
        let base_fmt: Vec<String> = nums.iter().map(|d| reformat(&mut r, d)).collect();
        let mut body = String::new();
        for (i, v) in base_fmt.iter().enumerate() {
            body += &format!("TEL;TYPE={}:{v}\r\n", type_word(lab(i)));
        }
        let o = card("3.0", &body);
        // The server reformats some of the numbers.
        let theirs_fmt: Vec<String> = nums
            .iter()
            .zip(&base_fmt)
            .map(|(d, b)| {
                if r.n(2) == 0 {
                    reformat(&mut r, d)
                } else {
                    b.clone()
                }
            })
            .collect();
        let mut tb = String::new();
        for (i, v) in theirs_fmt.iter().enumerate() {
            tb += &format!("TEL;TYPE={}:{v}\r\n", type_word(lab(i)));
        }
        let theirs = card("3.0", &tb);
        let mut f = Form::from_card(&o);
        // Truth: (value, label) per phone as it must end up.
        let mut want: Vec<(String, String)> = theirs_fmt
            .iter()
            .enumerate()
            .map(|(i, v)| (v.clone(), lab(i).to_string()))
            .collect();
        let target = r.n(n);
        match r.n(3) {
            0 => {
                let v = digits(&mut r, 10);
                f.phones[target].value = v.clone();
                want[target].0 = v;
            }
            1 => {
                f.phones.remove(target);
                want.remove(target);
            }
            _ => {
                let to = labels[(target + 1) % 3];
                f.phones[target].label = Label::known(to);
                want[target].1 = to.to_string();
            }
        }
        let m = merge(&o, &f, &theirs);
        assert!(m.is_clean(), "seed {seed}: {:?}", m.clashes);
        let out = m.apply(&theirs);
        let mut got: Vec<(String, String)> = out
            .contact()
            .phones
            .iter()
            .map(|p| (p.value.clone(), p.label.name.clone()))
            .collect();
        got.sort();
        want.sort();
        assert_eq!(got, want, "seed {seed}");
    }
}

#[test]
fn text_labeled_utf8_that_is_not_keeps_every_letter_through_an_edit() {
    const LETTERS: [(char, u8); 6] = [
        ('ü', 0xFC),
        ('é', 0xE9),
        ('ñ', 0xF1),
        ('ß', 0xDF),
        ('å', 0xE5),
        ('ö', 0xF6),
    ];
    for seed in 1..2001u64 {
        let mut r = R::new(seed);
        let label = ["UTF-8", "utf-8", "ISO-8859-1", "WINDOWS-1252"][r.n(4)];
        let (mut family, mut qp) = (String::from("M"), String::from("M"));
        for _ in 0..1 + r.n(3) {
            let (c, b) = LETTERS[r.n(LETTERS.len())];
            family.push(c);
            qp += &format!("={b:02X}");
            family.push('x');
            qp.push('x');
        }
        let o = card(
            "2.1",
            &format!("N;CHARSET={label};ENCODING=QUOTED-PRINTABLE:{qp};Jan;;;\r\n"),
        );
        assert_eq!(o.contact().name.family, family, "seed {seed}: read");
        let mut f = Form::from_card(&o);
        f.name.given = format!("Petr{}", r.n(100));
        let e = apply(&o, &f);
        assert_eq!(e.contact().name.family, family, "seed {seed}: after edit");
        assert!(!text(&e).contains("=EF=BF=BD"), "seed {seed}");
        assert_eq!(e.contact().name.given, f.name.given, "seed {seed}");
    }
}

/// Twin entries: the same label, each with a line of its own and parameters nobody reads.
fn twin_card(n: usize, r: &mut R) -> String {
    let mut body = String::new();
    for i in 1..=n {
        let label = if r.n(2) == 0 { "HOME" } else { "WORK" };
        body += &format!(
            "item{i}.ADR;TYPE={label};X-P={i}:;;{i} Main St;T;;;\r\nitem{i}.X-ABADR:us{i}\r\n"
        );
    }
    for i in 0..n {
        body += &format!("TEL;TYPE=HOME;X-Q={i}:555 010{i}\r\n");
    }
    body
}

#[test]
fn undo_and_a_reopened_draft_keep_twin_lines_and_their_parameters() {
    for seed in 1..2001u64 {
        let mut r = R::new(seed);
        let n = 2 + r.n(3);
        let o = card("3.0", &twin_card(n, &mut r));
        let mut f = Form::from_card(&o);
        let mut touched = false;
        for a in &mut f.addresses {
            if r.n(2) == 0 {
                a.value.street = format!("{} New Rd", r.n(900));
                touched = true;
            }
        }
        for p in &mut f.phones {
            if r.n(3) == 0 {
                p.value = format!("555 {}", digits(&mut r, 4));
                touched = true;
            }
        }
        if r.n(3) == 0 {
            f.addresses[0].label = Label::known("other");
            touched = true;
        }
        let e = apply(&o, &f);
        if !touched {
            assert_eq!(text(&e), text(&o), "seed {seed}");
        }
        // Undo restores the original card byte for byte.
        let u = Undo::new(&o, &e).against(&e, &NoPhotos);
        assert!(u.is_clean(), "seed {seed}: {:?}", u.clashes);
        assert_eq!(
            lines_sorted_params(&u.apply(&e)),
            lines_sorted_params(&o),
            "seed {seed}: undo"
        );
        // A reopened draft merges to the edited card, byte for byte, like the live form.
        let live = merge(&o, &f, &o).apply(&o);
        let reopened = merge(&o, &Form::from_draft(&o, &e), &o).apply(&o);
        assert_eq!(text(&reopened), text(&live), "seed {seed}: draft");
        assert_eq!(text(&live), text(&e), "seed {seed}: live");
        // The same on top of a card someone else changed elsewhere.
        let theirs = card("3.0", &format!("TITLE:Boss\r\n{}", twin_body_of(&o)));
        let a = merge(&o, &f, &theirs).apply(&theirs);
        let b = merge(&o, &Form::from_draft(&o, &e), &theirs).apply(&theirs);
        assert_eq!(text(&a), text(&b), "seed {seed}: draft on theirs");
    }
}

/// The body lines of a card without its envelope and FN.
fn twin_body_of(c: &Card) -> String {
    let t = text(c);
    t.split("\r\n")
        .filter(|l| {
            !l.is_empty()
                && !l.starts_with("BEGIN")
                && !l.starts_with("END")
                && !l.starts_with("VERSION")
                && !l.starts_with("FN:")
        })
        .map(|l| format!("{l}\r\n"))
        .collect()
}
