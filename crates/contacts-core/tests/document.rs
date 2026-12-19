mod common;
use contacts_core::{Card, Document, Prop};

#[test]
fn every_fixture_writes_back_the_same_bytes() {
    let all = common::all_fixtures();
    assert_eq!(all.len(), 14);
    for (name, bytes) in all {
        assert_eq!(Card::from_bytes(&bytes).bytes(), &bytes[..], "{name}");
    }
}

#[test]
fn a_fold_inside_a_character_reads_as_one_character() {
    let d = Document::parse(&common::load("03"));
    // Lines: BEGIN VERSION PRODID UID N FN NOTE ...
    let fn_line = d.logical(5).unwrap();
    assert!(fn_line.ends_with("Li \u{674e}\u{5c0f}".as_bytes()));
    assert_eq!(
        std::str::from_utf8(&fn_line)
            .unwrap()
            .matches('\u{674e}')
            .count(),
        1
    );
}

#[test]
fn quoted_printable_soft_breaks_join_into_one_line() {
    let d = Document::parse(&common::load("06"));
    let note = d.logical(6).unwrap();
    assert_eq!(
        &note[..],
        b"NOTE;ENCODING=QUOTED-PRINTABLE:First line=0D=0ASecond line, with = sign: 1=3D1=0D=0A"
    );
}

#[test]
fn a_blank_line_is_a_line_of_its_own() {
    let d = Document::parse(b"A:1\r\n\r\nB:2\r\n");
    assert_eq!(d.len(), 3);
    assert_eq!(d.line(1).unwrap(), b"\r\n");
}

#[test]
fn a_folded_line_is_one_line_and_keeps_its_folds() {
    let d = Document::parse(b"NOTE:abc\r\n def\r\n\tghi\r\nTEL:1\r\n");
    assert_eq!(d.len(), 2);
    assert_eq!(&d.logical(0).unwrap()[..], b"NOTE:abcdefghi");
    assert_eq!(d.line(0).unwrap(), b"NOTE:abc\r\n def\r\n\tghi\r\n");
}

#[test]
fn a_file_with_only_carriage_returns_splits_on_them() {
    let d = Document::parse(b"A:1\rB:2\r");
    assert_eq!(d.len(), 2);
    assert_eq!(&d.logical(1).unwrap()[..], b"B:2");
}

#[test]
fn a_last_line_without_a_line_end_is_kept() {
    let d = Document::parse(b"A:1\r\nB:2");
    assert_eq!(d.line(1).unwrap(), b"B:2");
    assert_eq!(d.bytes(), b"A:1\r\nB:2");
}

#[test]
fn replacing_one_line_leaves_every_other_line_untouched() {
    let original = common::load("12");
    let mut d = Document::parse(&original);
    let before: Vec<Vec<u8>> = (0..d.len()).map(|i| d.line(i).unwrap().to_vec()).collect();
    assert!(d.replace_line(2, b"FN:A much longer replacement line\r\n"));
    assert_eq!(d.len(), before.len());
    for (i, old) in before.iter().enumerate() {
        if i != 2 {
            assert_eq!(d.line(i).unwrap(), &old[..], "line {i}");
        }
    }
    assert_eq!(d.line(2).unwrap(), b"FN:A much longer replacement line\r\n");
    let mut expect = Vec::new();
    for (i, l) in before.iter().enumerate() {
        expect.extend_from_slice(if i == 2 {
            b"FN:A much longer replacement line\r\n"
        } else {
            &l[..]
        });
    }
    assert_eq!(d.bytes(), &expect[..]);
    assert!(!d.replace_line(99, b"X:1\r\n"));
}

#[test]
fn a_property_splits_into_group_name_params_and_value() {
    let line = b"item1.TEL;TYPE=\"voice,cell\";PREF=1;WORK:+1 555\\;0100";
    let p = Prop::parse(line).unwrap();
    assert_eq!(p.group, Some(&b"item1"[..]));
    assert_eq!(p.name, b"TEL");
    assert_eq!(p.value, b"+1 555\\;0100");
    assert_eq!(p.types(), ["voice", "cell", "work"]);
    assert!(p.is_preferred());
    assert_eq!(p.param("pref"), Some(&b"1"[..]));
}

#[test]
fn a_colon_inside_quotes_does_not_end_the_head() {
    let p = Prop::parse(b"NOTE;X-Q=\"colon: inside; here\":Quoted").unwrap();
    assert_eq!(p.value, b"Quoted");
    assert_eq!(p.params.len(), 1);
}

#[test]
fn a_line_without_a_colon_is_not_a_property() {
    assert!(Prop::parse(b"X-NO-COLON-LINE").is_none());
    assert!(Prop::parse(b":value").is_none());
}

#[test]
fn quoted_printable_utf8_decodes() {
    let p =
        Prop::parse(b"FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9 M=C3=BCller").unwrap();
    assert_eq!(p.text(), "Jos\u{e9} M\u{fc}ller");
}

#[test]
fn latin1_bytes_without_a_valid_utf8_form_decode_as_western_text() {
    let p = Prop::parse(b"FN;CHARSET=ISO-8859-1:Jos\xe9 \x93x\x94").unwrap();
    assert_eq!(p.text(), "Jos\u{e9} \u{201c}x\u{201d}");
}

#[test]
fn escapes_are_undone_in_text_and_respected_in_structures() {
    let p = Prop::parse(b"ORG:Example\\; Sons\\, Ltd.;R&D\\, East").unwrap();
    assert_eq!(p.components(), ["Example; Sons, Ltd.", "R&D, East"]);
    let p = Prop::parse(b"NOTE:a\\nb\\Nc\\\\d\\x").unwrap();
    assert_eq!(p.text(), "a\nb\nc\\dx");
    let p = Prop::parse(b"CATEGORIES:Family,Food\\, wine,Work").unwrap();
    assert_eq!(p.list(), ["Family", "Food, wine", "Work"]);
}
