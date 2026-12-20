//! Defects found in review, each as the input that showed it: values compared by meaning and by exact text,
//! pictures that are links, shared label groups, odd charsets, and edits that must stick.

use contacts_core::raw::*;
use contacts_core::*;
fn c3(b: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{b}END:VCARD\r\n"
    ))
}
fn c2(b: &str) -> Card {
    Card::parse(&format!("BEGIN:VCARD\r\nVERSION:2.1\r\n{b}END:VCARD\r\n"))
}
fn t(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
fn png(b: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: b.to_vec(),
        mime: "image/png".into(),
    }
}

#[test]
fn photo_replace_over_link_lost_but_present() {
    let o = c3("FN:A\r\nPHOTO;VALUE=uri:file:///tmp/old.jpg\r\n");
    let mut f = Form::from_card(&o);
    f.photo = png(&[1, 2, 3]);
    let e = apply(&o, &f);
    assert!(
        !edit_present(&o, &e, &o),
        "save lost, card still has the old picture, yet edit is 'present'"
    );
}
#[test]
fn photo_replace_over_data_read_back_as_a_file_link_is_unknown_so_missing() {
    // original embedded; current is EDS's link
    let o = c3("FN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:AQID\r\n");
    let mut f = Form::from_card(&o);
    f.photo = png(&[9, 9, 9]);
    let e = apply(&o, &f);
    let cur = c3("FN:A\r\nPHOTO;VALUE=uri:file:///tmp/old.png\r\n");
    // The link may or may not hold the new picture: unknown counts as missing.
    assert!(!edit_present(&o, &e, &cur));
}
#[test]
fn preferred_lost_but_present() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let mut f = Form::from_card(&o);
    f.phones[1].preferred = true;
    let e = apply(&o, &f);
    assert_ne!(e.bytes(), o.bytes());
    assert!(!edit_present(&o, &e, &o));
}
#[test]
fn vanity_number_lost_present() {
    let o = c3("FN:A\r\nTEL;TYPE=WORK:1-800-FLOWERS\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "1-800-PLUMBER".into();
    let e = apply(&o, &f);
    assert!(!edit_present(&o, &e, &o));
}
#[test]
fn vanity_number_merge() {
    let o = c3("FN:A\r\nTEL;TYPE=WORK:1-800-FLOWERS\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "1-800-PLUMBER".into();
    let m = merge(&o, &f, &o);
    assert!(m.is_clean());
    assert!(t(&m.apply(&o)).contains("PLUMBER"), "{}", t(&m.apply(&o)));
}
#[test]
fn category_rename_accent() {
    let o = c3("FN:A\r\nCATEGORIES:Resume,friends\r\n");
    let mut f = Form::from_card(&o);
    f.categories = vec!["Résumé".into(), "Friends".into()];
    assert!(t(&apply(&o, &f)).contains("Résumé"));
}
#[test]
fn nickname_accent_merge() {
    let o = c3("FN:A\r\nNICKNAME:Jose\r\n");
    let mut f = Form::from_card(&o);
    f.nicknames = vec!["José".into()];
    assert!(t(&apply(&o, &f)).contains("José"));
    let m = merge(&o, &f, &o);
    assert!(t(&m.apply(&o)).contains("José"));
}
#[test]
fn nickname_unedited_dropped_by_merge() {
    let o = c3("FN:A\r\nNICKNAME:Jose,José\r\nTITLE:x\r\n");
    let mut f = Form::from_card(&o);
    f.title = "y".into();
    let r = merge(&o, &f, &o);
    assert!(r.is_clean());
    assert!(
        t(&r.apply(&o)).contains("NICKNAME:Jose,José"),
        "{}",
        t(&r.apply(&o))
    );
}
#[test]
fn email_case_merge() {
    let o = c3("FN:A\r\nEMAIL:ann@example.com\r\n");
    let mut f = Form::from_card(&o);
    f.emails[0].value = "Ann@example.com".into();
    assert!(t(&merge(&o, &f, &o).apply(&o)).contains("Ann@"));
}
#[test]
fn shared_group_label() {
    let o = c3("FN:A\r\nitem1.TEL:111\r\nitem1.EMAIL:a@example.com\r\nitem1.X-ABLabel:Boat\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("home");
    let r = apply(&o, &f);
    assert_eq!(
        r.contact().emails[0].label,
        Label::custom("Boat"),
        "{}",
        t(&r)
    );
}
#[test]
fn second_title_resurfaces() {
    let o = c3("FN:A\r\nTITLE:Chief\r\nTITLE:Founder\r\n");
    let mut f = Form::from_card(&o);
    f.title.clear();
    assert_eq!(apply(&o, &f).contact().title, "");
}
#[test]
fn domestic_partner() {
    let mut f = Form::default();
    f.related.push(Item::new(
        Related {
            name: "Z".into(),
            reference: None,
        },
        Label::known("domestic partner"),
    ));
    assert_eq!(
        new_card(&f).contact().related[0].label,
        Label::known("domestic partner")
    );
}
#[test]
fn all_labels() {
    let mut bad = vec![];
    for n in label_choices(ListKind::Phones) {
        let mut f = Form::default();
        f.phones.push(Item::new("1".into(), Label::known(n)));
        if new_card(&f).contact().phones[0].label != Label::known(n) {
            bad.push(*n)
        }
    }
    for n in label_choices(ListKind::Related) {
        let mut f = Form::default();
        f.related.push(Item::new(
            Related {
                name: "Z".into(),
                reference: None,
            },
            Label::known(n),
        ));
        if new_card(&f).contact().related[0].label != Label::known(n) {
            bad.push(*n)
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}
#[test]
fn samsung_custom_qp() {
    let o = c2(
        "N:A;B\r\nADR;X-Custom(CHARSET=UTF-8,ENCODING=QUOTED-PRINTABLE,B=C3=BCro):;;Old St;Town;;1;X\r\nURL;X-Custom(CHARSET=UTF-8,ENCODING=QUOTED-PRINTABLE,B=C3=BCro):http://a.example\r\n",
    );
    let mut f = Form::from_card(&o);
    f.addresses[0].value.street = "Müllerweg 5".into();
    f.urls[0].value = "http://a.example/?id=5".into();
    let r = apply(&o, &f);
    assert_eq!(
        r.contact().addresses[0].value.street,
        "Müllerweg 5",
        "{}",
        t(&r)
    );
}
#[test]
fn latin2_untouched_family() {
    let o = c2("N;CHARSET=ISO-8859-2;ENCODING=QUOTED-PRINTABLE:Dvo=F8=E1k;Jan\r\n");
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = t(&apply(&o, &f));
    assert!(
        r.contains("Dvo=C5=99=C3=A1k") || r.contains("Dvo=F8=E1k;") && r.contains("8859-2"),
        "{r}"
    );
}
#[test]
fn phone_semicolon() {
    let o = c3("FN:A\r\nTEL:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555 0100;77".into();
    let e = apply(&o, &f);
    println!("{}", t(&e));
    assert!(!edit_present(&o, &e, &o));
}
#[test]
fn phone_reformat_merge() {
    let o = c3("FN:A\r\nTEL:5550100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555-0100".into();
    assert!(t(&merge(&o, &f, &o).apply(&o)).contains("555-0100"));
}
#[test]
fn fold_hang() {
    let mut v = b"BEGIN:VCARD\r\nVERSION:3.0\r\nTEL;X-EVOLUTION-E164=1:".to_vec();
    v.extend(std::iter::repeat_n(0xa4u8, 400));
    v.extend(b"\r\nEND:VCARD\r\n");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let c = Card::from_bytes(&v);
        let r = repair(&c);
        let _ = tx.send(r.bytes().len());
    });
    assert!(
        rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(),
        "repair did not finish"
    );
}
#[test]
fn undo_photo_link_readback() {
    let b = c3("FN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:AQID\r\n");
    let a = c3("FN:A\r\nPHOTO;VALUE=uri:file:///tmp/new.png\r\n"); // the replaced picture, as EDS returns it
    let r = Undo::new(&b, &a).against(&a, &NoPhotos);
    assert!(
        t(&r.apply(&a)).contains("AQID"),
        "undo of a photo replace does nothing, clashes {:?}",
        r.clashes
    );
}
#[test]
fn their_web_photo_overwritten_silently() {
    let b = c3("FN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:AQID\r\n");
    let th = c3("FN:A\r\nPHOTO;VALUE=uri:https://p.example/new.png\r\n");
    let mut f = Form::from_card(&b);
    f.photo = png(&[7]);
    assert!(!merge(&b, &f, &th).is_clean());
}
#[test]
fn draft_reopened_loses_photo() {
    let o = c3("FN:A\r\nTEL:1\r\n");
    let mut f = Form::from_card(&o);
    f.photo = png(&[1, 2, 3]);
    let e = apply(&o, &f);
    let m = merge(&o, &Form::from_draft(&o, &e), &o);
    assert!(t(&m.apply(&o)).contains("PHOTO"), "clashes {:?}", m.clashes);
}
#[test]
fn draft_reopened_shifted_lines() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:333\r\n");
    let mut f = Form::from_card(&o);
    f.phones.remove(0); // delete 111; theirs changes 222 to 333
    let good = merge(&o, &f, &th);
    println!("live: {:?} {}", good.clashes, t(&good.apply(&th)));
    let e = apply(&o, &f);
    let m = merge(&o, &Form::from_draft(&o, &e), &th);
    println!("draft: {:?} {}", m.clashes, t(&m.apply(&th)));
    assert!(m.is_clean() && t(&m.apply(&th)).contains("333"));
    let u = Undo::new(&e, &o).against(&th, &NoPhotos);
    println!("via undo {:?} {}", u.clashes, t(&u.apply(&th)));
}
#[test]
fn same_label_mispair() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=HOME:222\r\n");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:333\r\n"); // theirs: deleted 111, 222->333
    let mut f = Form::from_card(&o);
    f.phones.remove(0);
    let m = merge(&o, &f, &th);
    println!("{:?}\n{}", m.clashes, t(&m.apply(&th)));
    assert!(t(&m.apply(&th)).contains("333"));
}
#[test]
fn added_pref_twin() {
    let o = c3("FN:A\r\n");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:111\r\n");
    let mut f = Form::from_card(&o);
    let mut i = Item::new("111".to_string(), Label::known("home"));
    i.preferred = true;
    f.phones.push(i);
    let m = merge(&o, &f, &th);
    println!("{:?} {}", m.clashes, t(&m.apply(&th)));
    assert!(m.apply(&th).contact().phones[0].preferred || !m.is_clean());
}
#[test]
fn both_made_same_dup() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\n");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:111\r\nTEL;TYPE=HOME:222\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "222".into();
    let m = merge(&o, &f, &th);
    println!("{:?} {}", m.clashes, t(&m.apply(&th)));
    assert_eq!(m.apply(&th).contact().phones.len(), 1);
}
#[test]
fn same_origin_twice() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\n");
    let mut f = Form::from_card(&o);
    let mut d = f.phones[0].clone();
    d.value = "222".into();
    f.phones.push(d);
    let r = apply(&o, &f);
    println!("{}", t(&r));
    assert_eq!(r.contact().phones.len(), 2);
}
#[test]
fn adr_label_stale() {
    let o = Card::parse(
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nADR;LABEL=\"1 Old St\\nTown\":;;1 Old St;Town;;;\r\nEND:VCARD\r\n",
    );
    let mut f = Form::from_card(&o);
    f.addresses[0].value.street = "2 New St".into();
    assert!(!t(&apply(&o, &f)).contains("Old St"));
}
#[test]
fn quoted_type_list() {
    let o = Card::parse(
        "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:A\r\nTEL;TYPE=\"work,pref\":111\r\nTEL;TYPE=\"work\",\"pref\":222\r\nEND:VCARD\r\n",
    );
    let mut f = Form::from_card(&o);
    for p in &mut f.phones {
        p.preferred = false
    }
    let r = apply(&o, &f);
    println!("{}", t(&r));
    assert!(
        r.contact()
            .phones
            .iter()
            .all(|p| !p.preferred && p.label == Label::known("work"))
    );
}
