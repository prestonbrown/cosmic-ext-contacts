//! The UID the worker keys a card by is the UID the contact model reads.
use contacts_core::Card;

#[test]
fn the_worker_and_the_model_read_the_same_uid() {
    for uid in [
        "plain-1",
        "h\\,comma",
        "h\\;semi",
        "back\\\\slash",
        "  padded  ",
        "tab\\nnl",
        "trailing\\",
        "\u{e9}\u{20ac}",
        "urn:uuid:1234",
    ] {
        let text =
            format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:Ann Test\r\nEND:VCARD\r\n");
        let from_model = Card::parse(&text).contact().uid.clone();
        assert_eq!(eds::card_uid(&text), Some(from_model), "{uid:?}");
    }
}

#[test]
fn explicit_expected_values() {
    let uid = |u: &str| eds::card_uid(&format!("BEGIN:VCARD\r\nUID:{u}\r\nEND:VCARD\r\n")).unwrap();
    assert_eq!(uid("h\\,comma"), "h,comma");
    assert_eq!(uid("h\\;semi"), "h;semi");
}
