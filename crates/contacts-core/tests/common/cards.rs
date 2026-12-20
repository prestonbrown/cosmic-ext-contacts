#![allow(dead_code)]
//! Small builders shared by the editing tests.
use contacts_core::{Card, PhotoEdit};
use std::collections::HashMap;

pub fn cv(version: &str, body: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:{version}\r\nFN:A\r\n{body}END:VCARD\r\n"
    ))
}
pub fn c3(body: &str) -> Card {
    cv("3.0", body)
}
pub fn text(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
pub fn png(bytes: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: bytes.to_vec(),
        mime: "image/png".into(),
    }
}
/// A reader over made-up files: link in, bytes out.
pub fn disk(files: &[(&str, &[u8])]) -> impl Fn(&str) -> Option<Vec<u8>> + use<> {
    let m: HashMap<String, Vec<u8>> = files
        .iter()
        .map(|(n, b)| (n.to_string(), b.to_vec()))
        .collect();
    move |l: &str| m.get(l).cloned()
}
pub const LINK: &str = "file:///d/p.png";
/// A 3.0 card whose picture is a `file:` link.
pub fn with_link() -> Card {
    c3(&format!("PHOTO;VALUE=uri:{LINK}\r\n"))
}
