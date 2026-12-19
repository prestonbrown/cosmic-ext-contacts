//! Writing a form into a card: only the properties that differ from what the card holds are touched.

use std::collections::{HashMap, HashSet};

use crate::Card;
use crate::document::{Document, eol_len};
use crate::form::{Form, Item, ListKind, PhotoEdit, apple_builtin, type_words};
use crate::model::{Address, Contact, Label, NON_LABEL_TYPES, PartialDate, Related, join_name};
use crate::plan::Plan;
use crate::write::{RawLine, Version, card_eol, encode_b64, escape};

/// Writes `form` into `card`. Lines the form does not change keep their bytes; a form equal to the card's own
/// returns the same bytes.
pub fn apply(card: &Card, form: &Form) -> Card {
    let mut cx = Cx::new(card);
    cx.run(form);
    if cx.plan.is_empty() {
        return card.clone();
    }
    let bytes = cx.plan.write(card.document(), cx.end, cx.eol);
    Card::from_bytes(&bytes)
}

/// A card with nothing in it but a fresh UID, as vCard 3.0.
pub(crate) fn blank_card() -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{}\r\nEND:VCARD\r\n",
        crate::write::new_uid()
    ))
}

/// A new card made from a form: vCard 3.0 with a fresh UID.
pub fn new_card(form: &Form) -> Card {
    apply(&blank_card(), form)
}

struct Group {
    /// Every line in the group: (line, upper-case property name).
    lines: Vec<(usize, String)>,
}

struct Cx<'a> {
    doc: &'a Document,
    c: &'a Contact,
    version: Version,
    eol: &'static [u8],
    plan: Plan,
    end: Option<usize>,
    /// The line the first properties of a card go after: its UID, or its VERSION.
    version_line: Option<usize>,
    groups: HashMap<Vec<u8>, Group>,
    next_item: u32,
}

/// What a value needs written besides its text.
struct Enc {
    text: String,
    set: Vec<(&'static str, String)>,
    remove: Vec<&'static str>,
}

impl Enc {
    fn text(t: String) -> Enc {
        Enc {
            text: t,
            set: Vec::new(),
            remove: Vec::new(),
        }
    }
}

struct Spec<'s, T> {
    kind: ListKind,
    /// The property name for a new line, and parameters it needs.
    new_prop: &'s dyn Fn(&Item<T>, Version) -> (&'static str, Vec<(&'static str, String)>),
    /// Whether a line with this name can be rewritten in place; the flag says the label changes.
    in_place: &'s dyn Fn(&str, bool) -> bool,
    encode: &'s dyn Fn(&T, Version, Option<&RawLine>) -> Enc,
    /// A value with nothing in it is not written.
    blank: &'s dyn Fn(&T) -> bool,
}

impl<'a> Cx<'a> {
    fn new(card: &'a Card) -> Cx<'a> {
        let doc = card.document();
        let mut groups: HashMap<Vec<u8>, Group> = HashMap::new();
        let (mut end, mut version_line, mut uid_line, mut begun) = (None, None, None, false);
        doc.for_each_prop(|i, p| {
            if p.is("BEGIN") {
                begun = true;
            }
            if p.is("END")
                && p.value.trim_ascii().eq_ignore_ascii_case(b"VCARD")
                && end.is_none()
                && begun
            {
                end = Some(i);
            }
            if p.is("VERSION") && version_line.is_none() {
                version_line = Some(i);
            }
            if p.is("UID") && uid_line.is_none() {
                uid_line = Some(i);
            }
            if let Some(g) = p.group {
                groups
                    .entry(g.to_ascii_lowercase())
                    .or_insert_with(|| Group { lines: Vec::new() })
                    .lines
                    .push((i, String::from_utf8_lossy(p.name).to_ascii_uppercase()));
            }
        });
        Cx {
            doc,
            c: card.contact(),
            version: Version::of(doc),
            eol: card_eol(doc),
            plan: Plan::default(),
            end,
            version_line: uid_line
                .filter(|u| version_line.is_none_or(|v| *u > v))
                .or(version_line),
            groups,
            next_item: 1,
        }
    }

    // ---- line helpers ----

    fn raw(&self, i: usize) -> Option<RawLine> {
        RawLine::parse(&self.doc.logical(i)?)
    }

    fn tail_of(&self, i: usize) -> &[u8] {
        let l = self.doc.line(i).unwrap_or_default();
        &l[l.len() - eol_len(l)..]
    }

    fn rewrite(&mut self, i: usize, rl: &RawLine) {
        let bytes = rl.to_bytes(self.eol, self.tail_of(i));
        self.plan.replace(i, bytes);
    }

    fn fresh(&self, rl: &RawLine) -> Vec<u8> {
        rl.to_bytes(self.eol, self.eol)
    }

    fn append(&mut self, rl: &RawLine) {
        let b = self.fresh(rl);
        self.plan.append(b);
    }

    fn text_line(&self, name: &str, text: &str) -> RawLine {
        let mut rl = RawLine::new(None, name);
        rl.set_text(text, self.version);
        rl
    }

    /// An unused `itemN` group name.
    fn new_group(&mut self) -> String {
        loop {
            let g = format!("item{}", self.next_item);
            self.next_item += 1;
            if !self.groups.contains_key(g.as_bytes()) {
                return g;
            }
        }
    }

    /// Deletes a property line and, when nothing else uses its group, the group's label lines.
    fn delete_line(&mut self, i: usize) {
        self.plan.delete(i);
        let Some(rl) = self.raw(i) else { return };
        let Some(g) = rl.group().map(|g| g.to_ascii_lowercase()) else {
            return;
        };
        let Some(group) = self.groups.get(&g) else {
            return;
        };
        let shared = group.lines.iter().any(|(l, n)| {
            !self.plan.is_deleted(*l) && *l != i && n != "X-ABLABEL" && n != "X-ABADR"
        });
        if shared {
            return;
        }
        let helpers: Vec<usize> = group.lines.iter().map(|(l, _)| *l).collect();
        for l in helpers {
            self.plan.delete(l);
        }
    }

    // ---- scalar fields ----

    fn set_simple(&mut self, name: &str, line: Option<usize>, old: &str, new: &str) {
        let new = new.trim();
        if new == old {
            return;
        }
        match (line, new.is_empty()) {
            (Some(i), true) => self.delete_line(i),
            (Some(i), false) => match self.raw(i) {
                Some(mut rl) => {
                    rl.set_text(&escape(new, self.version), self.version);
                    self.rewrite(i, &rl);
                }
                None => {
                    let rl = self.text_line(name, &escape(new, self.version));
                    self.append(&rl);
                }
            },
            (None, false) => {
                let rl = self.text_line(name, &escape(new, self.version));
                self.append(&rl);
            }
            (None, true) => {}
        }
    }

    /// Replaces every line that makes up one list or text value (nicknames, categories, notes) with one line.
    fn set_merged(&mut self, name: &str, lines: &[usize], value: Option<String>) {
        let Some(value) = value else {
            for &i in lines {
                self.delete_line(i);
            }
            return;
        };
        match lines.split_first() {
            Some((&first, rest)) => {
                let canonical = self
                    .raw(first)
                    .filter(|r| r.name().eq_ignore_ascii_case(name.as_bytes()));
                match canonical {
                    Some(mut rl) => {
                        rl.set_text(&value, self.version);
                        self.rewrite(first, &rl);
                    }
                    None => {
                        let rl = self.text_line(name, &value);
                        let b = rl.to_bytes(self.eol, self.tail_of(first));
                        self.plan.replace(first, b);
                    }
                }
                for &i in rest {
                    self.delete_line(i);
                }
            }
            None => {
                let rl = self.text_line(name, &value);
                self.append(&rl);
            }
        }
    }

    fn name_and_full_name(&mut self, f: &Form) {
        let c = self.c;
        let t = |s: &String| s.trim().to_string();
        let new = crate::model::NameParts {
            prefix: t(&f.name.prefix),
            given: t(&f.name.given),
            additional: t(&f.name.additional),
            family: t(&f.name.family),
            suffix: t(&f.name.suffix),
        };
        let units: Vec<String> = f
            .organization
            .units
            .iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect();
        let org_name = f.organization.name.trim().to_string();
        let name_changed = new != c.name;
        let org_changed = org_name != c.organization.name || units != c.organization.units;

        if name_changed || org_changed {
            let display = |n: &crate::model::NameParts, org: &str| {
                let j = join_name(n);
                if j.is_empty() { org.to_string() } else { j }
            };
            let old_display = display(&c.name, &c.organization.name);
            let new_display = display(&new, &org_name);
            match c.lines.full_name {
                Some(i) => {
                    let current = self.raw(i).map(|r| unescape_value(&r)).unwrap_or_default();
                    if current.trim() == old_display
                        && new_display != old_display
                        && !new_display.is_empty()
                    {
                        let mut rl = self.raw(i).unwrap_or_else(|| RawLine::new(None, "FN"));
                        rl.set_text(&escape(&new_display, self.version), self.version);
                        self.rewrite(i, &rl);
                    }
                }
                None if !new_display.is_empty() => {
                    let rl = self.text_line("FN", &escape(&new_display, self.version));
                    let b = self.fresh(&rl);
                    match self.version_line {
                        Some(i) => self.plan.insert_after(i, b),
                        None => self.plan.append(b),
                    }
                }
                None => {}
            }
        }
        if name_changed {
            let value = [
                &new.family,
                &new.given,
                &new.additional,
                &new.prefix,
                &new.suffix,
            ]
            .iter()
            .map(|s| escape(s, self.version))
            .collect::<Vec<_>>()
            .join(";");
            match c.lines.name {
                Some(i) => {
                    let mut rl = self.raw(i).unwrap_or_else(|| RawLine::new(None, "N"));
                    rl.set_text(&value, self.version);
                    self.rewrite(i, &rl);
                }
                None => {
                    let rl = self.text_line("N", &value);
                    let b = self.fresh(&rl);
                    match c.lines.full_name.or(self.version_line) {
                        Some(i) => self.plan.insert_after(i, b),
                        None => self.plan.append(b),
                    }
                }
            }
        }
        if org_changed {
            let value = std::iter::once(org_name.as_str())
                .chain(units.iter().map(String::as_str))
                .map(|s| escape(s, self.version))
                .collect::<Vec<_>>()
                .join(";");
            let empty = org_name.is_empty() && units.is_empty();
            match (c.lines.organization, empty) {
                (Some(i), true) => self.delete_line(i),
                (Some(i), false) => {
                    let mut rl = self.raw(i).unwrap_or_else(|| RawLine::new(None, "ORG"));
                    rl.set_text(&value, self.version);
                    self.rewrite(i, &rl);
                }
                (None, false) => {
                    let rl = self.text_line("ORG", &value);
                    self.append(&rl);
                }
                (None, true) => {}
            }
        }
    }

    fn birthday(&mut self, f: &Form) {
        if f.birthday == self.c.birthday {
            return;
        }
        let existing = self.c.lines.birthday;
        let Some(d) = f.birthday else {
            if let Some(i) = existing {
                self.delete_line(i);
            }
            return;
        };
        let enc = date_enc(&d, self.version);
        let in_place = existing.and_then(|i| {
            let rl = self.raw(i)?;
            rl.name().eq_ignore_ascii_case(b"BDAY").then_some((i, rl))
        });
        match in_place {
            Some((i, mut rl)) => {
                apply_enc(&mut rl, &enc, self.version);
                self.rewrite(i, &rl);
            }
            None => {
                if let Some(i) = existing {
                    self.delete_line(i);
                }
                let mut rl = RawLine::new(None, "BDAY");
                apply_enc(&mut rl, &enc, self.version);
                self.append(&rl);
            }
        }
    }

    fn photo(&mut self, f: &Form) {
        let lines = self.c.lines.photos.clone();
        let terminator = |cx: &Cx<'_>, i: usize| {
            let next = cx.doc.line(i + 1).unwrap_or_default();
            (!next.is_empty() && next.len() == eol_len(next)).then_some(i + 1)
        };
        match &f.photo {
            PhotoEdit::Keep => {}
            PhotoEdit::Remove => {
                for &i in &lines {
                    self.plan.delete(i);
                    if let Some(t) = terminator(self, i) {
                        self.plan.delete(t);
                    }
                }
            }
            PhotoEdit::Replace { bytes, mime } => {
                let rl = photo_line(bytes, mime, self.version);
                let mut out = rl.to_bytes(self.eol, self.eol);
                if self.version == Version::V21 {
                    out.extend_from_slice(self.eol);
                }
                match lines.split_first() {
                    Some((&first, rest)) => {
                        self.plan.replace(first, out);
                        if let Some(t) = terminator(self, first) {
                            self.plan.delete(t);
                        }
                        for &i in rest {
                            self.plan.delete(i);
                            if let Some(t) = terminator(self, i) {
                                self.plan.delete(t);
                            }
                        }
                    }
                    None => self.plan.append(out),
                }
            }
        }
    }

    // ---- repeated fields ----

    /// Sets the label of a line that is being written. For an existing line (`idx`), edits to other lines of its
    /// group go in the plan; for a new one the extra label line comes back to follow it.
    fn relabel(
        &mut self,
        idx: Option<usize>,
        rl: &mut RawLine,
        kind: ListKind,
        label: &Label,
    ) -> Option<Vec<u8>> {
        let group = rl.group().map(|g| g.to_ascii_lowercase());
        let label_line = group.as_ref().and_then(|g| {
            let grp = self.groups.get(g)?;
            grp.lines
                .iter()
                .find(|(_, n)| n == "X-ABLABEL")
                .map(|(l, _)| *l)
        });
        rl.tokens.retain(|t| !crate::document::is_android_custom(t));
        rl.filter_types(|w| !NON_LABEL_TYPES.contains(&w));
        let words = if label.custom {
            None
        } else if label.name.is_empty() {
            Some(&[][..])
        } else {
            type_words(kind, &label.name)
        };
        if let Some(words) = words {
            rl.add_types(words, self.version);
            if let Some(l) = label_line {
                self.plan.delete(l);
            }
            return None;
        }
        let text = if label.custom {
            label.name.clone()
        } else {
            apple_builtin(&label.name)
        };
        let value = escape(&text, self.version);
        if let Some(l) = label_line {
            let mut ll = self
                .raw(l)
                .unwrap_or_else(|| RawLine::new(None, "X-ABLabel"));
            ll.set_text(&value, self.version);
            self.rewrite(l, &ll);
            return None;
        }
        let g = match rl.group() {
            Some(g) => String::from_utf8_lossy(g).into_owned(),
            None => {
                let g = self.new_group();
                rl.set_group(&g);
                g
            }
        };
        let mut ll = RawLine::new(Some(&g), "X-ABLabel");
        ll.set_text(&value, self.version);
        let bytes = self.fresh(&ll);
        match idx {
            Some(i) => {
                self.plan.insert_after(i, bytes);
                None
            }
            None => Some(bytes),
        }
    }

    fn list<T: Clone + PartialEq>(
        &mut self,
        spec: &Spec<'_, T>,
        current: &[Item<T>],
        wanted: &[Item<T>],
    ) {
        let ver = self.version;
        let wanted: Vec<&Item<T>> = wanted.iter().filter(|w| !(spec.blank)(&w.value)).collect();
        let used: HashSet<usize> = wanted.iter().filter_map(|e| e.origin).collect();
        for cur in current {
            if let Some(i) = cur.origin
                && !used.contains(&i)
            {
                self.delete_line(i);
            }
        }
        for want in wanted {
            let cur = want
                .origin
                .and_then(|o| current.iter().find(|c| c.origin == Some(o)));
            let (Some(cur), Some(i)) = (cur, want.origin) else {
                self.new_entry(spec, want);
                continue;
            };
            if *cur == *want {
                continue;
            }
            let value_changed = cur.value != want.value;
            let label_changed = cur.label != want.label;
            let Some(mut rl) = self.raw(i) else {
                self.new_entry(spec, want);
                continue;
            };
            let name = String::from_utf8_lossy(rl.name()).to_ascii_uppercase();
            if !(spec.in_place)(&name, label_changed) {
                self.delete_line(i);
                self.new_entry(spec, want);
                continue;
            }
            if value_changed {
                let enc = (spec.encode)(&want.value, ver, Some(&rl));
                apply_enc(&mut rl, &enc, ver);
            }
            if label_changed {
                self.relabel(Some(i), &mut rl, spec.kind, &want.label);
            }
            if cur.preferred != want.preferred {
                set_pref(&mut rl, want.preferred, ver);
            }
            self.rewrite(i, &rl);
        }
    }

    fn new_entry<T: Clone + PartialEq>(&mut self, spec: &Spec<'_, T>, want: &Item<T>) {
        let (name, params) = (spec.new_prop)(want, self.version);
        let mut rl = RawLine::new(None, name);
        for (k, v) in params {
            rl.set_param(k, &v);
        }
        let enc = (spec.encode)(&want.value, self.version, None);
        apply_enc(&mut rl, &enc, self.version);
        let extra = self.relabel(None, &mut rl, spec.kind, &want.label);
        if want.preferred {
            set_pref(&mut rl, true, self.version);
        }
        self.append(&rl);
        if let Some(e) = extra {
            self.plan.append(e);
        }
    }

    fn run(&mut self, f: &Form) {
        let c = self.c;
        let form_current = Form::from_contact(c);
        self.name_and_full_name(f);
        self.set_simple("TITLE", c.lines.title, &c.title, &f.title);
        self.set_simple("ROLE", c.lines.role, &c.role, &f.role);

        let clean = |l: &[String]| -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            for s in l {
                let s = s.trim().to_string();
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
            out
        };
        let ver = self.version;
        let nicks = clean(&f.nicknames);
        if nicks != c.nicknames {
            let v = (!nicks.is_empty()).then(|| {
                nicks
                    .iter()
                    .map(|n| escape(n, ver))
                    .collect::<Vec<_>>()
                    .join(",")
            });
            self.set_merged("NICKNAME", &c.lines.nicknames.clone(), v);
        }
        let cats = clean(&f.categories);
        let same_cats = cats.len() == c.categories.len()
            && cats
                .iter()
                .zip(&c.categories)
                .all(|(a, b)| crate::fold(a) == crate::fold(b));
        if !same_cats {
            let v = (!cats.is_empty()).then(|| {
                cats.iter()
                    .map(|n| escape(n, ver))
                    .collect::<Vec<_>>()
                    .join(",")
            });
            self.set_merged("CATEGORIES", &c.lines.categories.clone(), v);
        }
        let notes = f.notes.replace("\r\n", "\n");
        let notes = notes.trim_end();
        if notes != c.notes.replace("\r\n", "\n").trim_end() {
            let v = (!notes.trim().is_empty()).then(|| escape(notes, ver));
            self.set_merged("NOTE", &c.lines.notes.clone(), v);
        }
        self.birthday(f);
        self.photo(f);

        self.list(&email_spec(), &form_current.emails, &f.emails);
        self.list(&phone_spec(), &form_current.phones, &f.phones);
        self.list(&address_spec(), &form_current.addresses, &f.addresses);
        self.list(&url_spec(), &form_current.urls, &f.urls);
        self.list(&date_spec(), &form_current.dates, &f.dates);
        self.list(&related_spec(), &form_current.related, &f.related);
    }
}

fn unescape_value(rl: &RawLine) -> String {
    let p = RawLine::to_bytes(rl, b"\n", b"");
    crate::document::Prop::parse(&p)
        .map(|p| p.text())
        .unwrap_or_default()
}

fn apply_enc(rl: &mut RawLine, enc: &Enc, version: Version) {
    for r in &enc.remove {
        rl.remove_param(r);
    }
    for (k, v) in &enc.set {
        rl.set_param(k, v);
    }
    rl.set_text(&enc.text, version);
}

fn set_pref(rl: &mut RawLine, on: bool, version: Version) {
    rl.filter_types(|w| w == "pref");
    rl.remove_param("PREF");
    if on {
        if version == Version::V40 {
            rl.set_param("PREF", "1");
        } else {
            rl.add_types(&["PREF"], version);
        }
    }
}

fn photo_line(bytes: &[u8], mime: &str, version: Version) -> RawLine {
    let sub = mime.rsplit('/').next().unwrap_or(mime);
    let word = sub.to_ascii_uppercase();
    let b64 = encode_b64(bytes);
    let mut rl = RawLine::new(None, "PHOTO");
    match version {
        Version::V40 => {
            rl.value = format!("data:image/{};base64,{b64}", sub.to_ascii_lowercase()).into_bytes();
        }
        Version::V30 => {
            rl.tokens.push(b"ENCODING=b".to_vec());
            rl.tokens.push(format!("TYPE={word}").into_bytes());
            rl.value = b64.into_bytes();
        }
        Version::V21 => {
            rl.tokens.push(b"ENCODING=BASE64".to_vec());
            rl.tokens.push(word.into_bytes());
            rl.value = b64.into_bytes();
        }
    }
    rl
}

fn date_enc(d: &PartialDate, version: Version) -> Enc {
    let mut e = Enc::text(String::new());
    match (d.year, version) {
        (Some(y), Version::V40) => e.text = format!("{y:04}{:02}{:02}", d.month, d.day),
        (Some(_), _) => e.text = d.to_string(),
        (None, Version::V40) => e.text = format!("--{:02}{:02}", d.month, d.day),
        (None, _) => {
            e.text = format!("1604-{:02}-{:02}", d.month, d.day);
            e.set.push(("X-APPLE-OMIT-YEAR", "1604".into()));
        }
    }
    if e.set.is_empty() {
        e.remove.push("X-APPLE-OMIT-YEAR");
    }
    e
}

fn plain(t: &str, v: Version) -> Enc {
    Enc::text(escape(t.trim(), v))
}

fn phone_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Phones,
        new_prop: &|_, _| ("TEL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "TEL",
        encode: &|v, ver, old| {
            let uri = old
                .is_some_and(|o| o.value.len() >= 4 && o.value[..4].eq_ignore_ascii_case(b"tel:"));
            if !uri {
                return plain(v, ver);
            }
            let t = v.trim().replace(' ', "-");
            Enc::text(match t.split_once("-x") {
                Some((n, ext)) => format!("tel:{n};ext={ext}"),
                None => format!("tel:{t}"),
            })
        },
    }
}

fn email_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Emails,
        new_prop: &|_, _| ("EMAIL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "EMAIL",
        encode: &|v, ver, _| plain(v, ver),
    }
}

fn url_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Urls,
        new_prop: &|_, _| ("URL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "URL",
        encode: &|v, ver, _| plain(v, ver),
    }
}

fn address_spec<'s>() -> Spec<'s, Address> {
    Spec {
        kind: ListKind::Addresses,
        new_prop: &|_, _| ("ADR", vec![]),
        blank: &|a| a.is_empty(),
        in_place: &|n, _| n == "ADR",
        encode: &|a, v, _| {
            let parts = [
                &a.po_box,
                &a.extended,
                &a.street,
                &a.locality,
                &a.region,
                &a.postal_code,
                &a.country,
            ];
            Enc::text(
                parts
                    .iter()
                    .map(|p| escape(p.trim(), v))
                    .collect::<Vec<_>>()
                    .join(";"),
            )
        },
    }
}

fn date_spec<'s>() -> Spec<'s, PartialDate> {
    Spec {
        kind: ListKind::Dates,
        new_prop: &|e, v| {
            if v == Version::V40 && e.label.name == "anniversary" && !e.label.custom {
                ("ANNIVERSARY", vec![])
            } else {
                ("X-ABDATE", vec![])
            }
        },
        blank: &|_| false,
        in_place: &|n, label_changed| match n {
            "X-ABDATE" => true,
            "ANNIVERSARY" | "X-EVOLUTION-ANNIVERSARY" => !label_changed,
            _ => false,
        },
        encode: &|d, v, _| date_enc(d, v),
    }
}

fn related_spec<'s>() -> Spec<'s, Related> {
    Spec {
        kind: ListKind::Related,
        new_prop: &|e, _| match e.value.reference {
            Some(_) => ("RELATED", vec![("VALUE", "uri".to_string())]),
            None => ("X-ABRELATEDNAMES", vec![]),
        },
        blank: &|r| r.name.trim().is_empty() && r.reference.is_none(),
        in_place: &|n, label_changed| match n {
            "X-ABRELATEDNAMES" | "RELATED" => true,
            "X-EVOLUTION-SPOUSE" | "X-EVOLUTION-MANAGER" | "X-EVOLUTION-ASSISTANT" => {
                !label_changed
            }
            _ => false,
        },
        encode: &|r, v, _| match &r.reference {
            Some(u) => Enc::text(escape(u.trim(), v)),
            None => plain(&r.name, v),
        },
    }
}
