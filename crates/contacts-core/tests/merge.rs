//! Three-way merge, undo and "is this edit in that card".

mod common;
use common::edit::{changed, text};
use contacts_core::raw::*;
use contacts_core::*;
use std::collections::HashSet;

const BASE: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:m-1\r\nFN:Jamie Sample\r\nN:Sample;Jamie;;;\r\nTEL;TYPE=CELL:555 0100\r\nTEL;TYPE=WORK:555 0101\r\nEMAIL;TYPE=HOME:jamie@example.com\r\nEMAIL;TYPE=WORK:jamie@work.example.com\r\nORG:Example Co\r\nNOTE:hello\r\nCATEGORIES:A,B\r\nX-EVOLUTION-WEBDAV-ETAG:\"etag-1\"\r\nEND:VCARD\r\n";

fn base() -> Card {
    Card::parse(BASE)
}

fn with(old: &str, new: &str) -> Card {
    assert!(BASE.contains(old), "{old}");
    Card::parse(&BASE.replace(old, new))
}

#[test]
fn different_fields_combine_and_the_server_lines_survive() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.name.given = "Jaime".into();
    // Theirs changed the title, the phone and the etag.
    let theirs = Card::parse(
        &BASE
            .replace("TEL;TYPE=CELL:555 0100", "TEL;TYPE=CELL:555 0199")
            .replace("ORG:Example Co", "ORG:Example Co\r\nTITLE:Boss")
            .replace("etag-1", "etag-2"),
    );
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean(), "{:?}", m.clashes);
    let out = m.apply(&theirs);
    let (old, new) = changed(&theirs, &out);
    assert_eq!(old, vec!["FN:Jamie Sample", "N:Sample;Jamie;;;"]);
    assert_eq!(new, vec!["FN:Jaime Sample", "N:Sample;Jaime;;;"]);
    assert!(text(&out).contains("X-EVOLUTION-WEBDAV-ETAG:\"etag-2\"\r\n"));
    assert!(text(&out).contains("TEL;TYPE=CELL:555 0199\r\n"));
    assert!(text(&out).contains("TITLE:Boss\r\n"));
}

#[test]
fn the_same_field_changed_on_both_sides_is_a_clash_with_both_values() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.title = "Mine title".into();
    mine.notes = "mine note".into();
    let theirs = Card::parse(
        &BASE
            .replace("ORG:Example Co", "ORG:Example Co\r\nTITLE:Their title")
            .replace("NOTE:hello", "NOTE:their note"),
    );
    let m = merge(&b, &mine, &theirs);
    assert_eq!(
        m.clashes,
        vec![
            Clash {
                field: Field::Title,
                mine: "Mine title".into(),
                theirs: "Their title".into()
            },
            Clash {
                field: Field::Notes,
                mine: "mine note".into(),
                theirs: "their note".into()
            },
        ]
    );
    // Mine is the default; Theirs is one choice away.
    assert_eq!(m.form.title, "Mine title");
    let pick: HashSet<Field> = [Field::Notes].into();
    let m2 = merge_choosing(&b, &mine, &theirs, &pick);
    assert_eq!(m2.form.notes, "their note");
    assert_eq!(m2.form.title, "Mine title");
    let out = m2.apply(&theirs);
    assert_eq!(out.contact().notes, "their note");
    assert_eq!(out.contact().title, "Mine title");
}

#[test]
fn the_same_change_on_both_sides_is_not_a_clash() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.notes = "same".into();
    let theirs = with("NOTE:hello", "NOTE:same");
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    assert_eq!(m.apply(&theirs).bytes(), theirs.bytes());
}

#[test]
fn reordered_repeated_fields_are_not_a_change_and_edits_find_their_entry() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.emails[0].value = "jamie@new.example.com".into();
    let theirs = Card::parse(&BASE.replace(
        "EMAIL;TYPE=HOME:jamie@example.com\r\nEMAIL;TYPE=WORK:jamie@work.example.com\r\n",
        "EMAIL;TYPE=WORK:jamie@work.example.com\r\nEMAIL;TYPE=HOME:jamie@example.com\r\n",
    ));
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    let out = m.apply(&theirs);
    assert_eq!(
        text(&out),
        text(&theirs).replace(
            "TYPE=HOME:jamie@example.com",
            "TYPE=HOME:jamie@new.example.com"
        )
    );
}

#[test]
fn matching_ignores_formatting_of_the_value() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones[0].label = Label::known("home");
    // Theirs rewrote the number's punctuation; the label edit still lands on that entry.
    let theirs = with("TEL;TYPE=CELL:555 0100", "TEL;TYPE=CELL:(555) 0100");
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean(), "{:?}", m.clashes);
    let out = m.apply(&theirs);
    assert_eq!(out.contact().phones[0].value, "(555) 0100");
    assert_eq!(out.contact().phones[0].label, Label::known("home"));
}

#[test]
fn label_and_value_of_one_entry_combine() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones[1].label = Label::known("home");
    let theirs = with("TEL;TYPE=WORK:555 0101", "TEL;TYPE=WORK:555 0188");
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    let out = m.apply(&theirs);
    assert_eq!(out.contact().phones[1].value, "555 0188");
    assert_eq!(out.contact().phones[1].label, Label::known("home"));
}

#[test]
fn the_same_value_edited_two_ways_clashes() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones[1].value = "555 0111".into();
    let theirs = with("TEL;TYPE=WORK:555 0101", "TEL;TYPE=WORK:555 0188");
    let m = merge(&b, &mine, &theirs);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(
        (m.clashes[0].mine.as_str(), m.clashes[0].theirs.as_str()),
        ("555 0111", "555 0188")
    );
    assert_eq!(m.apply(&theirs).contact().phones[1].value, "555 0111");
    let pick: HashSet<Field> = [m.clashes[0].field.clone()].into();
    let m2 = merge_choosing(&b, &mine, &theirs, &pick);
    assert_eq!(m2.apply(&theirs).bytes(), theirs.bytes());
}

#[test]
fn a_deletion_is_applied_to_theirs() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones.remove(0);
    let theirs = with("ORG:Example Co", "ORG:Example Co\r\nTITLE:Boss");
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    let (old, new) = changed(&theirs, &m.apply(&theirs));
    assert_eq!(old, vec!["TEL;TYPE=CELL:555 0100"]);
    assert!(new.is_empty());
}

#[test]
fn deleting_what_theirs_changed_is_a_clash_and_theirs_is_one_click_away() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones.remove(0);
    // Theirs changed the first phone's label, so it differs from the base.
    let theirs = with("TEL;TYPE=CELL:555 0100", "TEL;TYPE=HOME:555 0100");
    let m = merge(&b, &mine, &theirs);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(m.clashes[0].mine, "");
    assert_eq!(m.clashes[0].theirs, "555 0100");
    assert_eq!(m.apply(&theirs).contact().phones.len(), 1);
    let pick: HashSet<Field> = [m.clashes[0].field.clone()].into();
    let kept = merge_choosing(&b, &mine, &theirs, &pick).apply(&theirs);
    assert_eq!(kept.contact().phones.len(), 2);
}

#[test]
fn editing_what_theirs_deleted_is_a_clash_and_mine_is_added_back() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones[1].value = "555 0177".into();
    let theirs = with("TEL;TYPE=WORK:555 0101\r\n", "");
    let m = merge(&b, &mine, &theirs);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(m.clashes[0].theirs, "");
    let out = m.apply(&theirs);
    assert_eq!(out.contact().phones.len(), 2);
    assert_eq!(out.contact().phones[1].value, "555 0177");
}

#[test]
fn both_sides_adding_the_same_entry_gives_one() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.phones
        .push(Item::new("555 0150".into(), Label::known("home")));
    let theirs = with(
        "TEL;TYPE=WORK:555 0101",
        "TEL;TYPE=WORK:555 0101\r\nTEL;TYPE=HOME:555-0150",
    );
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    assert_eq!(m.apply(&theirs).bytes(), theirs.bytes());
}

#[test]
fn groups_combine_as_sets() {
    let b = base();
    let mut mine = Form::from_card(&b);
    mine.categories = vec!["B".into(), "Mine".into()];
    let theirs = with("CATEGORIES:A,B", "CATEGORIES:A,B,Theirs");
    let m = merge(&b, &mine, &theirs);
    assert!(m.is_clean());
    assert_eq!(
        m.apply(&theirs).contact().categories,
        vec!["B", "Theirs", "Mine"]
    );
}

#[test]
fn a_photo_change_against_another_picture_clashes() {
    let with_photo = BASE.replace(
        "NOTE:hello",
        "NOTE:hello\r\nPHOTO;ENCODING=b;TYPE=JPEG:AQIDBA==",
    );
    let b = Card::parse(&with_photo);
    let mut mine = Form::from_card(&b);
    mine.photo = PhotoEdit::Remove;
    let other = Card::parse(&with_photo.replace("AQIDBA==", "BQYHCA=="));
    let m = merge(&b, &mine, &other);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(m.clashes[0].field, Field::Photo);
}

#[test]
fn a_photo_that_became_a_file_link_cannot_be_compared_so_my_change_clashes() {
    let with_photo = BASE.replace(
        "NOTE:hello",
        "NOTE:hello\r\nPHOTO;ENCODING=b;TYPE=JPEG:AQIDBA==",
    );
    let b = Card::parse(&with_photo);
    let mut mine = Form::from_card(&b);
    mine.photo = PhotoEdit::Remove;
    let moved = Card::parse(&with_photo.replace(
        "PHOTO;ENCODING=b;TYPE=JPEG:AQIDBA==",
        "PHOTO;VALUE=uri:file:///home/x/photo.jpg",
    ));
    let m = merge(&b, &mine, &moved);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(m.clashes[0].field, Field::Photo);
    // With the bytes behind the link, the same picture is the same.
    let bytes = |_: &str| Some(vec![1, 2, 3, 4]);
    let pics = Pictures {
        reader: &bytes,
        base: None,
    };
    assert!(merge_with(&b, &mine, &moved, &pics).is_clean());
    // A link alone says nothing, even the same link on both sides.
    let mut mine = Form::from_card(&moved);
    mine.photo = PhotoEdit::Remove;
    assert!(!merge(&moved, &mine, &moved).is_clean());
}

#[test]
fn undo_reverts_only_what_the_edit_changed() {
    let before = base();
    let mut f = Form::from_card(&before);
    f.name.given = "Jaime".into();
    f.phones
        .push(Item::new("555 0150".into(), Label::known("home")));
    f.phones[0].value = "555 0111".into();
    let after = apply(&before, &f);
    let undo = Undo::new(&before, &after);

    // Someone else added an email and changed a note since.
    let current = Card::parse(&text(&after).replace(
        "NOTE:hello",
        "NOTE:changed\r\nEMAIL;TYPE=OTHER:other@example.com",
    ));
    let m = undo.against(&current, &NoPhotos);
    assert!(m.is_clean(), "{:?}", m.clashes);
    let out = m.apply(&current);
    assert_eq!(out.contact().name.given, "Jamie");
    assert_eq!(out.contact().phones.len(), 2);
    assert_eq!(out.contact().phones[0].value, "555 0100");
    assert_eq!(out.contact().notes, "changed");
    assert_eq!(out.contact().emails.len(), 3);
}

#[test]
fn undo_against_a_later_change_to_the_same_field_clashes() {
    let before = base();
    let mut f = Form::from_card(&before);
    f.name.given = "Jaime".into();
    let after = apply(&before, &f);
    let current = Card::parse(&text(&after).replace("N:Sample;Jaime;;;", "N:Sample;Jay;;;"));
    let m = Undo::new(&before, &after).against(&current, &NoPhotos);
    assert_eq!(m.clashes.len(), 1);
    assert_eq!(m.clashes[0].field, Field::Given);
    assert_eq!(
        (m.clashes[0].mine.as_str(), m.clashes[0].theirs.as_str()),
        ("Jamie", "Jay")
    );
}

#[test]
fn undo_puts_back_a_deleted_entry() {
    let before = base();
    let mut f = Form::from_card(&before);
    f.emails.remove(1);
    let after = apply(&before, &f);
    let m = Undo::new(&before, &after).against(&after, &NoPhotos);
    let out = m.apply(&after);
    assert_eq!(out.contact().emails.len(), 2);
    assert_eq!(out.contact().emails[1].value, "jamie@work.example.com");
}

// ---- edit_present ----

fn edit(f: impl Fn(&mut Form)) -> (Card, Card) {
    let b = base();
    let mut form = Form::from_card(&b);
    f(&mut form);
    let a = apply(&b, &form);
    (b, a)
}

#[test]
fn an_edit_is_present_in_the_card_it_made() {
    let (o, e) = edit(|f| {
        f.name.given = "Jaime".into();
        f.phones
            .push(Item::new("555 0150".into(), Label::known("home")));
    });
    assert!(edit_present(&o, &e, &e));
    assert!(!edit_present(&o, &e, &o));
}

#[test]
fn an_edit_survives_what_eds_does_on_the_way() {
    let (o, e) = edit(|f| {
        f.phones[0].value = "555 0111".into();
        f.emails[0].value = "j@new.example.com".into();
        f.notes = "a;b".into();
    });
    // Reordered parameters, extra X-EVOLUTION lines, another escape, an E164 parameter, lines dropped.
    let eds = text(&e)
        .replace(
            "TEL;TYPE=CELL:555 0111",
            "TEL;X-EVOLUTION-E164=+15550111;TYPE=CELL:555 0111",
        )
        .replace("EMAIL;TYPE=HOME:", "EMAIL;TYPE=HOME;X-EVOLUTION-UI-SLOT=1:")
        .replace(
            "UID:m-1\r\n",
            "UID:m-1\r\nX-EVOLUTION-FILE-AS:Sample\\, Jamie\r\n",
        );
    assert!(edit_present(&o, &e, &Card::parse(&eds)));
}

#[test]
fn a_lost_value_is_never_tolerated() {
    let (o, e) = edit(|f| {
        f.phones[0].value = "555 0111".into();
        f.emails[0].value = "j@new.example.com".into();
    });
    let lost_phone = Card::parse(&text(&e).replace("555 0111", "555 0100"));
    // The new number is missing and the old one is back.
    assert_eq!(edit_missing(&o, &e, &lost_phone).len(), 2);
    let lost_email = Card::parse(&text(&e).replace("j@new.example.com", "jamie@example.com"));
    assert!(!edit_present(&o, &e, &lost_email));
    let off_by_a_digit = Card::parse(&text(&e).replace("555 0111", "555 0112"));
    assert!(!edit_present(&o, &e, &off_by_a_digit));
}

#[test]
fn removed_entries_must_be_gone() {
    let (o, e) = edit(|f| {
        f.phones.remove(0);
    });
    assert!(edit_present(&o, &e, &e));
    assert!(!edit_present(&o, &e, &o));
}

#[test]
fn duplicates_count() {
    let o = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:D\nTEL:555 1\nEND:VCARD\n");
    let e = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:D\nTEL:555 1\nTEL:555 1\nEND:VCARD\n");
    assert!(edit_present(&o, &e, &e));
    assert!(!edit_present(&o, &e, &o));
}

#[test]
fn a_photo_moved_to_a_link_still_counts_but_a_missing_one_does_not() {
    let o = base();
    let mut f = Form::from_card(&o);
    f.photo = PhotoEdit::Replace {
        bytes: vec![1, 2, 3, 4],
        mime: "image/jpeg".into(),
    };
    let e = apply(&o, &f);
    let moved = Card::parse(&text(&e).replace(
        &text(&e)[text(&e).find("PHOTO").unwrap()..text(&e).find("END:VCARD").unwrap()],
        "PHOTO;VALUE=uri:file:///x/p.jpg\r\n",
    ));
    assert!(moved.contact().photo.is_some());
    let bytes = |_: &str| Some(vec![1, 2, 3, 4]);
    assert!(edit_present_with(&o, &e, &moved, &bytes));
    assert!(!edit_present(&o, &e, &moved));
    assert!(!edit_present(&o, &e, &o));
    let other = apply(&o, &{
        let mut g = Form::from_card(&o);
        g.photo = PhotoEdit::Replace {
            bytes: vec![9, 9],
            mime: "image/jpeg".into(),
        };
        g
    });
    assert!(!edit_present(&o, &e, &other));
}

#[test]
fn a_birthday_not_fully_picked_does_not_clash_with_theirs() {
    let base = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann\r\nEND:VCARD\r\n";
    let theirs =
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann\r\nBDAY:1980-04-02\r\nEND:VCARD\r\n";
    let mut edit =
        contacts_core::Edit::begin(&contacts_core::Card::parse(base), &contacts_core::NoPhotos);
    edit.form.birthday = Some(contacts_core::PartialDate {
        year: None,
        month: 3,
        day: 0,
    });
    let merged = edit.merge(
        &contacts_core::Card::parse(theirs),
        &contacts_core::NoPhotos,
    );
    assert!(merged.is_clean());
    assert_eq!(merged.form.birthday.map(|d| (d.month, d.day)), Some((4, 2)));
}
