//! Mangled cards: nothing panics, the bytes come back exactly, and the model still answers.
mod common;
use contacts_core::{Card, ContactId, Directory, Scope};

/// A small deterministic generator (xorshift64*).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const SNIPPETS: [&[u8]; 18] = [
    b"\r\n",
    b"\n",
    b"\r",
    b" ",
    b"\t",
    b":",
    b";",
    b"=",
    b"\"",
    b"\\",
    b"\xe6\x9d",
    b"\xff",
    b".",
    b"=\r\n",
    "\u{20ac}".as_bytes(),
    "BDAY:--a\u{20ac}\r\n".as_bytes(),
    "X-ABDATE:--\u{e9}\u{e9}\r\n".as_bytes(),
    "ANNIVERSARY:1990\u{20ac}0402\r\n".as_bytes(),
];

fn mangle(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    for _ in 0..1 + rng.below(6) {
        if v.is_empty() {
            v.extend_from_slice(b"X:1\r\n");
        }
        let at = rng.below(v.len() + 1);
        match rng.below(5) {
            0 => v.insert(at, rng.below(256) as u8),
            1 if at < v.len() => {
                v.remove(at);
            }
            2 => {
                let s = SNIPPETS[rng.below(SNIPPETS.len())];
                v.splice(at..at, s.iter().copied());
            }
            3 => {
                let end = (at + rng.below(40)).min(v.len());
                v.drain(at..end);
            }
            _ => {
                let end = (at + rng.below(60)).min(v.len());
                let piece = v[at..end].to_vec();
                let to = rng.below(v.len() + 1);
                v.splice(to..to, piece);
            }
        }
    }
    v
}

#[test]
fn mangled_fixtures_never_panic_and_write_back_exactly() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let fixtures = common::all_fixtures();
    let mut dir = Directory::new();
    let mut n = 0;
    for round in 0..300 {
        for (name, bytes) in &fixtures {
            let m = mangle(&mut rng, bytes);
            let card = Card::from_bytes(&m);
            assert_eq!(card.bytes(), &m[..], "{name} round {round}");
            assert!(!card.contact().display_name.is_empty());
            let _ = card.photo_bytes();
            dir.put(ContactId::new("b", &format!("{n}")), card);
            n += 1;
        }
    }
    for q in ["a", "mara", "555 01", "+1 555", "\u{e9}", "x@"] {
        let _ = dir.search(q, Scope::All);
    }
    assert_eq!(dir.len(), n);
}

#[test]
fn every_prefix_of_every_fixture_reads_and_writes_back() {
    for (name, bytes) in common::all_fixtures() {
        for cut in 0..=bytes.len() {
            let card = Card::from_bytes(&bytes[..cut]);
            assert_eq!(card.bytes(), &bytes[..cut], "{name} cut {cut}");
        }
    }
}
