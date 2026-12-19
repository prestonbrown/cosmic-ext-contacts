//! What has been sent to the caller for one book, so that a view that starts over (after EDS restarted
//! or a book was reopened) sends only what differs.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::vcard::card_uid;

#[derive(Debug, Default)]
pub(crate) struct Mirror {
    /// UID to a hash of the card text last sent.
    cards: HashMap<String, u64>,
    /// While a view is loading: the UIDs it has delivered so far.
    seen: Option<HashSet<String>>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Delta {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    /// Cards without a UID, which cannot be tracked and are dropped.
    pub skipped: usize,
}

/// EDS sends each card followed by its UID as a separate string in the same list; only the card
/// texts are cards.
pub(crate) fn is_card(item: &str) -> bool {
    item.get(..11)
        .is_some_and(|s| s.eq_ignore_ascii_case("BEGIN:VCARD"))
}

fn digest(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

impl Mirror {
    pub(crate) fn len(&self) -> usize {
        self.cards.len()
    }

    /// A view starts delivering its initial cards.
    pub(crate) fn begin_load(&mut self) {
        self.seen = Some(HashSet::new());
    }

    pub(crate) fn loading(&self) -> bool {
        self.seen.is_some()
    }

    /// Cards the view added or modified: new UIDs are added, known UIDs with other text are changed,
    /// identical cards are dropped.
    pub(crate) fn upsert(&mut self, items: Vec<String>) -> Delta {
        let mut delta = Delta::default();
        for card in items.into_iter().filter(|i| is_card(i)) {
            let Some(uid) = card_uid(&card) else {
                delta.skipped += 1;
                continue;
            };
            let hash = digest(&card);
            if let Some(seen) = &mut self.seen {
                seen.insert(uid.clone());
            }
            match self.cards.insert(uid, hash) {
                None => delta.added.push(card),
                Some(old) if old != hash => delta.changed.push(card),
                Some(_) => {}
            }
        }
        delta
    }

    /// UIDs the view removed; only those that were sent.
    pub(crate) fn remove(&mut self, uids: Vec<String>) -> Vec<String> {
        if let Some(seen) = &mut self.seen {
            for u in &uids {
                seen.remove(u);
            }
        }
        uids.into_iter()
            .filter(|u| self.cards.remove(u).is_some())
            .collect()
    }

    /// The initial load is complete: whatever was sent earlier and did not come back is gone.
    pub(crate) fn finish_load(&mut self) -> Vec<String> {
        let Some(seen) = self.seen.take() else {
            return Vec::new();
        };
        let mut stale: Vec<String> = self
            .cards
            .keys()
            .filter(|u| !seen.contains(*u))
            .cloned()
            .collect();
        stale.sort();
        for u in &stale {
            self.cards.remove(u);
        }
        stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uid: &str, name: &str) -> String {
        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEND:VCARD\r\n")
    }

    #[test]
    fn new_cards_are_added_and_edited_ones_changed() {
        let mut m = Mirror::default();
        let d = m.upsert(vec![card("a", "Ana"), card("b", "Ben")]);
        assert_eq!(d.added.len(), 2);
        assert!(d.changed.is_empty());
        let d = m.upsert(vec![card("a", "Ana Z")]);
        assert_eq!(d.changed, vec![card("a", "Ana Z")]);
        assert!(d.added.is_empty());
    }

    #[test]
    fn a_repeated_card_is_not_sent_again() {
        let mut m = Mirror::default();
        m.upsert(vec![card("a", "Ana")]);
        let d = m.upsert(vec![card("a", "Ana")]);
        assert_eq!(d, Delta::default());
    }

    #[test]
    fn only_cards_that_were_sent_can_be_removed() {
        let mut m = Mirror::default();
        m.upsert(vec![card("a", "Ana")]);
        assert_eq!(
            m.remove(vec!["a".into(), "zzz".into()]),
            vec!["a".to_string()]
        );
        assert_eq!(m.len(), 0);
        assert!(m.remove(vec!["a".into()]).is_empty());
    }

    #[test]
    fn a_reload_removes_cards_that_did_not_return() {
        let mut m = Mirror::default();
        m.begin_load();
        m.upsert(vec![card("a", "Ana"), card("b", "Ben"), card("c", "Cy")]);
        assert!(m.finish_load().is_empty());
        // The service restarted: the new view delivers a, an edited c, and a new d.
        m.begin_load();
        let d = m.upsert(vec![card("a", "Ana"), card("c", "Cy 2"), card("d", "Di")]);
        assert_eq!(d.added, vec![card("d", "Di")]);
        assert_eq!(d.changed, vec![card("c", "Cy 2")]);
        assert_eq!(m.finish_load(), vec!["b".to_string()]);
        assert_eq!(m.len(), 3);
        assert!(!m.loading());
    }

    #[test]
    fn a_card_removed_during_a_load_is_not_resent_as_stale() {
        let mut m = Mirror::default();
        m.begin_load();
        m.upsert(vec![card("a", "Ana")]);
        assert_eq!(m.remove(vec!["a".into()]), vec!["a".to_string()]);
        assert!(m.finish_load().is_empty());
    }

    #[test]
    fn finishing_twice_does_nothing_the_second_time() {
        let mut m = Mirror::default();
        m.begin_load();
        m.upsert(vec![card("a", "Ana")]);
        m.finish_load();
        m.upsert(vec![card("b", "Ben")]);
        assert!(m.finish_load().is_empty());
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn the_uid_strings_between_cards_are_not_cards() {
        let mut m = Mirror::default();
        let d = m.upsert(vec![
            card("a", "Ana"),
            "a".into(),
            card("b", "Ben"),
            "b".into(),
        ]);
        assert_eq!(d.added, vec![card("a", "Ana"), card("b", "Ben")]);
        assert_eq!(d.skipped, 0);
    }

    #[test]
    fn cards_without_a_uid_are_counted_and_dropped() {
        let mut m = Mirror::default();
        let d = m.upsert(vec![
            "BEGIN:VCARD\r\nFN:X\r\nEND:VCARD\r\n".into(),
            card("a", "Ana"),
        ]);
        assert_eq!(d.skipped, 1);
        assert_eq!(d.added.len(), 1);
    }
}
