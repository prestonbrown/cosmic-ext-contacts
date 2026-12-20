//! Times apply and merge on an ordinary card: `cargo run --release --example edit_bench`.

use contacts_core::*;
use std::time::Instant;

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Dr. Jamie Q. Sample Jr.\r\nN:Sample;Jamie;Q.;Dr.;Jr.\r\nNICKNAME:Jay\r\nEMAIL;TYPE=INTERNET;TYPE=HOME:jamie@example.com\r\nEMAIL;TYPE=INTERNET;TYPE=WORK:jamie.sample@work.example.com\r\nitem1.EMAIL;TYPE=INTERNET:boat@example.com\r\nitem1.X-ABLabel:Boat club\r\nTEL;TYPE=CELL:+1 555-0100\r\nitem2.TEL:+1 555-0101\r\nitem2.X-ABLabel:Cabin\r\nADR;TYPE=HOME:;;1 Main St\\nApt 2;Sampleton;ST;00000;USA\r\nORG:Example Co;Research\r\nTITLE:Engineer\r\nBDAY:19800402\r\nitem3.URL:https\\://example.com/jamie\r\nitem3.X-ABLabel:PROFILE\r\nNOTE:Met at the fair\\, 2019\\nLikes tea\\; not coffee\r\nCATEGORIES:myContacts,starred,Book club\r\nX-EVOLUTION-WEBDAV-ETAG:\"etag\"\r\nEND:VCARD\r\n";

fn time(name: &str, n: u32, mut f: impl FnMut()) {
    for _ in 0..20 {
        f();
    }
    let t = Instant::now();
    for _ in 0..n {
        f();
    }
    println!(
        "{name}: {:.1} us each",
        t.elapsed().as_secs_f64() * 1e6 / f64::from(n)
    );
}

fn main() {
    let base = Card::parse(CARD);
    let mut edit = Edit::begin(&base, &NoPhotos);
    let mine = &mut edit.form;
    mine.name.given = "Jaime".into();
    mine.phones[0].value = "+1 555-0199".into();
    mine.emails
        .push(Item::new("new@example.com".into(), Label::known("work")));
    mine.notes = "changed".into();
    let theirs = Card::parse(
        &CARD
            .replace("etag", "etag2")
            .replace("TITLE:Engineer", "TITLE:Boss"),
    );
    time("apply", 2000, || {
        std::hint::black_box(edit.card());
    });
    time("merge + apply", 2000, || {
        let m = edit.merge(&theirs, &NoPhotos);
        std::hint::black_box(m.apply(&theirs));
    });
    time("edit_present", 2000, || {
        std::hint::black_box(edit.missing(&theirs, &NoPhotos).is_empty());
    });
    time("repair", 2000, || {
        std::hint::black_box(repair(&base));
    });
}
