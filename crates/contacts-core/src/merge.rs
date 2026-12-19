//! Three-way merge of a form: what the person changed (mine), what the card was when they began (base) and the
//! card as it is now (theirs). The result is a form to apply to *theirs*, so its other lines survive.

use std::collections::HashSet;

use crate::Card;
use crate::fold;
use crate::form::{
    Form, Item, ListKind, PhotoEdit, address_key, date_key, email_key, phone_key, related_key,
    url_key,
};
use crate::model::{Address, PartialDate, Photo, Related};

/// A field of a form, as named in a clash.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Prefix,
    Given,
    Additional,
    Family,
    Suffix,
    Nicknames,
    Organization,
    Units,
    Title,
    Role,
    Birthday,
    Notes,
    Categories,
    Photo,
    /// One part of a repeated entry, named by the line it had in the base card.
    Entry {
        list: ListKind,
        base: usize,
        part: Part,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Value,
    Label,
    Preferred,
    /// The entry as a whole: one side removed it and the other changed it.
    Whole,
}

/// A field both sides changed in different ways. The strings are for showing Mine and Theirs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub field: Field,
    pub mine: String,
    pub theirs: String,
}

/// The merged form and the clashes in it. For each clash the form holds Mine unless the merge was asked to take
/// Theirs for that field.
#[derive(Clone, Debug)]
pub struct Merged {
    pub form: Form,
    pub clashes: Vec<Clash>,
}

impl Merged {
    pub fn is_clean(&self) -> bool {
        self.clashes.is_empty()
    }

    /// Writes the merged form into the card it was merged against.
    pub fn apply(&self, theirs: &Card) -> Card {
        crate::apply(theirs, &self.form)
    }
}

/// Merges with every clash resolved as Mine.
pub fn merge(base: &Card, mine: &Form, theirs: &Card) -> Merged {
    merge_choosing(base, mine, theirs, &HashSet::new())
}

/// Merges, taking Theirs for the fields in `use_theirs`.
pub fn merge_choosing(
    base: &Card,
    mine: &Form,
    theirs: &Card,
    use_theirs: &HashSet<Field>,
) -> Merged {
    let b = normalized(Form::from_card(base));
    let m = normalized(mine.clone());
    let t = normalized(Form::from_card(theirs));
    let mut cx = Cx {
        choose: use_theirs,
        clashes: Vec::new(),
    };
    let mut out = t.clone();

    out.name.prefix = cx.scalar(
        Field::Prefix,
        &b.name.prefix,
        &m.name.prefix,
        &t.name.prefix,
        str_show,
    );
    out.name.given = cx.scalar(
        Field::Given,
        &b.name.given,
        &m.name.given,
        &t.name.given,
        str_show,
    );
    out.name.additional = cx.scalar(
        Field::Additional,
        &b.name.additional,
        &m.name.additional,
        &t.name.additional,
        str_show,
    );
    out.name.family = cx.scalar(
        Field::Family,
        &b.name.family,
        &m.name.family,
        &t.name.family,
        str_show,
    );
    out.name.suffix = cx.scalar(
        Field::Suffix,
        &b.name.suffix,
        &m.name.suffix,
        &t.name.suffix,
        str_show,
    );
    out.organization.name = cx.scalar(
        Field::Organization,
        &b.organization.name,
        &m.organization.name,
        &t.organization.name,
        str_show,
    );
    out.organization.units = cx.scalar(
        Field::Units,
        &b.organization.units,
        &m.organization.units,
        &t.organization.units,
        |u| u.join("; "),
    );
    out.title = cx.scalar(Field::Title, &b.title, &m.title, &t.title, str_show);
    out.role = cx.scalar(Field::Role, &b.role, &m.role, &t.role, str_show);
    out.notes = cx.scalar(Field::Notes, &b.notes, &m.notes, &t.notes, str_show);
    out.birthday = cx.scalar(
        Field::Birthday,
        &b.birthday,
        &m.birthday,
        &t.birthday,
        |d| d.map(|d| d.to_string()).unwrap_or_default(),
    );
    out.nicknames = merge_set(&b.nicknames, &m.nicknames, &t.nicknames);
    out.categories = merge_set(&b.categories, &m.categories, &t.categories);
    out.photo = merge_photo(&mut cx, base, theirs, &m.photo);

    out.phones = cx.list(
        ListKind::Phones,
        &b.phones,
        &m.phones,
        &t.phones,
        &phone_key,
        &str_show,
    );
    out.emails = cx.list(
        ListKind::Emails,
        &b.emails,
        &m.emails,
        &t.emails,
        &email_key,
        &str_show,
    );
    out.addresses = cx.list(
        ListKind::Addresses,
        &b.addresses,
        &m.addresses,
        &t.addresses,
        &address_key,
        &|a: &Address| a.one_line(),
    );
    out.urls = cx.list(
        ListKind::Urls,
        &b.urls,
        &m.urls,
        &t.urls,
        &url_key,
        &str_show,
    );
    out.dates = cx.list(
        ListKind::Dates,
        &b.dates,
        &m.dates,
        &t.dates,
        &date_key,
        &|d: &PartialDate| d.to_string(),
    );
    out.related = cx.list(
        ListKind::Related,
        &b.related,
        &m.related,
        &t.related,
        &related_key,
        &|r: &Related| r.reference.clone().unwrap_or_else(|| r.name.clone()),
    );
    Merged {
        form: out,
        clashes: cx.clashes,
    }
}

fn str_show<T: AsRef<str> + ?Sized>(s: &T) -> String {
    s.as_ref().to_string()
}

/// Text trimmed and empty set members dropped, so the three sides compare by meaning.
pub(crate) fn normalized(mut f: Form) -> Form {
    let t = |s: &mut String| *s = s.trim().to_string();
    t(&mut f.name.prefix);
    t(&mut f.name.given);
    t(&mut f.name.additional);
    t(&mut f.name.family);
    t(&mut f.name.suffix);
    t(&mut f.organization.name);
    t(&mut f.title);
    t(&mut f.role);
    f.notes = f.notes.replace("\r\n", "\n").trim_end().to_string();
    f.organization.units = f
        .organization
        .units
        .iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    for list in [&mut f.nicknames, &mut f.categories] {
        let mut seen: Vec<String> = Vec::new();
        for s in list.iter() {
            let s = s.trim().to_string();
            if !s.is_empty() && !seen.iter().any(|x| fold(x) == fold(&s)) {
                seen.push(s);
            }
        }
        *list = seen;
    }
    f
}

struct Cx<'a> {
    choose: &'a HashSet<Field>,
    clashes: Vec<Clash>,
}

impl Cx<'_> {
    fn scalar<T: Clone + PartialEq>(
        &mut self,
        field: Field,
        base: &T,
        mine: &T,
        theirs: &T,
        show: impl Fn(&T) -> String,
    ) -> T {
        if mine == base {
            return theirs.clone();
        }
        if theirs == base || mine == theirs {
            return mine.clone();
        }
        self.clash(field, show(mine), show(theirs), mine, theirs)
    }

    fn clash<T: Clone>(
        &mut self,
        field: Field,
        mine_text: String,
        theirs_text: String,
        mine: &T,
        theirs: &T,
    ) -> T {
        let pick = if self.choose.contains(&field) {
            theirs
        } else {
            mine
        };
        self.clashes.push(Clash {
            field,
            mine: mine_text,
            theirs: theirs_text,
        });
        pick.clone()
    }

    fn list<T: Clone + PartialEq>(
        &mut self,
        list: ListKind,
        base: &[Item<T>],
        mine: &[Item<T>],
        theirs: &[Item<T>],
        key: &dyn Fn(&T) -> String,
        show: &dyn Fn(&T) -> String,
    ) -> Vec<Item<T>> {
        let b2t = match_items(base, theirs, key);
        let same = |a: &Item<T>, b: &Item<T>| {
            key(&a.value) == key(&b.value) && a.label == b.label && a.preferred == b.preferred
        };
        // For each theirs item: Some(merged item) or None when it is removed. Unmatched ones pass through.
        let mut out_for: Vec<Option<Item<T>>> = theirs.iter().cloned().map(Some).collect();
        let mut readded: Vec<Item<T>> = Vec::new();
        let matched_theirs: HashSet<usize> = b2t.iter().flatten().copied().collect();

        for (bi, b) in base.iter().enumerate() {
            let m = mine
                .iter()
                .find(|m| m.origin.is_some() && m.origin == b.origin);
            let tj = b2t[bi];
            let base_line = b.origin.unwrap_or(usize::MAX);
            let fld = |part| Field::Entry {
                list,
                base: base_line,
                part,
            };
            match (m, tj) {
                (None, None) => {}
                (None, Some(j)) => {
                    let t = &theirs[j];
                    if same(b, t) {
                        out_for[j] = None;
                    } else {
                        let keep = self.choose.contains(&fld(Part::Whole));
                        self.clashes.push(Clash {
                            field: fld(Part::Whole),
                            mine: String::new(),
                            theirs: show(&t.value),
                        });
                        if !keep {
                            out_for[j] = None;
                        }
                    }
                }
                (Some(m), None) => {
                    if !same(b, m) {
                        let keep_mine = !self.choose.contains(&fld(Part::Whole));
                        self.clashes.push(Clash {
                            field: fld(Part::Whole),
                            mine: show(&m.value),
                            theirs: String::new(),
                        });
                        if keep_mine {
                            readded.push(Item {
                                origin: None,
                                ..m.clone()
                            });
                        }
                    }
                }
                (Some(m), Some(j)) => {
                    let t = &theirs[j];
                    let bv = key(&b.value);
                    let value = if key(&m.value) == bv {
                        t.value.clone()
                    } else if key(&t.value) == bv || key(&m.value) == key(&t.value) {
                        m.value.clone()
                    } else {
                        self.clash(
                            fld(Part::Value),
                            show(&m.value),
                            show(&t.value),
                            &m.value,
                            &t.value,
                        )
                    };
                    let label =
                        self.entry_part(fld(Part::Label), &b.label, &m.label, &t.label, |l| {
                            l.name.clone()
                        });
                    let preferred = self.entry_part(
                        fld(Part::Preferred),
                        &b.preferred,
                        &m.preferred,
                        &t.preferred,
                        |p| p.to_string(),
                    );
                    out_for[j] = Some(Item {
                        origin: t.origin,
                        value,
                        label,
                        preferred,
                    });
                }
            }
        }

        // Entries added in the form; one that theirs added too is the same entry.
        let mut added: Vec<Item<T>> = Vec::new();
        for m in mine {
            let known = m.origin.is_some() && base.iter().any(|b| b.origin == m.origin);
            if known {
                continue;
            }
            let twin = theirs.iter().enumerate().any(|(j, t)| {
                !matched_theirs.contains(&j) && key(&t.value) == key(&m.value) && t.label == m.label
            });
            if !twin {
                added.push(Item {
                    origin: None,
                    ..m.clone()
                });
            }
        }
        out_for
            .into_iter()
            .flatten()
            .chain(readded)
            .chain(added)
            .collect()
    }

    fn entry_part<V: Clone + PartialEq>(
        &mut self,
        field: Field,
        base: &V,
        mine: &V,
        theirs: &V,
        show: impl Fn(&V) -> String,
    ) -> V {
        self.scalar(field, base, mine, theirs, show)
    }
}

fn merge_set(base: &[String], mine: &[String], theirs: &[String]) -> Vec<String> {
    let has = |l: &[String], s: &String| l.iter().any(|x| fold(x) == fold(s));
    let mut out: Vec<String> = theirs
        .iter()
        .filter(|s| !(has(base, s) && !has(mine, s)))
        .cloned()
        .collect();
    for s in mine {
        if !has(base, s) && !has(&out, s) {
            out.push(s.clone());
        }
    }
    out
}

/// Pairs each base item with the item of `other` that is the same entry: same value and label, then same value,
/// then same label among those left, in order.
pub(crate) fn match_items<T>(
    base: &[Item<T>],
    other: &[Item<T>],
    key: &dyn Fn(&T) -> String,
) -> Vec<Option<usize>> {
    let mut taken = vec![false; other.len()];
    let mut out: Vec<Option<usize>> = vec![None; base.len()];
    for pass in 0..3 {
        for (i, b) in base.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let found = other.iter().enumerate().position(|(j, o)| {
                !taken[j]
                    && match pass {
                        0 => key(&o.value) == key(&b.value) && o.label == b.label,
                        1 => key(&o.value) == key(&b.value),
                        _ => o.label == b.label,
                    }
            });
            if let Some(j) = found {
                taken[j] = true;
                out[i] = Some(j);
            }
        }
    }
    out
}

/// Whether two cards hold the same picture as far as anyone can tell: a link and embedded data cannot be compared,
/// because EDS swaps one for the other.
pub(crate) fn photo_same(a: &Card, b: &Card) -> bool {
    match (&a.contact().photo, &b.contact().photo) {
        (None, None) => true,
        (Some(Photo::Embedded { .. }), Some(Photo::Embedded { .. })) => {
            a.photo_bytes() == b.photo_bytes()
        }
        (Some(Photo::Location(x)), Some(Photo::Location(y))) => x == y,
        (Some(_), Some(_)) => true,
        _ => false,
    }
}

fn merge_photo(cx: &mut Cx<'_>, base: &Card, theirs: &Card, mine: &PhotoEdit) -> PhotoEdit {
    if *mine == PhotoEdit::Keep {
        return PhotoEdit::Keep;
    }
    let their_has = theirs.contact().photo.is_some();
    let already = match mine {
        PhotoEdit::Remove => !their_has,
        PhotoEdit::Replace { bytes, .. } => {
            theirs.photo_bytes().as_deref() == Some(bytes.as_slice())
        }
        PhotoEdit::Keep => true,
    };
    if already {
        return PhotoEdit::Keep;
    }
    if photo_same(base, theirs) {
        return mine.clone();
    }
    let text = match mine {
        PhotoEdit::Remove => "removed",
        _ => "new picture",
    };
    cx.clash(
        Field::Photo,
        text.into(),
        "changed".into(),
        mine,
        &PhotoEdit::Keep,
    )
}
