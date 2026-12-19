//! Broken cards mutated from the fixtures, with multi-byte characters, go through reading, display names, search and
//! the card model. Nothing may panic.
use std::time::{Duration, Instant};

use contacts_core::{Card, ContactId, Directory, Scope, SortOrder};
use cosmic_ext_contacts::actions::{Handlers, MapChoice};
use cosmic_ext_contacts::card::{self, Ctx};
use cosmic_ext_contacts::names;
use cosmic_ext_contacts::settings::NameOrder;

/// xorshift64*, fixed seed.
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

const SNIPPETS: [&str; 24] = [
    "\r\n",
    "\n",
    " ",
    ":",
    ";",
    ",",
    "=",
    "\\",
    "\\n",
    "--",
    "-",
    "\u{20ac}",
    "\u{e9}",
    "\u{1f600}",
    "\u{202e}",
    "\u{200b}",
    "\u{4e2d}\u{6587}",
    "\u{301}",
    "BDAY:--a\u{20ac}\r\n",
    "X-ABDATE:--\u{e9}\u{e9}\r\n",
    "ANNIVERSARY:1990\u{20ac}0402\r\n",
    "EMAIL:\u{e9}<\u{20ac}>\r\n",
    "TEL:tel:\u{20ac}\r\n",
    "RELATED;TYPE=friend:\u{20ac}\u{e9}\r\n",
];

fn mutate(rng: &mut Rng, src: &str) -> String {
    let mut chars: Vec<char> = src.chars().collect();
    for _ in 0..1 + rng.below(6) {
        let mut at = rng.below(chars.len() + 1);
        match rng.below(3) {
            0 => {
                // Whole lines go in at a line start, so they read as properties.
                let s = SNIPPETS[rng.below(SNIPPETS.len())];
                if s.ends_with('\n') {
                    at = chars[..at]
                        .iter()
                        .rposition(|&c| c == '\n')
                        .map_or(0, |i| i + 1);
                }
                chars.splice(at..at, s.chars());
            }
            1 => {
                let end = (at + rng.below(30)).min(chars.len());
                chars.drain(at..end);
            }
            _ => {
                let end = (at + rng.below(50)).min(chars.len());
                let piece = chars[at..end].to_vec();
                let to = rng.below(chars.len() + 1);
                chars.splice(to..to, piece);
            }
        }
    }
    chars.into_iter().collect()
}

fn fixtures() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("crates/contacts-core/tests/fixtures");
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "vcf"))
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (
                name,
                String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned(),
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn mutated_fixtures_never_panic_in_any_layer() {
    let start = Instant::now();
    let mut rng = Rng(0xC0FF_EE12_3456_789A);
    let fixtures = fixtures();
    assert!(!fixtures.is_empty());
    let mut dir = Directory::new();
    let mut n = 0;
    for _ in 0..60 {
        for (_, text) in &fixtures {
            let m = mutate(&mut rng, text);
            let card = Card::parse(&m);
            let c = card.contact();
            for order in [NameOrder::FirstLast, NameOrder::LastFirst] {
                let _ = names::display_name(c, order);
            }
            let _ = names::contact_initials(c);
            let _ = names::subtitle(c);
            for sort in [SortOrder::First, SortOrder::Last] {
                let _ = names::jump_key(c, sort);
            }
            dir.put(ContactId::new("b", &n.to_string()), card);
            n += 1;
        }
    }
    for q in [
        "a",
        "ma\u{e9}",
        "\u{20ac}",
        "555 01",
        "x@",
        "--",
        "\u{4e2d}",
        "jos\u{e9}",
    ] {
        let _ = dir.search(q, Scope::All);
    }
    let _ = dir.groups();
    for id in (0..n).map(|i| ContactId::new("b", &i.to_string())) {
        let entry = dir.get(&id).unwrap();
        for order in [NameOrder::FirstLast, NameOrder::LastFirst] {
            let ctx = Ctx {
                dir: &dir,
                name_order: order,
                map: MapChoice::Automatic,
                handlers: Handlers {
                    tel: true,
                    sms: true,
                    geo: true,
                },
                book_name: Some("Personal".into()),
                read_only: false,
            };
            let _ = card::build(entry, &ctx);
        }
    }
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}
