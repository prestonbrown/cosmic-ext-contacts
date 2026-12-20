//! Malformed cards must neither hang nor grow without bound, whatever is done to them.

mod common;
use contacts_core::raw::*;
use contacts_core::*;
use std::sync::mpsc;
use std::time::Duration;

struct R(u64);
impl R {
    fn n(&mut self, k: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as usize) % k
    }
}

const TOKENS: &[&[u8]] = &[
    b"BEGIN:VCARD",
    b"END:VCARD",
    b"\r\n",
    b"\n",
    b"\r",
    b" ",
    b"=",
    b"=\r\n",
    b"TEL",
    b"item1.",
    b";",
    b":",
    b"\"",
    b"X-ABLabel:x",
    b"PHOTO;ENCODING=b:",
    b"data:image/png;base64,",
    b",",
    b"\\",
    b"\xff\xa4",
    b"\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4\xa4",
    b"\xe2\x82\xac",
    b"QUOTED-PRINTABLE",
    b"X-EVOLUTION-E164=1",
    b"URL:https\\:",
];

fn soup(r: &mut R) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..r.n(60) {
        out.extend_from_slice(TOKENS[r.n(TOKENS.len())]);
        if r.n(8) == 0 {
            out.extend(std::iter::repeat_n(0xA4u8, r.n(500)));
        }
    }
    out
}

fn work(seed: u64) {
    let mut r = R(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
    let bytes = soup(&mut r);
    let c = Card::from_bytes(&bytes);
    assert_eq!(apply(&c, &Form::from_card(&c)).bytes(), c.bytes());
    let fixed = repair(&c);
    assert!(
        fixed.bytes().len() <= bytes.len() * 2 + 1000,
        "repair grew {} to {}",
        bytes.len(),
        fixed.bytes().len()
    );
    let mut f = Form::from_card(&c);
    f.title = "é\n; ,".repeat(1 + r.n(30));
    f.name.given = "ñ".repeat(r.n(100));
    f.notes = "😀 long text ".repeat(r.n(200));
    for p in &mut f.phones {
        p.value.push_str(&"7".repeat(r.n(200)));
        p.label = Label::custom("é");
        p.preferred = !p.preferred;
    }
    f.phones
        .push(Item::new("555 0100".into(), Label::known("home")));
    f.categories.push("é".into());
    f.photo = [
        PhotoEdit::Keep,
        PhotoEdit::Remove,
        PhotoEdit::Replace {
            bytes: vec![1; r.n(500)],
            mime: "image/png".into(),
        },
    ][r.n(3)]
    .clone();
    let e = apply(&c, &f);
    assert!(
        e.bytes().len() <= bytes.len() * 4 + 40_000,
        "apply grew {} to {}",
        bytes.len(),
        e.bytes().len()
    );
    let theirs = Card::from_bytes(&soup(&mut r));
    let m = merge(&c, &f, &theirs);
    let merged = m.apply(&theirs);
    assert!(merged.bytes().len() <= (bytes.len() + theirs.bytes().len()) * 4 + 40_000);
    let _ = edit_missing(&c, &e, &c);
    let _ = edit_missing(&c, &e, &theirs);
    let _ = Undo::new(&c, &e).against(&theirs, &NoPhotos).apply(&theirs);
    let _ = Form::from_draft(&c, &e);
}

#[test]
fn random_bytes_never_hang_or_grow_through_apply_merge_repair_and_compare() {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for seed in 1..6001u64 {
            work(seed);
        }
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(()) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("no result in 60 s: something loops"),
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("a card made the code panic"),
    }
}

#[test]
fn a_run_of_bytes_that_is_not_utf8_folds_at_the_limit() {
    let mut v = b"BEGIN:VCARD\r\nVERSION:3.0\r\nTEL;X-EVOLUTION-E164=1:".to_vec();
    v.extend(std::iter::repeat_n(0xA4u8, 400));
    v.extend(b"\r\nEND:VCARD\r\n");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let out = repair(&Card::from_bytes(&v));
        let _ = tx.send(out.bytes().to_vec());
    });
    let out = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("repair did not finish");
    assert!(out.len() < 600, "{}", out.len());
    for l in out.split(|&b| b == b'\n') {
        assert!(l.len() <= 77, "{}", l.len());
    }
}
