//! Merge and undo cases where a wrong answer loses or invents an edit, each with the smallest input that shows it.
mod common;
use common::cards::*;
use contacts_core::*;

/// A picture that cannot be decoded is unknown, not "no picture": removing it is neither done nor confirmed.
#[test]
fn an_undecodable_embedded_picture_is_not_an_absent_one() {
    let card = c3("PHOTO;ENCODING=b;TYPE=PNG:!!not base64!!\r\n");
    let mut e = Edit::begin(&card, &NoPhotos);
    e.form.photo = PhotoEdit::Remove;
    assert!(!e.merge(&card, &NoPhotos).is_clean());
    assert_eq!(e.missing(&card, &NoPhotos), vec![Field::Photo]);
}

/// The scheme of a picture link is case-insensitive.
#[test]
fn a_file_link_in_capitals_is_read_like_one_in_lower_case() {
    let link = "FILE:///d/p.png";
    let card = c3(&format!("PHOTO;VALUE=uri:{link}\r\n"));
    let old = disk(&[(link, &[1])]);
    let mut e = Edit::begin(&card, &old);
    e.form.photo = png(&[2]);
    let saved = disk(&[(link, &[2])]);
    assert_eq!(e.missing(&card, &saved), vec![]);
    assert!(e.merge(&card, &old).is_clean());
    assert_eq!(e.missing(&card, &old), vec![Field::Photo]);
}

/// I delete a number; they marked the same number preferred. Neither side's change may vanish unseen.
#[test]
fn deleting_a_number_they_marked_preferred_clashes() {
    let o = c3("TEL;TYPE=HOME:111\r\n");
    let th = c3("TEL;TYPE=HOME,PREF:111\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.phones.clear();
    let m = e.merge(&th, &NoPhotos);
    let fields: Vec<_> = m.clashes.iter().map(|c| c.field.clone()).collect();
    assert_eq!(fields.len(), 1, "{fields:?}");
    assert!(matches!(
        fields[0],
        Field::Entry {
            list: ListKind::Phones,
            part: Part::Whole,
            ..
        }
    ));
}

/// Both sides add the same number; one of them marks it preferred. One entry stays, with the mark.
#[test]
fn the_same_number_added_by_both_sides_keeps_the_preferred_mark() {
    for (mine_pref, theirs_pref) in [(true, false), (false, true)] {
        let o = c3("");
        let th = c3(&format!(
            "TEL;TYPE=HOME{}:111\r\n",
            if theirs_pref { ",PREF" } else { "" }
        ));
        let mut e = Edit::begin(&o, &NoPhotos);
        let mut item = Item::new("111".to_string(), Label::known("home"));
        item.preferred = mine_pref;
        e.form.phones.push(item);
        let m = e.merge(&th, &NoPhotos);
        assert!(m.is_clean());
        let r = m.apply(&th);
        let p = &r.contact().phones;
        assert_eq!(p.len(), 1, "{}", text(&r));
        assert!(p[0].preferred, "mine {mine_pref} theirs {theirs_pref}");
    }
}

fn saved_and_undone(
    original: &str,
    change: impl Fn(&mut Form),
    theirs_after: impl Fn(&Card) -> Card,
) -> (Card, Merged) {
    let o = c3(original);
    let mut e = Edit::begin(&o, &NoPhotos);
    change(&mut e.form);
    let saved = e.card();
    let current = theirs_after(&saved);
    let m = e.undo(&saved, &NoPhotos).against(&current, &NoPhotos);
    (current, m)
}

/// An entry whose value and label both changed is still the same entry when undone: their mark on it combines with
/// my revert, and the hidden parameter stays.
#[test]
fn undoing_a_value_and_label_change_finds_the_entry_across_labels() {
    let (current, m) = saved_and_undone(
        "TEL;TYPE=HOME;X-P=1:111\r\n",
        |f| {
            f.phones[0].value = "333".into();
            f.phones[0].label = Label::known("work");
        },
        |s| Card::parse(&text(s).replace("TYPE=WORK", "TYPE=WORK,PREF")),
    );
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert!(current.contact().phones[0].preferred, "{}", text(&current));
    let r = m.apply(&current);
    let p = &r.contact().phones;
    assert_eq!(p.len(), 1, "{}", text(&r));
    assert_eq!(
        (
            p[0].value.as_str(),
            p[0].label.name.as_str(),
            p[0].preferred
        ),
        ("111", "home", true)
    );
    assert!(text(&r).contains("X-P=1"), "{}", text(&r));
}

/// Two numbers deleted and one added: nothing says the new one is an edit of either, so undo does not turn it into one.
#[test]
fn undo_does_not_pair_entries_when_the_counts_differ() {
    let (current, m) = saved_and_undone(
        "TEL;TYPE=HOME;X-P=1:111\r\nTEL;TYPE=WORK;X-P=2:222\r\n",
        |f| {
            f.phones.clear();
            f.phones
                .push(Item::new("999".into(), Label::known("mobile")));
        },
        |s| s.clone(),
    );
    assert!(m.is_clean(), "{:?}", m.clashes);
    let r = text(&m.apply(&current));
    assert!(r.contains("X-P=1") && r.contains("X-P=2"), "{r}");
    assert!(!r.contains("999"), "{r}");
}

/// I change a number; they add the same number as a preferred entry of their own. One entry stays, with the mark.
#[test]
fn a_number_they_add_that_equals_my_edit_keeps_their_preferred_mark() {
    let o = c3("TEL;TYPE=HOME:111\r\n");
    let th = c3("TEL;TYPE=HOME:111\r\nTEL;TYPE=HOME,PREF:222\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.phones[0].value = "222".into();
    let m = e.merge(&th, &NoPhotos);
    assert!(m.is_clean(), "{:?}", m.clashes);
    let r = m.apply(&th);
    let p = &r.contact().phones;
    assert_eq!(p.len(), 1, "{}", text(&r));
    assert!(p[0].preferred && p[0].value == "222", "{}", text(&r));
}
