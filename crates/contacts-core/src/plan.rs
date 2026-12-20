//! A set of line changes, built while a form is applied and written out in one pass. Lines that are not named
//! keep their bytes.

use std::collections::{BTreeMap, BTreeSet};

use crate::document::Document;

#[derive(Default)]
pub(crate) struct Plan {
    replace: BTreeMap<usize, Vec<u8>>,
    delete: BTreeSet<usize>,
    after: BTreeMap<usize, Vec<Vec<u8>>>,
    before_end: Vec<Vec<u8>>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.replace.is_empty()
            && self.delete.is_empty()
            && self.after.is_empty()
            && self.before_end.is_empty()
    }

    /// Swaps line `i` for these bytes, which carry their own line ending.
    pub fn replace(&mut self, i: usize, bytes: Vec<u8>) {
        self.delete.remove(&i);
        self.replace.insert(i, bytes);
    }

    pub fn delete(&mut self, i: usize) {
        self.replace.remove(&i);
        self.delete.insert(i);
    }

    pub fn is_deleted(&self, i: usize) -> bool {
        self.delete.contains(&i)
    }

    /// Puts a line right after line `i`.
    pub fn insert_after(&mut self, i: usize, bytes: Vec<u8>) {
        self.after.entry(i).or_default().push(bytes);
    }

    /// Puts a line before `END:VCARD`, after the lines added before it.
    pub fn append(&mut self, bytes: Vec<u8>) {
        self.before_end.push(bytes);
    }

    /// The document with the changes made. `end` is the index of the `END:VCARD` line, if the card has one.
    pub fn write(&self, doc: &Document, end: Option<usize>, eol: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(doc.bytes().len() + 256);
        let push = |out: &mut Vec<u8>, chunk: &[u8]| {
            if !out.is_empty() && !out.ends_with(b"\n") && !out.ends_with(b"\r") {
                out.extend_from_slice(eol);
            }
            out.extend_from_slice(chunk);
        };
        for i in 0..doc.len() {
            if Some(i) == end {
                for b in &self.before_end {
                    push(&mut out, b);
                }
            }
            if let Some(r) = self.replace.get(&i) {
                push(&mut out, r);
            } else if !self.delete.contains(&i) {
                push(&mut out, doc.line(i).unwrap_or_default());
            }
            for b in self.after.get(&i).into_iter().flatten() {
                push(&mut out, b);
            }
        }
        if end.is_none() {
            for b in &self.before_end {
                push(&mut out, b);
            }
        }
        out
    }
}
