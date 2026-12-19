//! Building a card with many related names must stay fast with a large address book: the card is rebuilt on every
//! redraw (goal: 16.7 ms a frame).
use std::time::Instant;

use contacts_core::{ContactId, Directory};
use cosmic_ext_contacts::actions::{Handlers, MapChoice};
use cosmic_ext_contacts::card::{self, Ctx};
use cosmic_ext_contacts::settings::NameOrder;

fn put(d: &mut Directory, uid: &str, text: &str) {
    d.put(
        ContactId::new("b", uid),
        contacts_core::Card::parse(&format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\n{text}END:VCARD\r\n"
        )),
    );
}

fn build_ms(d: &Directory, uid: &str) -> (f64, usize) {
    let entry = d.get(&ContactId::new("b", uid)).unwrap();
    let ctx = Ctx {
        dir: d,
        name_order: NameOrder::FirstLast,
        map: MapChoice::Automatic,
        handlers: Handlers {
            tel: true,
            sms: true,
            geo: true,
        },
        book_name: None,
        read_only: false,
    };
    let t = Instant::now();
    let v = card::build(entry, &ctx);
    let opens = v.fields.iter().filter(|f| f.click.is_some()).count();
    (t.elapsed().as_secs_f64() * 1000.0, opens)
}

#[test]
fn two_hundred_related_names_in_twenty_thousand_contacts() {
    let mut d = Directory::new();
    for n in 0..20_000 {
        put(
            &mut d,
            &format!("u{n}"),
            &format!(
                "FN:Given{n} Family{}\r\nN:Family{};Given{n};;;\r\n",
                n % 997,
                n % 997
            ),
        );
    }
    let related: String = (0..200)
        .map(|n| {
            format!(
                "RELATED;TYPE=friend:Given{} Family{}\r\n",
                n * 90,
                (n * 90) % 997
            )
        })
        .collect();
    put(&mut d, "hub", &format!("FN:Hub Person\r\n{related}"));
    let (ms, opens) = build_ms(&d, "hub");
    eprintln!("build with 200 related names: {ms:.1} ms");
    // Every name is unique, so every related field opens its contact.
    assert!(opens >= 200);
    assert!(ms < 50.0, "{ms} ms");
}
