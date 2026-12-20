//! The budget: apply and merge take under 1 ms for an ordinary card, even in a debug build.

use contacts_core::raw::*;
use contacts_core::*;
use std::time::Instant;

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Jamie Sample\r\nN:Sample;Jamie;;;\r\nEMAIL;TYPE=HOME:jamie@example.com\r\nEMAIL;TYPE=WORK:j@work.example.com\r\nTEL;TYPE=CELL:+1 555-0100\r\nitem2.TEL:+1 555-0101\r\nitem2.X-ABLabel:Cabin\r\nADR;TYPE=HOME:;;1 Main St;Sampleton;ST;00000;USA\r\nORG:Example Co\r\nBDAY:19800402\r\nNOTE:Met at the fair\r\nCATEGORIES:A,B\r\nX-EVOLUTION-WEBDAV-ETAG:\"e1\"\r\nEND:VCARD\r\n";

fn average_us(mut f: impl FnMut()) -> f64 {
    for _ in 0..20 {
        f();
    }
    let t = Instant::now();
    for _ in 0..300 {
        f();
    }
    t.elapsed().as_secs_f64() * 1e6 / 300.0
}

#[test]
fn apply_and_merge_stay_under_a_millisecond() {
    let base = Card::parse(CARD);
    let mut mine = Form::from_card(&base);
    mine.name.given = "Jaime".into();
    mine.phones[0].value = "+1 555-0199".into();
    mine.emails
        .push(Item::new("new@example.com".into(), Label::known("work")));
    let theirs = Card::parse(
        &CARD
            .replace("e1", "e2")
            .replace("NOTE:Met at the fair", "NOTE:changed"),
    );
    let apply_us = average_us(|| {
        std::hint::black_box(apply(&base, &mine));
    });
    let merge_us = average_us(|| {
        let m = merge(&base, &mine, &theirs);
        std::hint::black_box(m.apply(&theirs));
    });
    assert!(apply_us < 1000.0, "apply took {apply_us:.0} us");
    assert!(merge_us < 1000.0, "merge and apply took {merge_us:.0} us");
}
