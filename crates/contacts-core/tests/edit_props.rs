//! For every fixture card and every single-field edit: the lines the edit does not own are unchanged, in order,
//! and reading the result back gives the edited form.

mod common;
use contacts_core::raw::*;
use contacts_core::*;

type Edit = (String, Vec<usize>, Box<dyn Fn(&mut Form)>);

/// The lines sharing a group with line `i`, and `i` itself.
fn owned(c: &Card, i: usize) -> Vec<usize> {
    let doc = c.document();
    let mut group = None;
    doc.for_each_prop(|l, p| {
        if l == i {
            group = p.group.map(|g| g.to_ascii_lowercase());
        }
    });
    let mut out = vec![i];
    if let Some(g) = group {
        doc.for_each_prop(|l, p| {
            if p.group.map(|x| x.to_ascii_lowercase()) == Some(g.clone()) {
                out.push(l);
            }
        });
    }
    out
}

fn one(c: &Card, lines: &[usize]) -> Vec<usize> {
    lines.iter().flat_map(|&i| owned(c, i)).collect()
}

fn edits(c: &Card) -> Vec<Edit> {
    let l = &c.contact().lines;
    let mut v: Vec<Edit> = Vec::new();
    let mut name_lines: Vec<usize> = l.name.iter().chain(&l.full_name).copied().collect();
    name_lines.extend(&l.organization);
    v.push((
        "given".into(),
        name_lines.clone(),
        Box::new(|f| f.name.given = format!("{} Zed", f.name.given).trim().to_string()),
    ));
    v.push((
        "family".into(),
        name_lines.clone(),
        Box::new(|f| f.name.family = "Zyx".into()),
    ));
    v.push((
        "org".into(),
        name_lines,
        Box::new(|f| f.organization.name = "Zed Co".into()),
    ));
    v.push((
        "title".into(),
        l.title.iter().copied().collect(),
        Box::new(|f| f.title = "Chief".into()),
    ));
    v.push((
        "role".into(),
        l.role.iter().copied().collect(),
        Box::new(|f| f.role = "Lead".into()),
    ));
    v.push((
        "nick".into(),
        l.nicknames.clone(),
        Box::new(|f| f.nicknames.push("Zed".into())),
    ));
    v.push((
        "cats".into(),
        l.categories.clone(),
        Box::new(|f| f.categories.push("Zeds".into())),
    ));
    v.push((
        "notes".into(),
        l.notes.clone(),
        Box::new(|f| f.notes = "a note, with; marks".into()),
    ));
    v.push((
        "birthday".into(),
        l.birthday.iter().copied().collect(),
        Box::new(|f| {
            f.birthday = Some(PartialDate {
                year: None,
                month: 12,
                day: 24,
            })
        }),
    ));
    v.push((
        "photo-remove".into(),
        l.photos.iter().flat_map(|&i| [i, i + 1]).collect(),
        Box::new(|f| f.photo = PhotoEdit::Remove),
    ));
    v.push((
        "photo-replace".into(),
        l.photos.iter().flat_map(|&i| [i, i + 1]).collect(),
        Box::new(|f| {
            f.photo = PhotoEdit::Replace {
                bytes: vec![9, 8, 7, 6, 5],
                mime: "image/png".into(),
            }
        }),
    ));
    macro_rules! list {
        ($field:ident, $lines:ident, $new:expr) => {
            for i in 0..c.contact().$field.len() {
                let owned_lines = one(c, &[l.$lines[i]]);
                let nm = stringify!($field);
                v.push((
                    format!("{nm}-{i}-remove"),
                    owned_lines.clone(),
                    Box::new(move |f| {
                        f.$field.remove(i);
                    }),
                ));
                v.push((
                    format!("{nm}-{i}-label"),
                    owned_lines.clone(),
                    Box::new(move |f| {
                        f.$field[i].label = Label::custom("Zed label");
                    }),
                ));
                v.push((
                    format!("{nm}-{i}-known"),
                    owned_lines.clone(),
                    Box::new(move |f| {
                        f.$field[i].label = Label::known("other");
                    }),
                ));
                v.push((
                    format!("{nm}-{i}-pref"),
                    owned_lines.clone(),
                    Box::new(move |f| {
                        f.$field[i].preferred = !f.$field[i].preferred;
                    }),
                ));
                v.push((
                    format!("{nm}-{i}-value"),
                    owned_lines,
                    Box::new(move |f| {
                        let new: fn(&mut _) = $new;
                        new(&mut f.$field[i].value);
                    }),
                ));
            }
        };
    }
    list!(phones, phones, |s: &mut String| s.push('9'));
    list!(emails, emails, |s: &mut String| *s =
        "zed@example.com".into());
    list!(urls, urls, |s: &mut String| *s =
        "https://zed.example.com/x".into());
    list!(addresses, addresses, |a: &mut Address| a.street =
        "9 Zed St".into());
    list!(dates, dates, |d: &mut PartialDate| d.day =
        if d.day == 9 { 10 } else { 9 });
    list!(related, related, |r: &mut Related| {
        r.name = "Zed Relative".into();
        r.reference = None;
    });
    v.push((
        "phone-add".into(),
        vec![],
        Box::new(|f| {
            f.phones
                .push(Item::new("555 0000".into(), Label::known("mobile")))
        }),
    ));
    if c.contact().kind != Kind::MailingList {
        v.push((
            "email-add".into(),
            vec![],
            Box::new(|f| {
                f.emails
                    .push(Item::new("add@example.com".into(), Label::custom("Side")))
            }),
        ));
    }
    v
}

fn strip<T: std::fmt::Debug>(l: &[Item<T>]) -> Vec<String> {
    let mut v: Vec<String> = l
        .iter()
        .map(|i| format!("{:?}|{:?}|{}", i.value, i.label, i.preferred))
        .collect();
    v.sort();
    v
}

fn same_meaning(a: &Form, b: &Form) -> Result<(), String> {
    macro_rules! eq {
        ($($f:ident).+) => {
            if a.$($f).+ != b.$($f).+ {
                return Err(format!("{} differs: {:?} vs {:?}", stringify!($($f).+), a.$($f).+, b.$($f).+));
            }
        };
    }
    eq!(name);
    eq!(title);
    eq!(role);
    eq!(birthday);
    eq!(organization);
    if a.notes.trim_end() != b.notes.trim_end() {
        return Err("notes".into());
    }
    let sorted = |v: &Vec<String>| {
        let mut s: Vec<String> = v.iter().map(|x| x.to_lowercase()).collect();
        s.sort();
        s
    };
    if sorted(&a.nicknames) != sorted(&b.nicknames) {
        return Err("nicknames".into());
    }
    if sorted(&a.categories) != sorted(&b.categories) {
        return Err("categories".into());
    }
    for (n, x, y) in [
        ("phones", strip(&a.phones), strip(&b.phones)),
        ("emails", strip(&a.emails), strip(&b.emails)),
        ("urls", strip(&a.urls), strip(&b.urls)),
        ("addresses", strip(&a.addresses), strip(&b.addresses)),
        ("dates", strip(&a.dates), strip(&b.dates)),
        ("related", strip(&a.related), strip(&b.related)),
    ] {
        if x != y {
            return Err(format!("{n} differ: {x:?} vs {y:?}"));
        }
    }
    Ok(())
}

#[test]
fn every_single_field_edit_changes_only_its_own_lines() {
    let mut count = 0;
    let mut problems: Vec<String> = Vec::new();
    for (file, bytes) in common::all_fixtures() {
        let card = Card::from_bytes(&bytes);
        let doc = card.document();
        for (name, owned_lines, edit) in edits(&card) {
            let mut form = Form::from_card(&card);
            edit(&mut form);
            let out = apply(&card, &form);
            count += 1;
            let odoc = out.document();
            let untouched: Vec<&[u8]> = (0..doc.len())
                .filter(|i| !owned_lines.contains(i))
                .map(|i| doc.line(i).unwrap())
                .collect();
            let mut at = 0;
            for line in &untouched {
                match (at..odoc.len()).find(|&j| odoc.line(j).unwrap() == *line) {
                    Some(j) => at = j + 1,
                    None => {
                        problems.push(format!(
                            "{file} {name}: line lost or moved: {:?}",
                            String::from_utf8_lossy(line)
                        ));
                        break;
                    }
                }
            }
            if !matches!(form.photo, PhotoEdit::Keep) {
                continue;
            }
            let back = Form::from_card(&out);
            if let Err(e) = same_meaning(&form, &back) {
                problems.push(format!("{file} {name}: read back differs: {e}"));
            }
        }
    }
    assert!(count > 400, "only {count} edits ran");
    assert!(
        problems.is_empty(),
        "{} of {count} edits:\n{}",
        problems.len(),
        problems.join("\n")
    );
}
