//! Repairs made to a card just before it goes to EDS, which would otherwise damage three things (docs/DESIGN.md,
//! Saving, step 3): it adds `X-EVOLUTION-E164` to phones, writes `https:` as `https\:`, and mishandles `data:` photos.

use crate::Card;
use crate::document::eol_len;
use crate::plan::Plan;
use crate::write::{RawLine, card_eol, encode_b64};

/// The card with phones cleaned of `X-EVOLUTION-E164`, `http:` and `https:` links written with a plain colon, and
/// `data:` photos written as `PHOTO;ENCODING=b;TYPE=…`. A card that needs none of it comes back unchanged.
pub fn repair(card: &Card) -> Card {
    let doc = card.document();
    let eol = card_eol(doc);
    let mut plan = Plan::default();
    for i in 0..doc.len() {
        let Some(logical) = doc.logical(i) else {
            continue;
        };
        let Some(mut rl) = RawLine::parse(&logical) else {
            continue;
        };
        let mut changed = false;
        let name = rl.name().to_ascii_uppercase();
        if name == b"TEL" && rl.has_param("X-EVOLUTION-E164") {
            rl.remove_param("X-EVOLUTION-E164");
            changed = true;
        }
        for scheme in [&b"https\\:"[..], b"http\\:"] {
            if rl.value.len() >= scheme.len()
                && rl.value[..scheme.len()].eq_ignore_ascii_case(scheme)
            {
                rl.value.remove(scheme.len() - 2);
                changed = true;
                break;
            }
        }
        if name == b"PHOTO"
            && rl.value.len() >= 5
            && rl.value[..5].eq_ignore_ascii_case(b"data:")
            && let Some(fixed) = photo_from_data_uri(&rl)
        {
            rl = fixed;
            changed = true;
        }
        if changed {
            let line = doc.line(i).unwrap_or_default();
            plan.replace(i, rl.to_bytes(eol, &line[line.len() - eol_len(line)..]));
        }
    }
    if plan.is_empty() {
        return card.clone();
    }
    let end = (0..doc.len()).rev().find(|&i| {
        doc.logical(i)
            .is_some_and(|l| l.trim_ascii().eq_ignore_ascii_case(b"END:VCARD"))
    });
    Card::from_bytes(&plan.write(doc, end, eol))
}

fn photo_from_data_uri(rl: &RawLine) -> Option<RawLine> {
    let v = rl.value.trim_ascii();
    let comma = v.iter().position(|&b| b == b',')?;
    let head = std::str::from_utf8(&v[5..comma]).ok()?;
    let data = &v[comma + 1..];
    let is_b64 = head.to_ascii_lowercase().contains(";base64");
    let mime = head.split(';').next().unwrap_or("");
    let payload = if is_b64 {
        data.iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect()
    } else {
        encode_b64(&crate::model::percent_decode(data)).into_bytes()
    };
    let mut tokens = vec![rl.tokens[0].clone(), b"ENCODING=b".to_vec()];
    if let Some(sub) = mime.split('/').nth(1).filter(|s| !s.is_empty()) {
        tokens.push(format!("TYPE={}", sub.to_ascii_uppercase()).into_bytes());
    }
    let dropped = ["ENCODING", "VALUE", "TYPE", "MEDIATYPE"];
    for t in &rl.tokens[1..] {
        let n = t.split(|&b| b == b'=').next().unwrap_or(t);
        if !dropped.iter().any(|d| n.eq_ignore_ascii_case(d.as_bytes())) && t.contains(&b'=') {
            tokens.push(t.clone());
        }
    }
    Some(RawLine {
        tokens,
        value: payload,
    })
}
