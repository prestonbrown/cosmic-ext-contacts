//! Three-way merge of a form: what the person changed (mine), what the card was when they began (base) and the
//! card as it is now (theirs). The result is a form to apply to *theirs*, so its other lines survive.

use std::collections::HashSet;

use crate::Card;
use crate::form::{
    Form, Item, ListKind, PhotoEdit, address_key, date_key, email_key, phone_key, related_key,
    url_key,
};
use crate::model::{Address, PartialDate, Related};
use crate::photo::{Picture, Pictures};
use crate::sameness::{Sameness, value_cmp};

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
    /// A picture that could not be read, so a save cannot be confirmed. Only `edit_missing` reports it.
    PhotoUnknown,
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
        crate::apply::apply(theirs, &self.form)
    }
}

/// Merges with every clash resolved as Mine.
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
pub fn merge(base: &Card, mine: &Form, theirs: &Card) -> Merged {
    merge_with(base, mine, theirs, &Pictures::none())
}

/// Merges, comparing pictures by their bytes through `pics`.
pub fn merge_with(base: &Card, mine: &Form, theirs: &Card, pics: &Pictures<'_>) -> Merged {
    merge_choosing_with(base, mine, theirs, &HashSet::new(), pics)
}

/// Merges, taking Theirs for the fields in `use_theirs`.
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
pub fn merge_choosing(
    base: &Card,
    mine: &Form,
    theirs: &Card,
    use_theirs: &HashSet<Field>,
) -> Merged {
    merge_choosing_with(base, mine, theirs, use_theirs, &Pictures::none())
}

/// `merge_choosing` with pictures compared by their bytes through `pics`.
pub fn merge_choosing_with(
    base: &Card,
    mine: &Form,
    theirs: &Card,
    use_theirs: &HashSet<Field>,
    pics: &Pictures<'_>,
) -> Merged {
    let b = normalized(Form::from_card_impl(base));
    let m = normalized(mine.clone());
    let t = normalized(Form::from_card_impl(theirs));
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
        // A date still missing its month or day is no change.
        &m.birthday.filter(PartialDate::is_complete),
        &t.birthday,
        |d| d.map(|d| d.to_string()).unwrap_or_default(),
    );
    out.nicknames = merge_set(&b.nicknames, &m.nicknames, &t.nicknames);
    out.categories = merge_set(&b.categories, &m.categories, &t.categories);
    out.photo = merge_photo(&mut cx, base, theirs, &m.photo, pics);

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
            if !s.is_empty() && !seen.contains(&s) {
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
        // A copy of an entry (the same origin twice) is a new entry; only the first keeps the line.
        let mut seen = HashSet::new();
        let mine_owned: Vec<Item<T>> = mine
            .iter()
            .map(|m| match m.origin {
                Some(o) if !seen.insert(o) => Item {
                    origin: None,
                    ..m.clone()
                },
                _ => m.clone(),
            })
            .collect();
        let mine = &mine_owned[..];
        let b2t = match_items(base, theirs, key);
        let matched_theirs: HashSet<usize> = b2t.iter().flatten().copied().collect();
        // Theirs holds the entry as the base did, or with its value only reformatted (a server may do that).
        let untouched = |a: &Item<T>, b: &Item<T>| {
            value_cmp(&a.value, &b.value, key) != Sameness::Different
                && a.label == b.label
                && a.preferred == b.preferred
        };
        // For each theirs item: Some(merged item), or None when it is removed. Items nobody paired pass through.
        let mut out_for: Vec<Option<Item<T>>> = theirs.iter().cloned().map(Some).collect();
        let mut readded: Vec<Item<T>> = Vec::new();
        // Results the merge made from my edit; each may duplicate an entry theirs added on its own.
        let mut made: Vec<usize> = Vec::new();

        for (bi, b) in base.iter().enumerate() {
            let m = mine
                .iter()
                .find(|m| m.origin.is_some() && m.origin == b.origin);
            let base_line = b.origin.unwrap_or(usize::MAX);
            let fld = |part| Field::Entry {
                list,
                base: base_line,
                part,
            };
            match (m, b2t[bi]) {
                (None, None) => {}
                (None, Some(j)) => {
                    let t = &theirs[j];
                    if untouched(b, t) {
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
                    if *m != *b {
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
                    // Whether I edited is exact equality; whether theirs did is "not provably the same".
                    let mine_edited = m.value != b.value;
                    // A value theirs only reformatted is not an edit unless mine was a reformatting too: then the two
                    // cannot be told apart.
                    let theirs_edited = match value_cmp(&b.value, &t.value, key) {
                        Sameness::Same => false,
                        Sameness::Different => true,
                        Sameness::Unknown => key(&m.value) == key(&b.value),
                    };
                    let value = if !mine_edited {
                        t.value.clone()
                    } else if !theirs_edited || m.value == t.value || key(&m.value) == key(&t.value)
                    {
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
                    if mine_edited || m.label != b.label || m.preferred != b.preferred {
                        made.push(j);
                    }
                    out_for[j] = Some(Item {
                        origin: t.origin,
                        value,
                        label,
                        preferred,
                        template: None,
                    });
                }
            }
        }

        // An entry theirs added that equals what my edit made is the same entry: keep one, with either preference.
        let twin_of = |out_for: &[Option<Item<T>>], it: &Item<T>, skip: Option<usize>| {
            theirs.iter().enumerate().position(|(u, t)| {
                !matched_theirs.contains(&u)
                    && Some(u) != skip
                    && out_for[u].is_some()
                    && key(&t.value) == key(&it.value)
                    && t.label == it.label
            })
        };
        for j in made {
            let Some(it) = out_for[j].clone() else {
                continue;
            };
            if let Some(u) = twin_of(&out_for, &it, Some(j)) {
                let pref = out_for[u].as_ref().is_some_and(|t| t.preferred);
                if let Some(x) = out_for[j].as_mut() {
                    x.preferred |= pref;
                }
                out_for[u] = None;
            }
        }
        let mut pending: Vec<Item<T>> = readded;
        for m in mine {
            let known = m.origin.is_some() && base.iter().any(|b| b.origin == m.origin);
            if !known {
                pending.push(Item {
                    origin: None,
                    ..m.clone()
                });
            }
        }
        let mut added: Vec<Item<T>> = Vec::new();
        for it in pending {
            match twin_of(&out_for, &it, None) {
                Some(u) => {
                    if let Some(t) = out_for[u].as_mut() {
                        t.preferred |= it.preferred;
                    }
                }
                None => added.push(it),
            }
        }
        out_for.into_iter().flatten().chain(added).collect()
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
    let mut out: Vec<String> = theirs
        .iter()
        .filter(|s| !base.contains(s) || mine.contains(s))
        .cloned()
        .collect();
    for s in mine {
        if !base.contains(s) && !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

/// Pairs each base item with the item of `other` that is the same entry: same value and label, then same value,
/// then a label that only one item on each side still has. Anything else stays unpaired, so a deleted entry is never
/// taken for an edited one.
pub(crate) fn match_items<T>(
    base: &[Item<T>],
    other: &[Item<T>],
    key: &dyn Fn(&T) -> String,
) -> Vec<Option<usize>> {
    let mut taken = vec![false; other.len()];
    let mut out: Vec<Option<usize>> = vec![None; base.len()];
    for pass in 0..2 {
        for (i, b) in base.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let found = other.iter().enumerate().position(|(j, o)| {
                !taken[j] && key(&o.value) == key(&b.value) && (pass == 1 || o.label == b.label)
            });
            if let Some(j) = found {
                taken[j] = true;
                out[i] = Some(j);
            }
        }
    }
    for (i, b) in base.iter().enumerate() {
        if out[i].is_some() {
            continue;
        }
        let same_base = base
            .iter()
            .enumerate()
            .filter(|(k, x)| out[*k].is_none() && x.label == b.label)
            .count();
        let left: Vec<usize> = other
            .iter()
            .enumerate()
            .filter(|(j, o)| !taken[*j] && o.label == b.label)
            .map(|(j, _)| j)
            .collect();
        if same_base == 1 && left.len() == 1 {
            taken[left[0]] = true;
            out[i] = Some(left[0]);
        }
    }
    out
}

fn merge_photo(
    cx: &mut Cx<'_>,
    base: &Card,
    theirs: &Card,
    mine: &PhotoEdit,
    pics: &Pictures<'_>,
) -> PhotoEdit {
    if *mine == PhotoEdit::Keep {
        return PhotoEdit::Keep;
    }
    let theirs_pic = Picture::of(theirs, pics.reader);
    let wanted = match mine {
        PhotoEdit::Remove => Picture::Absent,
        PhotoEdit::Replace { bytes, .. } => Picture::of_bytes(bytes),
        PhotoEdit::Keep => return PhotoEdit::Keep,
    };
    if wanted.cmp(&theirs_pic) == Sameness::Same {
        return PhotoEdit::Keep;
    }
    // Only a picture provably unchanged since the base lets my change through.
    if pics.base_of(base).cmp(&theirs_pic) == Sameness::Same {
        return mine.clone();
    }
    let text = match mine {
        PhotoEdit::Remove => "removed",
        _ => "new picture",
    };
    let theirs_text = if theirs_pic == Picture::Unknown {
        "cannot be read"
    } else {
        "changed"
    };
    cx.clash(
        Field::Photo,
        text.into(),
        theirs_text.into(),
        mine,
        &PhotoEdit::Keep,
    )
}
