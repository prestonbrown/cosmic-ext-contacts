#![allow(dead_code)]
use contacts_core::Card;

/// The physical lines of a card, each with its ending.
pub fn physical(c: &Card) -> Vec<Vec<u8>> {
    c.bytes()
        .split_inclusive(|&b| b == b'\n')
        .map(<[u8]>::to_vec)
        .collect()
}

/// What changed between two cards: the lines left after the common start and end are cut away.
pub fn changed(a: &Card, b: &Card) -> (Vec<String>, Vec<String>) {
    let (x, y) = (physical(a), physical(b));
    let mut s = 0;
    while s < x.len() && s < y.len() && x[s] == y[s] {
        s += 1;
    }
    let mut e = 0;
    while e < x.len() - s && e < y.len() - s && x[x.len() - 1 - e] == y[y.len() - 1 - e] {
        e += 1;
    }
    let show = |v: &[Vec<u8>]| {
        v.iter()
            .map(|l| String::from_utf8_lossy(l).trim_end().to_string())
            .collect()
    };
    (show(&x[s..x.len() - e]), show(&y[s..y.len() - e]))
}

pub fn text(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
