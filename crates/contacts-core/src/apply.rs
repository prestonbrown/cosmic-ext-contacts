//! Writing a form into a card: only the properties that differ from what the card holds are touched.

use std::collections::{HashMap, HashSet};

use crate::Card;
use crate::document::{Document, eol_len};
use crate::form::{Form, Item, ListKind, PhotoEdit, apple_builtin, type_words};
use crate::model::{Contact, Label, NON_LABEL_TYPES, PartialDate, join_name};
use crate::plan::Plan;
use crate::specs::{
    Spec, address_spec, apply_enc, date_enc, date_spec, email_spec, phone_spec, photo_line,
    related_spec, set_pref, unescape_value, url_spec,
};
use crate::write::{RawLine, Version, card_eol, escape};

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
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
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

    /// The lines of every property with this name.
    fn lines_named(&self, name: &str) -> Vec<usize> {
        let mut out = Vec::new();
        self.doc.for_each_prop(|i, p| {
            if p.is(name) {
                out.push(i);
            }
        });
        out
    }

    fn delete_all(&mut self, name: &str) {
        for i in self.lines_named(name) {
            self.delete_line(i);
        }
    }

    fn set_simple(&mut self, name: &str, line: Option<usize>, old: &str, new: &str) {
        let new = new.trim();
        if new == old {
            return;
        }
        match (line, new.is_empty()) {
            // Every line of a single-value property goes, or the next one would show through.
            (Some(_), true) => self.delete_all(name),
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
        let shown = crate::model::editable_name(c);
        let name_changed = new != shown;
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
                    let stale = if name_changed {
                        current.trim() != new_display
                    } else {
                        current.trim() == old_display && new_display != old_display
                    };
                    if stale && !new_display.is_empty() {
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
                    if new == crate::model::NameParts::default() {
                        for l in self.lines_named("N") {
                            if l != i {
                                self.delete_line(l);
                            }
                        }
                    }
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
                (Some(_), true) => self.delete_all("ORG"),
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
        let chosen = f.birthday.filter(PartialDate::is_complete);
        if chosen == self.c.birthday {
            return;
        }
        let existing = self.c.lines.birthday;
        let Some(d) = chosen else {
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
                // A BDAY the form never showed (free text) is replaced: a card holds one.
                match existing {
                    Some(i) => self.delete_line(i),
                    None => self.delete_all("BDAY"),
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
        let mut label_line = group.as_ref().and_then(|g| {
            let grp = self.groups.get(g)?;
            grp.lines
                .iter()
                .find(|(_, n)| n == "X-ABLABEL")
                .map(|(l, _)| *l)
        });
        // Another property in the group shares its label: this line moves to a group of its own and the label stays.
        let shared = group.as_ref().is_some_and(|g| {
            self.groups.get(g).is_some_and(|grp| {
                grp.lines.iter().any(|(l, n)| {
                    Some(*l) != idx
                        && n != "X-ABLABEL"
                        && n != "X-ABADR"
                        && !self.plan.is_deleted(*l)
                })
            })
        });
        if shared {
            let g = self.new_group();
            rl.set_group(&g);
            label_line = None;
        }
        rl.tokens.retain(|t| !crate::document::is_android_custom(t));
        rl.filter_types(|w| !NON_LABEL_TYPES.contains(&w), self.version);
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
        let mut seen: HashSet<usize> = HashSet::new();
        for want in wanted {
            // A second entry with the same origin is a copy: it is new.
            let origin = want.origin.filter(|o| seen.insert(*o));
            let cur = origin.and_then(|o| current.iter().find(|c| c.origin == Some(o)));
            let (Some(cur), Some(i)) = (cur, origin) else {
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

    /// Writes an entry again from the lines it was read from, when it is exactly what they held.
    fn restore<T: PartialEq>(&mut self, want: &Item<T>) -> bool {
        let Some(t) = want.template.as_deref() else {
            return false;
        };
        if t.value != want.value || t.label != want.label || t.preferred != want.preferred {
            return false;
        }
        let Some(mut lines) = t
            .lines
            .iter()
            .map(|l| RawLine::parse(l))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if lines[0].group().is_some() {
            let g = self.new_group();
            for l in &mut lines {
                l.set_group(&g);
            }
        }
        for l in &lines {
            self.append(l);
        }
        true
    }

    fn new_entry<T: Clone + PartialEq>(&mut self, spec: &Spec<'_, T>, want: &Item<T>) {
        if self.restore(want) {
            return;
        }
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
        if cats != c.categories {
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
