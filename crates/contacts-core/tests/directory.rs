mod common;
use contacts_core::*;

fn vcard(uid: &str, lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\n{lines}END:VCARD\r\n")
}

fn person(family: &str, given: &str) -> String {
    vcard(
        &format!("{given}-{family}"),
        &format!("N:{family};{given};;;\r\nFN:{given} {family}\r\n"),
    )
}

fn dir_with(cards: &[(&str, String)]) -> Directory {
    let mut d = Directory::new();
    for (i, (book, text)) in cards.iter().enumerate() {
        let uid = Card::parse(text).contact().uid.clone();
        let _ = i;
        d.put(ContactId::new(book, &uid), Card::parse(text));
    }
    d
}

/// Headings as letters and contacts as display names.
fn layout(d: &Directory, scope: Scope<'_>) -> Vec<String> {
    d.rows(scope)
        .iter()
        .map(|r| match r {
            Row::Heading(h) => format!("[{}]", h.0),
            Row::Contact(e) => e.contact().display_name.clone(),
        })
        .collect()
}

fn found(d: &Directory, q: &str) -> Vec<String> {
    d.search(q, Scope::All)
        .iter()
        .map(|h| h.entry.contact().display_name.clone())
        .collect()
}

#[test]
fn rows_sort_by_first_name_with_headings() {
    let d = dir_with(&[
        ("b", person("Zhou", "Bea")),
        ("b", person("Adams", "Cy")),
        ("b", person("Young", "Abe")),
        ("b", person("Ames", "Bob")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[A]",
            "Abe Young",
            "[B]",
            "Bea Zhou",
            "Bob Ames",
            "[C]",
            "Cy Adams"
        ]
    );
}

#[test]
fn rows_sort_by_last_name_and_the_order_can_switch() {
    let mut d = dir_with(&[
        ("b", person("Zhou", "Bea")),
        ("b", person("Adams", "Cy")),
        ("b", person("Young", "Abe")),
        ("b", person("Ames", "Bob")),
    ]);
    d.set_sort_order(SortOrder::Last);
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[A]",
            "Cy Adams",
            "Bob Ames",
            "[Y]",
            "Abe Young",
            "[Z]",
            "Bea Zhou"
        ]
    );
    d.set_sort_order(SortOrder::First);
    assert_eq!(layout(&d, Scope::All)[0], "[A]");
    assert_eq!(layout(&d, Scope::All)[1], "Abe Young");
}

#[test]
fn same_family_name_orders_by_given_name_and_back() {
    let mut d = dir_with(&[
        ("b", person("Lee", "Zed")),
        ("b", person("Lee", "Amy")),
        ("b", person("Leeds", "Al")),
    ]);
    d.set_sort_order(SortOrder::Last);
    assert_eq!(
        layout(&d, Scope::All),
        ["[L]", "Amy Lee", "Zed Lee", "Al Leeds"]
    );
}

#[test]
fn accents_and_case_do_not_change_the_order_or_heading() {
    let d = dir_with(&[
        ("b", person("x", "\u{c9}lodie")),
        ("b", person("x", "eve")),
        ("b", person("x", "Emil")),
        ("b", person("x", "\u{d8}ystein")),
        ("b", person("x", "Olga")),
        ("b", person("x", "\u{c5}sa")),
        ("b", person("x", "Ada")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[A]",
            "Ada x",
            "\u{c5}sa x",
            "[E]",
            "\u{c9}lodie x",
            "Emil x",
            "eve x",
            "[O]",
            "Olga x",
            "\u{d8}ystein x"
        ]
    );
}

#[test]
fn digits_symbols_and_names_with_no_name_go_to_the_end_under_one_heading() {
    let d = dir_with(&[
        ("b", vcard("1", "FN:Zoe\r\nN:;Zoe;;;\r\n")),
        ("b", vcard("2", "FN:3 Dogs Pizza\r\nORG:3 Dogs Pizza\r\n")),
        ("b", vcard("3", "EMAIL:amy@x.example\r\n")),
        ("b", vcard("4", "TEL:555 0100\r\n")),
        ("b", vcard("5", "")),
        ("b", vcard("7", "EMAIL:zed@x.example\r\n")),
        (
            "b",
            vcard("6", "FN:\"Quoted\" Quinn\r\nN:Quinn;\"Quoted\";;;\r\n"),
        ),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[Q]",
            "\"Quoted\" Quinn",
            "[Z]",
            "Zoe",
            "[#]",
            "3 Dogs Pizza",
            "555 0100",
            "amy@x.example",
            "zed@x.example",
            "Unnamed"
        ]
    );
}

#[test]
fn a_one_word_name_sorts_by_that_word_in_both_orders() {
    let mut d = dir_with(&[
        ("b", vcard("1", "FN:Cher\r\nN:;Cher;;;\r\n")),
        ("b", vcard("2", "FN:Beyonc\u{e9}\r\nN:Beyonc\u{e9};;;;\r\n")),
        ("b", person("Adams", "Zed")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        ["[B]", "Beyonc\u{e9}", "[C]", "Cher", "[Z]", "Zed Adams"]
    );
    d.set_sort_order(SortOrder::Last);
    assert_eq!(
        layout(&d, Scope::All),
        ["[A]", "Zed Adams", "[B]", "Beyonc\u{e9}", "[C]", "Cher"]
    );
}

#[test]
fn a_card_with_only_a_formatted_name_is_split_for_sorting() {
    let mut d = dir_with(&[
        ("b", vcard("1", "FN:Ann Lee\r\n")),
        ("b", vcard("2", "FN:Lee, Bob\r\n")),
        ("b", vcard("3", "FN:Cy van der Berg\r\n")),
    ]);
    d.set_sort_order(SortOrder::Last);
    assert_eq!(
        layout(&d, Scope::All),
        ["[B]", "Cy van der Berg", "[L]", "Ann Lee", "Lee, Bob"]
    );
}

#[test]
fn companies_sort_among_people_by_company_name() {
    let d = dir_with(&[
        ("b", person("Zhou", "Bea")),
        ("b", vcard("c", "FN:Acme Plumbing\r\nORG:Acme Plumbing\r\n")),
        ("b", person("Adams", "Cy")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        ["[A]", "Acme Plumbing", "[B]", "Bea Zhou", "[C]", "Cy Adams"]
    );
}

#[test]
fn digit_runs_compare_by_value() {
    let d = dir_with(&[
        ("b", vcard("1", "FN:Agent 10\r\nN:;Agent 10;;;\r\n")),
        ("b", vcard("2", "FN:Agent 9\r\nN:;Agent 9;;;\r\n")),
        ("b", vcard("3", "FN:Agent 009b\r\nN:;Agent 009b;;;\r\n")),
        ("b", vcard("4", "FN:Agent Smith\r\nN:;Agent Smith;;;\r\n")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        ["[A]", "Agent 9", "Agent 009b", "Agent 10", "Agent Smith"]
    );
}

#[test]
fn other_alphabets_sort_after_latin_and_before_symbols_under_their_own_letters() {
    let d = dir_with(&[
        (
            "b",
            vcard(
                "1",
                "FN:\u{418}\u{432}\u{430}\u{43d}\r\nN:;\u{418}\u{432}\u{430}\u{43d};;;\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "2",
                "FN:\u{410}\u{43d}\u{43d}\u{430}\r\nN:;\u{410}\u{43d}\u{43d}\u{430};;;\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "3",
                "FN:\u{391}\u{3bb}\u{3ad}\u{3be}\u{3b7}\u{3c2}\r\nN:;\u{391}\u{3bb}\u{3ad}\u{3be}\u{3b7}\u{3c2};;;\r\n",
            ),
        ),
        ("b", vcard("4", "FN:Zed\r\nN:;Zed;;;\r\n")),
        ("b", vcard("5", "FN:7 Eleven\r\nN:;7 Eleven;;;\r\n")),
    ]);
    // Greek (U+03B1) sorts before Cyrillic (U+0430) by code point.
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[Z]",
            "Zed",
            "[\u{391}]",
            "\u{391}\u{3bb}\u{3ad}\u{3be}\u{3b7}\u{3c2}",
            "[\u{410}]",
            "\u{410}\u{43d}\u{43d}\u{430}",
            "[\u{418}]",
            "\u{418}\u{432}\u{430}\u{43d}",
            "[#]",
            "7 Eleven"
        ]
    );
}

#[test]
fn han_and_kana_share_one_heading_in_code_point_order_and_hangul_uses_initial_consonants() {
    let name = |uid: &str, n: &str| vcard(uid, &format!("FN:{n}\r\nN:;{n};;;\r\n"));
    let d = dir_with(&[
        ("b", name("1", "\u{738b}\u{5c0f}\u{660e}")),
        ("b", name("2", "\u{3042}\u{3044}")),
        ("b", name("3", "\u{b098}\u{b798}")),
        ("b", name("4", "\u{ae40}\u{c218}")),
        ("b", name("5", "\u{aebc}\u{cc99}")),
    ]);
    assert_eq!(
        layout(&d, Scope::All),
        [
            "[\u{3131}]",
            "\u{ae40}\u{c218}",
            "\u{aebc}\u{cc99}",
            "[\u{3134}]",
            "\u{b098}\u{b798}",
            "[\u{6587}]",
            "\u{3042}\u{3044}",
            "\u{738b}\u{5c0f}\u{660e}",
        ]
    );
}

#[test]
fn scopes_pick_a_book_or_a_group() {
    let d = dir_with(&[
        (
            "home",
            vcard("1", "FN:Ann\r\nN:;Ann;;;\r\nCATEGORIES:Choir,Work\r\n"),
        ),
        (
            "home",
            vcard("2", "FN:Bob\r\nN:;Bob;;;\r\nCATEGORIES:Work\r\n"),
        ),
        (
            "work",
            vcard("3", "FN:Cy\r\nN:;Cy;;;\r\nCATEGORIES:CH\u{d4}IR\r\n"),
        ),
    ]);
    assert_eq!(
        layout(&d, Scope::Book("home")),
        ["[A]", "Ann", "[B]", "Bob"]
    );
    assert_eq!(
        layout(&d, Scope::Group("choir")),
        ["[A]", "Ann", "[C]", "Cy"]
    );
    assert_eq!(layout(&d, Scope::Group("nothing")), Vec::<String>::new());
    assert_eq!(d.groups(), [(s("Choir"), 2), (s("Work"), 2)]);
    let hits: Vec<_> = d
        .search("a", Scope::Book("work"))
        .iter()
        .map(|h| h.entry.id().uid.clone())
        .collect();
    assert!(hits.is_empty());
}

fn s(x: &str) -> String {
    x.to_string()
}

#[test]
fn the_same_uid_in_two_books_is_two_contacts() {
    let mut d = Directory::new();
    d.put(
        ContactId::new("a", "u1"),
        Card::parse(&vcard("u1", "FN:Ann\r\nN:;Ann;;;\r\n")),
    );
    d.put(
        ContactId::new("b", "u1"),
        Card::parse(&vcard("u1", "FN:Ann B\r\nN:;Ann B;;;\r\n")),
    );
    assert_eq!(d.len(), 2);
    assert_eq!(layout(&d, Scope::All), ["[A]", "Ann", "Ann B"]);
    d.remove(&ContactId::new("a", "u1"));
    assert_eq!(layout(&d, Scope::All), ["[A]", "Ann B"]);
}

#[test]
fn batches_add_change_and_remove() {
    let mut d = Directory::new();
    let id = |u: &str| ContactId::new("b", u);
    let r = d.apply(Batch {
        put: vec![
            (id("1"), vcard("1", "FN:Ann\r\nN:;Ann;;;\r\n")),
            (id("2"), vcard("2", "FN:Bob\r\nN:;Bob;;;\r\n")),
        ],
        remove: vec![],
    });
    assert_eq!(
        r,
        Applied {
            added: 2,
            changed: 0,
            removed: 0,
            skipped: 0
        }
    );
    let r = d.apply(Batch {
        put: vec![
            (id("2"), vcard("2", "FN:Zoe\r\nN:;Zoe;;;\r\n")),
            (id("3"), vcard("3", "FN:Cy\r\nN:;Cy;;;\r\n")),
        ],
        remove: vec![id("1"), id("nope")],
    });
    assert_eq!(
        r,
        Applied {
            added: 1,
            changed: 1,
            removed: 1,
            skipped: 0
        }
    );
    assert_eq!(layout(&d, Scope::All), ["[C]", "Cy", "[Z]", "Zoe"]);
    assert_eq!(found(&d, "bob"), Vec::<String>::new());
    assert_eq!(found(&d, "zoe"), ["Zoe"]);
    assert_eq!(d.get(&id("2")).unwrap().contact().display_name, "Zoe");
}

#[test]
fn removing_a_book_removes_only_its_cards_and_slots_are_reused() {
    let mut d = dir_with(&[
        ("a", person("A", "One")),
        ("b", person("B", "Two")),
        ("a", person("C", "Three")),
    ]);
    assert_eq!(d.remove_book("a"), 2);
    assert_eq!(layout(&d, Scope::All), ["[T]", "Two B"]);
    d.put(
        ContactId::new("a", "x"),
        Card::parse(&vcard("x", "FN:New\r\nN:;New;;;\r\n")),
    );
    assert_eq!(layout(&d, Scope::All), ["[N]", "New", "[T]", "Two B"]);
}

#[test]
fn a_changed_name_moves_the_contact_and_nothing_else() {
    let mut d = dir_with(&[
        ("b", person("A", "Ann")),
        ("b", person("B", "Bob")),
        ("b", person("C", "Cy")),
    ]);
    d.put(
        ContactId::new("b", "Ann-A"),
        Card::parse(&vcard("Ann-A", "FN:Dan\r\nN:;Dan;;;\r\n")),
    );
    assert_eq!(
        layout(&d, Scope::All),
        ["[B]", "Bob B", "[C]", "Cy C", "[D]", "Dan"]
    );
}

#[test]
fn equal_names_keep_a_fixed_order_by_uid() {
    let d = dir_with(&[
        ("b", vcard("u2", "FN:Sam\r\nN:;Sam;;;\r\n")),
        (
            "b",
            vcard("u1", "FN:Sam\r\nN:;Sam;;;\r\nEMAIL:one@x.example\r\n"),
        ),
    ]);
    let first = match d.rows(Scope::All)[1] {
        Row::Contact(e) => e.id().uid.clone(),
        _ => panic!(),
    };
    assert_eq!(first, "u1");
}

// ---- search ----

fn people() -> Directory {
    dir_with(&[
        (
            "b",
            vcard(
                "1",
                "N:Marsh;Mara;;;\r\nFN:Mara Marsh\r\nEMAIL:mara@x.example\r\n",
            ),
        ),
        (
            "b",
            vcard("2", "N:Lee;Ann Marie;;;\r\nFN:Ann Marie Lee\r\n"),
        ),
        (
            "b",
            vcard(
                "3",
                "N:Summers;Sam;;;\r\nFN:Sam Summers\r\nNICKNAME:Marty\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "4",
                "N:Tyler;Tim;;;\r\nFN:Tim Tyler\r\nORG:Marlin Boats\r\n",
            ),
        ),
        (
            "b",
            vcard("5", "N:Ng;Ola;;;\r\nFN:Ola Ng\r\nEMAIL:ola@mar.example\r\n"),
        ),
        (
            "b",
            vcard(
                "6",
                "N:Ode;Ned;;;\r\nFN:Ned Ode\r\nNOTE:Met Mara at the fair\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "7",
                "N:Roe;Rae;;;\r\nFN:Rae Roe\r\nADR:;;5 Mar Street;Sampleton;;;\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "8",
                "N:Pine;Pat;;;\r\nFN:Pat Pine\r\nTEL:+1 (555) 010-0200\r\n",
            ),
        ),
        ("b", vcard("9", "N:Smarts;Sue;;;\r\nFN:Sue Smarts\r\n")),
    ])
}

#[test]
fn start_of_a_name_beats_a_word_start_beats_inside_beats_other_fields() {
    let d = people();
    assert_eq!(
        found(&d, "mar"),
        [
            "Mara Marsh",    // name starts with it (1000)
            "Sam Summers",   // nickname Marty starts with it (1000)
            "Ann Marie Lee", // a later word of the name (900)
            "Sue Smarts",    // inside a word (800)
            "Tim Tyler",     // company start (700)
            "Ola Ng",        // email word start (550)
            "Rae Roe",       // address word start (350)
            "Ned Ode",       // notes word start (200)
        ]
    );
}

#[test]
fn scores_and_fields_are_reported() {
    let d = people();
    let hits = d.search("mar", Scope::All);
    let got: Vec<(u32, MatchField)> = hits.iter().map(|h| (h.score, h.field)).collect();
    assert_eq!(
        got,
        [
            (1000, MatchField::Name),
            (1000, MatchField::Nickname),
            (900, MatchField::Name),
            (800, MatchField::Name),
            (700, MatchField::Company),
            (550, MatchField::Email),
            (350, MatchField::Address),
            (200, MatchField::Notes),
        ]
    );
}

#[test]
fn accents_and_case_are_ignored_in_the_query_and_in_the_data() {
    let d = dir_with(&[
        (
            "b",
            vcard(
                "1",
                "N:M\u{fc}ller;Jos\u{e9};;;\r\nFN:Jos\u{e9} M\u{fc}ller\r\n",
            ),
        ),
        (
            "b",
            vcard(
                "2",
                "N:Sm\u{f8}rrebr\u{f8}d;Jens;;;\r\nFN:Jens Sm\u{f8}rrebr\u{f8}d\r\n",
            ),
        ),
        (
            "b",
            vcard("3", "N:Stra\u{df}e;Anna;;;\r\nFN:Anna Stra\u{df}e\r\n"),
        ),
    ]);
    assert_eq!(found(&d, "JOSE"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "muller"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "M\u{dc}LLER"), ["Jos\u{e9} M\u{fc}ller"]);
    assert_eq!(found(&d, "smorrebrod"), ["Jens Sm\u{f8}rrebr\u{f8}d"]);
    assert_eq!(found(&d, "strasse"), ["Anna Stra\u{df}e"]);
    assert_eq!(d.search("strasse", Scope::All)[0].score, 1000);
    assert_eq!(found(&d, "stra\u{df}e"), ["Anna Stra\u{df}e"]);
}

#[test]
fn several_words_must_all_match_and_a_full_name_prefix_ranks_highest() {
    let d = people();
    assert_eq!(found(&d, "ann lee"), ["Ann Marie Lee"]);
    assert_eq!(found(&d, "lee ann"), ["Ann Marie Lee"]);
    assert_eq!(found(&d, "marsh mara"), ["Mara Marsh"]);
    assert_eq!(found(&d, "mara zzz"), Vec::<String>::new());
    let hits = d.search("ann marie", Scope::All);
    assert_eq!((hits[0].score, hits.len()), (1000, 1));
    let hits = d.search("lee ann", Scope::All);
    assert_eq!(hits[0].score, 1000);
    let hits = d.search("marie lee", Scope::All);
    assert_eq!(hits[0].score, 900);
}

#[test]
fn phone_digits_match_with_any_formatting_and_with_or_without_the_country_code() {
    let d = people();
    for q in [
        "5550100200",
        "555 010",
        "(555) 010-0200",
        "+1 555 010 0200",
        "0100200",
        "555-010-0200",
        "+15550100200",
    ] {
        assert_eq!(found(&d, q), ["Pat Pine"], "{q}");
    }
    assert_eq!(found(&d, "+44 555 010 0200"), ["Pat Pine"]);
    assert_eq!(found(&d, "55"), Vec::<String>::new());
    assert_eq!(found(&d, "5550199"), Vec::<String>::new());
    assert_eq!(d.search("555", Scope::All)[0].field, MatchField::Phone);
}

#[test]
fn a_local_number_finds_a_card_stored_with_a_country_code_and_the_reverse() {
    let d = dir_with(&[
        ("b", vcard("1", "FN:Uk Person\r\nTEL:+44 7700 900123\r\n")),
        ("b", vcard("2", "FN:Local\r\nTEL:07700 900456\r\n")),
    ]);
    assert_eq!(found(&d, "07700 900123"), ["Uk Person"]);
    assert_eq!(found(&d, "7700 900123"), ["Uk Person"]);
    assert_eq!(found(&d, "+44 7700 900456"), ["Local"]);
    assert_eq!(found(&d, "+44 (0)7700 900456"), ["Local"]);
    let d = dir_with(&[("b", vcard("1", "FN:Irish\r\nTEL:087 123 4567\r\n"))]);
    assert_eq!(found(&d, "+353 87 123 4567"), ["Irish"]);
    assert_eq!(found(&d, "00353 87 123 4567"), ["Irish"]);
}

#[test]
fn typos_find_a_name_after_every_exact_match() {
    let d = people();
    assert_eq!(found(&d, "marsch"), ["Mara Marsh"]);
    assert_eq!(found(&d, "mraa"), ["Mara Marsh"]);
    assert_eq!(found(&d, "smmers"), ["Sam Summers"]);
    assert_eq!(found(&d, "tyller"), ["Tim Tyler"]);
    let hits = d.search("marsch", Scope::All);
    assert_eq!((hits[0].score, hits[0].field), (120, MatchField::Name));
    assert_eq!(found(&d, "xyzzy"), Vec::<String>::new());
    // Too short to guess at: two letters match only as written.
    assert_eq!(found(&d, "mx"), Vec::<String>::new());
}

#[test]
fn a_typo_in_the_first_letter_is_not_guessed_but_a_swap_of_the_first_two_is() {
    let d = people();
    assert_eq!(found(&d, "nara"), Vec::<String>::new());
    assert_eq!(found(&d, "amra"), ["Mara Marsh"]);
}

#[test]
fn equal_scores_keep_the_list_order_for_the_current_sort() {
    let mut d = dir_with(&[
        ("b", person("Zed", "Ann")),
        ("b", person("Abe", "Ann Zee")),
        ("b", person("Kay", "Ann")),
    ]);
    assert_eq!(found(&d, "ann"), ["Ann Kay", "Ann Zed", "Ann Zee Abe"]);
    d.set_sort_order(SortOrder::Last);
    assert_eq!(found(&d, "ann"), ["Ann Zee Abe", "Ann Kay", "Ann Zed"]);
}

#[test]
fn a_blank_query_finds_nothing_and_a_query_is_trimmed() {
    let d = people();
    assert!(d.search("", Scope::All).is_empty());
    assert!(d.search("  \t ", Scope::All).is_empty());
    assert_eq!(found(&d, "  mara   marsh "), ["Mara Marsh"]);
}

#[test]
fn search_finds_the_mailing_list_members_email_and_company_units() {
    let d = dir_with(&[
        (
            "b",
            vcard(
                "1",
                "FN:Book club\r\nX-EVOLUTION-LIST:TRUE\r\nEMAIL;X-EVOLUTION-DEST-NAME=Ann:ann@club.example\r\n",
            ),
        ),
        ("b", vcard("2", "FN:Zed\r\nORG:Acme;Research Lab\r\n")),
    ]);
    assert_eq!(found(&d, "ann@club"), ["Book club"]);
    assert_eq!(found(&d, "research"), ["Zed"]);
}

#[test]
fn notes_are_searched_up_to_a_limit_without_splitting_a_character() {
    let long = format!("{}{}tail", "\u{e9}".repeat(3000), " needle ");
    let d = dir_with(&[
        ("b", vcard("1", &format!("FN:Zed\r\nNOTE:{long}\r\n"))),
        ("b", vcard("2", "FN:Amy\r\nNOTE:short needle here\r\n")),
    ]);
    assert_eq!(found(&d, "needle"), ["Amy"]);
    assert_eq!(found(&d, "tail"), Vec::<String>::new());
    assert_eq!(found(&d, "eee"), ["Zed"]);
}

#[test]
fn a_card_naming_one_group_in_two_spellings_counts_once() {
    let mut d = Directory::new();
    d.put(
        ContactId::new("b", "1"),
        Card::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann\r\nCATEGORIES:Friends,friends,Club\r\nEND:VCARD\r\n"),
    );
    assert_eq!(
        d.groups(),
        vec![("Club".to_string(), 1), ("Friends".to_string(), 1)]
    );
}
