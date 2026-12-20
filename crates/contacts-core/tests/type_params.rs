//! TYPE parameters survive relabeling and "preferred" changes, quotes included.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// A quoted TYPE word that needs its quotes: without them the `:` or `;` ends the parameter and the number is lost.
#[test]
fn a_type_word_with_a_colon_or_semicolon_keeps_its_quotes() {
    for ty in ["\"dept:x\"", "\"a;b\"", "\"dept:x\",VOICE"] {
        let o = c3(&format!("TEL;TYPE={ty}:111\r\n"));
        assert_eq!(o.contact().phones[0].value, "111");
        let mut f = Form::from_card(&o);
        f.phones[0].preferred = true;
        let e = apply(&o, &f);
        assert_eq!(e.contact().phones[0].value, "111", "{}", text(&e));
        assert!(e.contact().phones[0].preferred);
    }
}

#[test]
fn a_quoted_list_in_4_0_keeps_a_word_that_needs_quotes() {
    let o = cv("4.0", "TEL;TYPE=\"home,dept:x\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("work");
    let e = apply(&o, &f);
    assert_eq!(e.contact().phones[0].value, "111", "{}", text(&e));
    assert_eq!(e.contact().phones[0].label.name, "work");

    let o = cv("4.0", "TEL;TYPE=\"pref,dept:x\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = !f.phones[0].preferred;
    let e = apply(&o, &f);
    assert_eq!(e.contact().phones[0].value, "111", "{}", text(&e));
}

#[test]
fn every_type_form_round_trips_a_label_and_preferred() {
    for v in ["2.1", "3.0", "4.0"] {
        for ty in [
            "TYPE=HOME,VOICE",
            "TYPE=\"HOME,VOICE\"",
            "TYPE=\"HOME\",\"VOICE\"",
            "TYPE=HOME;TYPE=VOICE",
            "TYPE=\"voice\",\"msg\"",
            "TYPE=\"\"",
            "TYPE=",
        ] {
            for lab in ["work", "home fax", "other", ""] {
                for pref in [false, true] {
                    let o = cv(v, &format!("TEL;{ty}:111\r\n"));
                    let mut f = Form::from_card(&o);
                    f.phones[0].label = if lab.is_empty() {
                        Label::default()
                    } else {
                        Label::known(lab)
                    };
                    f.phones[0].preferred = pref;
                    let e = apply(&o, &f);
                    let p = &e.contact().phones[0];
                    assert_eq!(
                        (p.value.as_str(), p.label.name.as_str(), p.preferred),
                        ("111", lab, pref),
                        "{v} {ty}: {}",
                        text(&e)
                    );
                    if v == "3.0" && e.bytes() != o.bytes() {
                        assert!(!text(&e).contains('"'), "{}", text(&e));
                    }
                }
            }
        }
    }
}
