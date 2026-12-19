mod common;
use common::card;
use contacts_core::*;

fn lab(name: &str) -> Label {
    Label {
        name: name.into(),
        custom: false,
    }
}
fn custom(name: &str) -> Label {
    Label {
        name: name.into(),
        custom: true,
    }
}
fn pairs<T: Clone>(v: &[Labeled<T>]) -> Vec<(T, Label, bool)> {
    v.iter()
        .map(|l| (l.value.clone(), l.label.clone(), l.preferred))
        .collect()
}
fn s(x: &str) -> String {
    x.to_string()
}
fn date(y: Option<u16>, m: u8, d: u8) -> PartialDate {
    PartialDate {
        year: y,
        month: m,
        day: d,
    }
}
fn parse(text: &str) -> Contact {
    Card::parse(text).contact().clone()
}

#[test]
fn google_card() {
    let k = card("01");
    let c = k.contact();
    assert_eq!(c.kind, Kind::Person);
    assert_eq!(c.display_name, "Dr. Jamie Q. Sample Jr.");
    assert_eq!(
        c.name,
        NameParts {
            prefix: s("Dr."),
            given: s("Jamie"),
            additional: s("Q."),
            family: s("Sample"),
            suffix: s("Jr.")
        }
    );
    assert_eq!(c.nicknames, ["Jay"]);
    assert_eq!(
        c.organization,
        Organization {
            name: s("Example Co"),
            units: vec![s("Research")]
        }
    );
    assert_eq!(c.title, "Engineer");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("+1 555-0100"), lab("mobile"), false),
            (s("+1 555-0101"), custom("Cabin"), false)
        ]
    );
    assert_eq!(
        pairs(&c.emails),
        [
            (s("jamie@example.com"), lab("home"), false),
            (s("jamie.sample@work.example.com"), lab("work"), false),
            (s("boat@example.com"), custom("Boat club"), false),
        ]
    );
    assert_eq!(c.addresses.len(), 1);
    assert_eq!(c.addresses[0].value.street, "1 Main St\nApt 2");
    assert_eq!(
        c.addresses[0].value.one_line(),
        "1 Main St, Apt 2, Sampleton, ST, 00000, USA"
    );
    assert_eq!(
        pairs(&c.urls),
        [(s("https://example.com/jamie"), custom("PROFILE"), false)]
    );
    assert_eq!(c.birthday, Some(date(Some(1980), 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), false)]
    );
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Robin Sample"),
                reference: None
            },
            lab("spouse"),
            false
        )]
    );
    assert_eq!(c.notes, "Met at the fair, 2019\nLikes tea; not coffee");
    assert_eq!(c.categories, ["myContacts", "starred", "Book club"]);
    assert_eq!(
        c.photo,
        Some(Photo::Location(s(
            "https://photos.example.com/contacts/jamie123"
        )))
    );
    assert!(k.photo_bytes().is_none());
}

#[test]
fn apple_card() {
    let k = card("02");
    let c = k.contact();
    assert_eq!(c.uid, "ann-apple-2");
    assert_eq!(c.display_name, "Ann Placeholder");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("555-0110"), lab("mobile"), true),
            (s("555-0111"), lab("home fax"), false)
        ]
    );
    assert_eq!(
        pairs(&c.emails),
        [
            (s("ann@example.com"), lab("home"), true),
            (s("ann.club@example.com"), custom("Chess, Fridays"), false)
        ]
    );
    assert_eq!(Contact::primary(&c.phones).unwrap().value, "555-0110");
    assert_eq!(c.birthday, Some(date(None, 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), true)]
    );
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Pat Placeholder"),
                reference: None
            },
            lab("mother"),
            true
        )]
    );
    assert_eq!(
        pairs(&c.messaging),
        [(
            Im {
                service: s("jabber"),
                address: s("ann@chat.example.com")
            },
            lab("home"),
            true
        )]
    );
    assert_eq!(
        c.social,
        [Social {
            service: s("mastodon"),
            user: s("ann"),
            url: s("https://social.example.com/@ann")
        }]
    );
    assert_eq!(c.revision, "2026-12-01T10:00:00Z");
}

#[test]
fn an_embedded_photo_decodes_only_when_asked() {
    let k = card("02");
    assert!(
        matches!(&k.contact().photo, Some(Photo::Embedded { mime: Some(m), .. }) if m == "image/jpeg")
    );
    let bytes = k.photo_bytes().unwrap();
    assert_eq!(&bytes[..4], &[0xFF, 0xD8, 0xFF, 0xE0]);
}

#[test]
fn photo_data_urls_and_version_21_photos() {
    let png = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    assert_eq!(&card("05").photo_bytes().unwrap()[..8], &png);
    assert_eq!(&card("04").photo_bytes().unwrap()[..8], &png);
    assert_eq!(&card("06").photo_bytes().unwrap()[..2], &[0xFF, 0xD8]);
    assert!(
        matches!(card("05").contact().photo, Some(Photo::Embedded { mime: Some(ref m), .. }) if m == "image/png")
    );
}

#[test]
fn nextcloud_30_card() {
    let c = card("04").contact().clone();
    assert_eq!(c.uid, "0f6b2a9c-0000-4000-8000-000000000004");
    assert_eq!(pairs(&c.phones), [(s("555 0130"), lab("home"), false)]);
    let a = &c.addresses[0].value;
    assert_eq!(
        (a.po_box.as_str(), a.extended.as_str(), a.street.as_str()),
        ("PO Box 9", "Back house", "4 Elm Rd")
    );
    assert_eq!(
        (
            a.locality.as_str(),
            a.region.as_str(),
            a.postal_code.as_str(),
            a.country.as_str()
        ),
        ("Townsville", "", "0000", "Norway")
    );
    assert_eq!(c.categories, ["Family", "Food, wine", "Work"]);
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Ann Placeholder"),
                reference: None
            },
            custom("friend"),
            false
        )]
    );
    assert_eq!(c.social[0].service, "mastodon");
    assert_eq!(c.social[0].user, "");
}

#[test]
fn nextcloud_40_card() {
    let c = card("05").contact().clone();
    assert_eq!(c.uid, "urn:uuid:0f6b2a9c-0000-4000-8000-000000000005");
    assert_eq!(c.display_name, "Sam Fixture");
    assert_eq!(c.name.additional, "A.,B.");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("+1-555-0140"), lab("mobile"), true),
            (s("555 0141"), lab("work"), false)
        ]
    );
    assert_eq!(c.birthday, Some(date(None, 4, 2)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), false)]
    );
    assert_eq!(c.addresses[0].value.street, "5 Pine St");
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s(""),
                reference: Some(s("urn:uuid:0f6b2a9c-0000-4000-8000-000000000004"))
            },
            custom("friend"),
            false
        )]
    );
    assert_eq!(
        pairs(&c.messaging),
        [(
            Im {
                service: s("xmpp"),
                address: s("sam@chat.example.com")
            },
            lab("home"),
            false
        )]
    );
}

#[test]
fn outlook_21_card() {
    let c = card("06").contact().clone();
    assert_eq!(c.display_name, "Dana Mockup");
    assert_eq!(c.organization.units, ["Sales"]);
    assert_eq!(c.title, "Account Manager");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("(555) 555-0150"), lab("work"), false),
            (s("(555) 555-0151"), lab("mobile"), false)
        ]
    );
    assert_eq!(pairs(&c.emails), [(s("dana@example.com"), lab(""), true)]);
    assert_eq!(c.addresses[0].value.country, "United States of America");
    assert!(c.addresses[0].preferred);
    assert_eq!(c.notes, "First line\r\nSecond line, with = sign: 1=1");
}

#[test]
fn android_21_card_with_utf8_quoted_printable() {
    let c = card("07").contact().clone();
    assert_eq!(c.display_name, "Jos\u{e9} M\u{fc}ller");
    assert_eq!(c.name.family, "M\u{fc}ller");
    assert_eq!(
        pairs(&c.phones),
        [
            (s("5550160"), lab("mobile"), true),
            (s("5550161"), custom("B\u{fc}ro"), false)
        ]
    );
    assert_eq!(c.nicknames, ["Pepe"]);
    assert_eq!(
        pairs(&c.related),
        [(
            Related {
                name: s("Robin"),
                reference: None
            },
            lab("spouse"),
            false
        )]
    );
    assert_eq!(c.birthday, Some(date(Some(1980), 4, 2)));
}

#[test]
fn old_android_card_in_latin1() {
    let c = card("14").contact().clone();
    assert_eq!(c.display_name, "Ren\u{e9}e Andr\u{e9}");
    assert_eq!(c.name.given, "Ren\u{e9}e");
    assert_eq!(c.notes, "caf\u{e9} owner");
    assert_eq!(c.birthday, Some(date(None, 11, 30)));
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2016), 2, 29), lab("anniversary"), false)]
    );
    assert_eq!(c.nicknames, ["Ren"]);
    assert_eq!(pairs(&c.emails), [(s("renee@example.com"), lab(""), true)]);
}

#[test]
fn evolution_card_reads_its_own_lines() {
    let c = card("08").contact().clone();
    assert_eq!(c.uid, "pas-id-0000000000000008");
    assert_eq!(
        pairs(&c.emails)[1],
        (s("kim@example.com"), lab("home"), false)
    );
    assert_eq!(
        pairs(&c.related),
        [
            (
                Related {
                    name: s("Lee Demo"),
                    reference: None
                },
                lab("spouse"),
                false
            ),
            (
                Related {
                    name: s("Pat Placeholder"),
                    reference: None
                },
                lab("manager"),
                false
            )
        ]
    );
    assert_eq!(
        pairs(&c.dates),
        [(date(Some(2015), 6, 7), lab("anniversary"), false)]
    );
    assert_eq!(
        pairs(&c.messaging),
        [(
            Im {
                service: s("jabber"),
                address: s("kim@chat.example.com")
            },
            lab("home"),
            false
        )]
    );
    assert_eq!(
        c.notes,
        "This is a long note that Evolution folds at seventy-five characters, with the space of the sentence kept at the start of the next line."
    );
}

#[test]
fn evolution_list_is_a_mailing_list_with_members() {
    let c = card("09").contact().clone();
    assert_eq!(c.kind, Kind::MailingList);
    assert_eq!(c.display_name, "Book club");
    assert!(c.emails.is_empty());
    assert_eq!(
        c.members,
        [
            Member {
                name: s("Ann Placeholder"),
                email: s("ann@example.com"),
                uid: Some(s("ann-apple-2"))
            },
            Member {
                name: s("Demo, Kim"),
                email: s("kim@example.com"),
                uid: None
            },
        ]
    );
}

#[test]
fn lower_case_vcard_40_reads() {
    let c = card("10").contact().clone();
    assert_eq!(c.uid, "rfc-10");
    assert_eq!(c.display_name, "Ming Example");
    assert_eq!(
        c.organization,
        Organization {
            name: s("Example; Sons, Ltd."),
            units: vec![s("R&D, East")]
        }
    );
    assert_eq!(
        pairs(&c.phones),
        [(s("+1-555-0180 x12"), lab("mobile"), false)]
    );
    assert_eq!(
        pairs(&c.emails),
        [(s("ming@example.com"), lab("home"), false)]
    );
}

#[test]
fn apple_group_card() {
    let c = card("11").contact().clone();
    assert_eq!(c.kind, Kind::AppleGroup);
    assert_eq!(c.display_name, "Choir");
    let uids: Vec<_> = c.members.iter().map(|m| m.uid.clone().unwrap()).collect();
    assert_eq!(uids, ["ann-apple-2", "fold-3"]);
}

#[test]
fn messy_card_keeps_what_reads() {
    let c = card("12").contact().clone();
    assert_eq!(c.display_name, "Alex Example");
    assert_eq!(c.emails.len(), 2);
    assert_eq!(c.notes, "Quoted");
    assert_eq!(
        pairs(&c.urls),
        [(s("https://example.com/a;b,c?d=e:f"), lab("work"), false)]
    );
}

#[test]
fn company_card() {
    let c = card("13").contact().clone();
    assert_eq!(c.kind, Kind::Company);
    assert_eq!(c.display_name, "Placeholder Plumbing");
    assert_eq!(c.name_source, NameSource::Company);
    assert_eq!(
        pairs(&c.urls),
        [(s("https://plumbing.example.com"), lab("home page"), true)]
    );
    assert_eq!(c.addresses[0].value.street, "8 Canal St\nUnit 4");
    assert_eq!(
        c.notes,
        "Emergency line is answered after 6 pm\nAsk for \"Pat\""
    );
}

#[test]
fn fold_inside_character_card() {
    let c = card("03").contact().clone();
    assert!(c.display_name.ends_with("Li \u{674e}\u{5c0f}"));
    assert_eq!(c.notes, format!("{}\u{e9} and more text", "x".repeat(69)));
}

fn display(vcard_lines: &str) -> (String, NameSource) {
    let c = parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\n{vcard_lines}END:VCARD\r\n"
    ));
    (c.display_name, c.name_source)
}

#[test]
fn the_display_name_falls_back_through_name_nickname_company_email_phone() {
    assert_eq!(
        display("FN:Ann Lee\r\nORG:Zed\r\n"),
        (s("Ann Lee"), NameSource::Name)
    );
    assert_eq!(
        display("N:Lee;Ann;;Dr.;\r\n"),
        (s("Dr. Ann Lee"), NameSource::Name)
    );
    assert_eq!(
        display("N:;;;;\r\nNICKNAME:Annie\r\nORG:Zed\r\n"),
        (s("Annie"), NameSource::Nickname)
    );
    assert_eq!(
        display("FN:\r\nORG:Zed Co;R&D\r\nEMAIL:a@b.example\r\n"),
        (s("Zed Co"), NameSource::Company)
    );
    assert_eq!(
        display("EMAIL:a@b.example\r\nTEL:555 0101\r\n"),
        (s("a@b.example"), NameSource::Email)
    );
    assert_eq!(
        display("EMAIL;TYPE=WORK:w@b.example\r\nEMAIL;TYPE=HOME,PREF:p@b.example\r\n"),
        (s("p@b.example"), NameSource::Email)
    );
    assert_eq!(
        display("TEL:555 0101\r\n"),
        (s("555 0101"), NameSource::Phone)
    );
    assert_eq!(display(""), (s("Unnamed"), NameSource::Unnamed));
    assert_eq!(
        display("FN:   \r\nN:;;;;\r\n"),
        (s("Unnamed"), NameSource::Unnamed)
    );
}

#[test]
fn a_company_is_told_by_its_marks_or_by_having_only_a_company_name() {
    assert_eq!(
        parse("BEGIN:VCARD\r\nORG:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Company
    );
    assert_eq!(
        parse("BEGIN:VCARD\r\nFN:Zed\r\nORG:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Company
    );
    assert_eq!(
        parse("BEGIN:VCARD\r\nFN:Ann Lee\r\nORG:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Person
    );
    assert_eq!(
        parse("BEGIN:VCARD\r\nN:Lee;Ann;;;\r\nORG:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Person
    );
    assert_eq!(
        parse("BEGIN:VCARD\r\nKIND:org\r\nFN:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Company
    );
    assert_eq!(
        parse("BEGIN:VCARD\r\nN:Lee;Ann;;;\r\nX-ABShowAs:COMPANY\r\nORG:Zed\r\nEND:VCARD\r\n").kind,
        Kind::Company
    );
}

#[test]
fn dates_without_a_year() {
    let p = |t: &str, omit: bool| PartialDate::parse(t, omit);
    assert_eq!(p("19800402", false), Some(date(Some(1980), 4, 2)));
    assert_eq!(p("1980-04-02", false), Some(date(Some(1980), 4, 2)));
    assert_eq!(
        p("1980-04-02T10:00:00Z", false),
        Some(date(Some(1980), 4, 2))
    );
    assert_eq!(p("--0402", false), Some(date(None, 4, 2)));
    assert_eq!(p("--04-02", false), Some(date(None, 4, 2)));
    assert_eq!(p("1604-04-02", false), Some(date(None, 4, 2)));
    assert_eq!(p("0000-04-02", false), Some(date(None, 4, 2)));
    assert_eq!(p("1990-04-02", true), Some(date(None, 4, 2)));
    assert_eq!(p("1980-13-02", false), None);
    assert_eq!(p("1980-04-32", false), None);
    assert_eq!(p("1980-00-10", false), None);
    assert_eq!(p("next week", false), None);
    assert_eq!(p("", false), None);
    assert_eq!(p("19800\u{e9}02", false), None);
    assert_eq!(date(Some(1980), 4, 2).to_string(), "1980-04-02");
    assert_eq!(date(None, 12, 25).to_string(), "--12-25");
}

#[test]
fn apple_labels_and_the_group_that_holds_them() {
    let c = parse(
        "BEGIN:VCARD\r\nitem1.TEL:555 1\r\nitem1.X-ABLabel:_$!<WorkFAX>!$_\r\nITEM2.TEL:555 2\r\nitem2.X-ABLabel:Boat\r\n\
         item3.TEL:555 3\r\nitem3.X-ABLabel:\r\nTEL;TYPE=HOME,FAX:555 4\r\nitem4.TEL:555 5\r\nitem4.X-ABLabel:_$!<HomeFAX>!$_\r\nEND:VCARD\r\n",
    );
    assert_eq!(
        pairs(&c.phones),
        [
            (s("555 1"), lab("work fax"), false),
            (s("555 2"), custom("Boat"), false),
            (s("555 3"), lab(""), false),
            (s("555 4"), lab("home fax"), false),
            (s("555 5"), lab("home fax"), false),
        ]
    );
}

#[test]
fn a_property_with_no_value_is_left_out() {
    let c = parse(
        "BEGIN:VCARD\r\nTEL:\r\nEMAIL:  \r\nADR:;;;;;;\r\nURL:\r\nBDAY:\r\nNOTE:\r\nEND:VCARD\r\n",
    );
    assert!(
        c.phones.is_empty() && c.emails.is_empty() && c.addresses.is_empty() && c.urls.is_empty()
    );
    assert_eq!(c.birthday, None);
    assert_eq!(c.notes, "");
}

#[test]
fn text_after_end_and_before_begin_is_not_read() {
    let c = parse("FN:Before\r\nBEGIN:VCARD\r\nFN:Inside\r\nEND:VCARD\r\nFN:After\r\n");
    assert_eq!(c.display_name, "Inside");
}

#[test]
fn a_card_without_begin_still_reads() {
    assert_eq!(parse("FN:Plain\r\nTEL:1\r\n").display_name, "Plain");
}

#[test]
fn a_comma_in_a_name_survives_and_mailto_and_tel_prefixes_go() {
    let c = parse(
        "BEGIN:VCARD\r\nFN:Lee\\, Ann\r\nEMAIL:mailto:a@b.example\r\nTEL;VALUE=uri:tel:+15550100\r\nEND:VCARD\r\n",
    );
    assert_eq!(c.display_name, "Lee, Ann");
    assert_eq!(c.emails[0].value, "a@b.example");
    assert_eq!(c.phones[0].value, "+15550100");
}

#[test]
fn a_named_address_with_angle_brackets_keeps_just_the_address() {
    let c = parse("BEGIN:VCARD\r\nEMAIL:\"Lee, Ann\" <ann@b.example>\r\nEND:VCARD\r\n");
    assert_eq!(c.emails[0].value, "ann@b.example");
}

#[test]
fn the_first_of_a_repeated_single_value_wins() {
    let c = parse(
        "BEGIN:VCARD\r\nUID:one\r\nUID:two\r\nTITLE:A\r\nTITLE:B\r\nPHOTO:http://x.example/1\r\nPHOTO:http://x.example/2\r\nEND:VCARD\r\n",
    );
    assert_eq!((c.uid.as_str(), c.title.as_str()), ("one", "A"));
    assert_eq!(c.photo, Some(Photo::Location(s("http://x.example/1"))));
}

#[test]
fn categories_repeat_without_duplicates_ignoring_case() {
    let c = parse("BEGIN:VCARD\r\nCATEGORIES:A,b\r\nCATEGORIES:B,C\r\nEND:VCARD\r\n");
    assert_eq!(c.categories, ["A", "b", "C"]);
}

#[test]
fn broken_input_gives_an_empty_unnamed_contact_and_keeps_its_bytes() {
    for junk in [
        "",
        "\r\n\r\n",
        "no colon here",
        ":::",
        "BEGIN:VCARD",
        "\u{0}\u{1}\u{2}",
        "=\r\n=\r\n",
    ] {
        let k = Card::parse(junk);
        assert_eq!(k.bytes(), junk.as_bytes());
        assert_eq!(k.contact().display_name, "Unnamed", "{junk:?}");
    }
}

#[test]
fn bad_base64_gives_no_photo_bytes() {
    let k = Card::parse("BEGIN:VCARD\r\nPHOTO;ENCODING=b:@@@@\r\nEND:VCARD\r\n");
    assert!(k.contact().photo.is_some());
    assert!(k.photo_bytes().is_none());
}

#[test]
fn social_profile_without_a_user_and_vcard_4_social() {
    let c =
        parse("BEGIN:VCARD\r\nSOCIALPROFILE;SERVICE-TYPE=x:https://s.example/a\r\nEND:VCARD\r\n");
    assert_eq!(c.social.len(), 1);
}

#[test]
fn photo_base64_reads_the_standard_and_the_url_safe_alphabet_and_ignores_padding_and_spaces() {
    let bytes = |v: &str| {
        Card::parse(&format!(
            "BEGIN:VCARD\r\nPHOTO;ENCODING=b:{v}\r\nEND:VCARD\r\n"
        ))
        .photo_bytes()
    };
    assert_eq!(bytes("+/+/").unwrap(), [0xFB, 0xFF, 0xBF]);
    assert_eq!(bytes("-_-_").unwrap(), [0xFB, 0xFF, 0xBF]);
    assert_eq!(bytes("QUJD RA==").unwrap(), b"ABCD");
    assert_eq!(bytes("QUJDRA").unwrap(), b"ABCD");
}
