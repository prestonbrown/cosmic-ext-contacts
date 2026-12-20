//! The state of editing that belongs to the window as a whole: the open form, the draft files and the index of
//! them, the undo history and the delete queue. The methods here work on that state alone, so they are tested
//! without a window; `edit_app` turns their answers into tasks.

use std::collections::HashMap;
use std::time::Instant;

use contacts_core::{Draft, DraftState};
use cosmic::widget;

use crate::decide::{DeleteQueue, History};
use crate::draft_io::{DraftWriter, default_dir};
use crate::edit_app::{HistoryJob, Key, MenuId, Seen, Step};
use crate::editor::{Op, Session};

pub struct EditHost {
    pub session: Option<Session>,
    pub writer: DraftWriter,
    pub dir: std::path::PathBuf,
    /// The state of every draft file that is known to exist.
    pub index: HashMap<Key, DraftState>,
    pub history: History<Step>,
    pub history_job: Option<HistoryJob>,
    pub deletes: DeleteQueue<Seen>,
    pub delete_toast: Option<widget::toaster::ToastId>,
    pub menu: Option<MenuId>,
    pub seq: u64,
    pub first_field: widget::Id,
    pub clash_first: widget::Id,
    /// Drafts that still have to be checked against their book.
    pub to_verify: Vec<Draft>,
    pub verifying: std::collections::HashSet<Key>,
    pub closing: bool,
}

impl Default for EditHost {
    fn default() -> Self {
        Self::new()
    }
}

impl EditHost {
    pub fn new() -> EditHost {
        EditHost::in_dir(default_dir())
    }

    /// A host whose drafts live in `dir`.
    pub fn in_dir(dir: std::path::PathBuf) -> EditHost {
        EditHost {
            session: None,
            writer: DraftWriter::start(dir.clone()),
            dir,
            index: HashMap::new(),
            history: History::default(),
            history_job: None,
            deletes: DeleteQueue::default(),
            delete_toast: None,
            menu: None,
            seq: 0,
            first_field: widget::Id::new("edit-first-field"),
            clash_first: widget::Id::new("edit-clash-first"),
            to_verify: Vec::new(),
            verifying: Default::default(),
            closing: false,
        }
    }

    /// Whether a save waits for its server.
    pub fn waiting(&self) -> bool {
        self.index
            .values()
            .any(|s| matches!(s, DraftState::WaitingToSync))
    }

    /// Contacts with changes that are not saved anywhere else.
    pub fn unsaved(&self) -> usize {
        self.index
            .values()
            .filter(|s| !matches!(s, DraftState::WaitingToSync))
            .count()
    }
}

impl EditHost {
    /// Opens `s`. Returns when the draft timer has to look at it, if `s` holds a change not yet written.
    pub fn open(&mut self, mut s: Session) -> Option<Instant> {
        let due = s.timer.arm();
        self.session = Some(s);
        self.menu = None;
        due
    }

    /// Applies a change of the form. Returns when the draft timer has to look at it.
    pub fn change(&mut self, op: Op, now: Instant) -> Option<Instant> {
        let s = self.session.as_mut()?;
        if s.saving || !s.clashes.is_empty() {
            return None;
        }
        s.apply(op, now);
        s.timer.arm()
    }

    /// Applies the picture chosen by job `job`, or the removal of the picture (`job` 0), unless the form is busy or
    /// was asked for another picture since.
    pub fn change_photo(
        &mut self,
        edit: contacts_core::PhotoEdit,
        preview: Option<widget::image::Handle>,
        job: u64,
        now: Instant,
    ) -> Option<Instant> {
        let s = self.session.as_mut()?;
        if job != 0 {
            if s.encoding != Some(job) {
                return None;
            }
            s.encoding = None;
            s.picture = None;
        }
        if s.saving || !s.clashes.is_empty() {
            return None;
        }
        s.apply(Op::Photo(edit), now);
        s.photo_preview = preview;
        s.timer.arm()
    }

    /// The draft timer's tick arrived: writes the draft when it is due, else says when to look again.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let s = self.session.as_mut()?;
        s.timer.fired();
        if !s.timer.due(now) {
            return s.timer.arm();
        }
        self.write_draft(None);
        None
    }

    /// Chooses the book of a new contact. Its draft moves with it, so only one remains.
    pub fn set_new_book(&mut self, book: &str, now: Instant) -> Option<Instant> {
        self.menu = None;
        let s = self.session.as_mut()?;
        let old = s.set_book(book, now)?;
        let uid = s.uid.clone();
        self.drop_draft(&(old, uid));
        self.session.as_mut()?.timer.arm()
    }

    /// Writes the open form as a draft, in `state` or as the one it has. A form equal to its card needs none. While
    /// the Mine/Theirs panel is open the draft holds the edit as it was before the merge, so reopening it merges
    /// again and asks again.
    pub fn write_draft(&mut self, state: Option<DraftState>) {
        let Some(s) = self.session.as_mut() else {
            return;
        };
        s.timer.written();
        let key = (s.book.clone(), s.uid.clone());
        if !s.changed() {
            if self.index.remove(&key).is_some() {
                self.writer.delete(&key.0, &key.1);
            }
            return;
        }
        let state = state.unwrap_or_else(|| {
            self.index
                .get(&key)
                .copied()
                .filter(|s| !matches!(s, DraftState::WaitingToSync))
                .unwrap_or(DraftState::Editing)
        });
        let edit = match (&s.premerge, s.clashes.is_empty()) {
            (Some(pre), false) => pre,
            _ => &s.edit,
        };
        self.writer.write(edit.draft(&key.0, &key.1, state));
        self.index.insert(key, state);
    }

    pub fn drop_draft(&mut self, key: &Key) {
        self.index.remove(key);
        self.writer.delete(&key.0, &key.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::MergeResult;
    use crate::editor::Text;
    use contacts_core::{Card, Drafts, NoPhotos, PhotoEdit};
    use std::time::Duration;

    const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nEND:VCARD\r\n";
    const THEIRS: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Anne;;;\r\nEND:VCARD\r\n";

    fn host() -> (EditHost, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        (EditHost::in_dir(dir.path().to_path_buf()), dir)
    }

    fn session() -> Session {
        Session::begin("b", &Card::parse(CARD), CARD, &NoPhotos)
    }

    fn given(h: &mut EditHost, text: &str) -> Option<Instant> {
        h.change(Op::Text(Text::Given, text.into()), Instant::now())
    }

    /// The draft file of a contact, as the writer thread left it.
    fn on_disk(h: &EditHost, book: &str, uid: &str) -> Option<Draft> {
        h.writer.flush(Duration::from_secs(5));
        Drafts::new(&h.dir).load(book, uid).unwrap()
    }

    fn late() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn typing_in_a_reopened_draft_reaches_the_draft_file() {
        let (mut h, _dir) = host();
        h.open(session());
        given(&mut h, "Anna");
        h.tick(late());
        let d = on_disk(&h, "b", "u1").unwrap();
        // The next run: the draft is reopened, then typed into.
        let mut h2 = EditHost::in_dir(h.dir.clone());
        let due = h2.open(Session::reopen(&d));
        assert!(due.is_some(), "a reopened draft has a tick coming");
        h2.tick(late());
        given(&mut h2, "Annabel");
        h2.tick(late());
        let d = on_disk(&h2, "b", "u1").unwrap();
        let again = Session::reopen(&d);
        assert_eq!(again.edit.form.name.given, "Annabel");
    }

    #[test]
    fn a_change_after_a_write_gets_a_new_tick() {
        let (mut h, _dir) = host();
        h.open(session());
        assert!(given(&mut h, "A").is_some());
        assert!(given(&mut h, "An").is_none(), "one tick is enough");
        assert_eq!(h.tick(late()), None);
        assert!(given(&mut h, "Ann2").is_some());
    }

    #[test]
    fn a_new_contact_has_one_draft_whatever_book_it_moves_to() {
        let (mut h, _dir) = host();
        let s = Session::create("one");
        let uid = s.uid.clone();
        h.open(s);
        h.change(Op::Text(Text::Given, "Zed".into()), Instant::now());
        h.tick(late());
        assert!(on_disk(&h, "one", &uid).is_some());
        let due = h.set_new_book("two", Instant::now());
        assert!(
            due.is_some(),
            "the draft is written again under the new book"
        );
        assert!(on_disk(&h, "one", &uid).is_none());
        assert!(!h.index.contains_key(&("one".to_string(), uid.clone())));
        h.tick(late());
        assert!(on_disk(&h, "two", &uid).is_some());
        assert_eq!(h.unsaved(), 1);
        // Typing after the choice reaches the file.
        h.change(Op::Text(Text::Family, "Quill".into()), Instant::now());
        h.tick(late());
        let d = on_disk(&h, "two", &uid).unwrap();
        assert_eq!(Session::reopen(&d).edit.form.name.family, "Quill");
    }

    #[test]
    fn an_open_clash_is_kept_as_the_edit_before_the_merge() {
        let (mut h, _dir) = host();
        h.open(session());
        given(&mut h, "Annabel");
        let s = h.session.as_mut().unwrap();
        assert_eq!(
            s.merge_with(THEIRS.to_string(), &NoPhotos),
            MergeResult::Clashes
        );
        assert!(!s.clashes.is_empty());
        h.write_draft(None);
        let d = on_disk(&h, "b", "u1").unwrap();
        // Reopened and saved against their card, the clash comes back instead of Mine winning unasked.
        let mut again = Session::reopen(&d);
        assert_eq!(again.edit.form.name.given, "Annabel");
        assert_eq!(
            again.merge_with(THEIRS.to_string(), &NoPhotos),
            MergeResult::Clashes
        );
    }

    #[test]
    fn a_picture_that_arrives_after_cancel_or_during_a_save_is_dropped() {
        let (mut h, _dir) = host();
        h.open(session());
        let edit = || PhotoEdit::Replace {
            bytes: vec![1],
            mime: "image/png".into(),
        };
        // Nobody asked for it.
        assert!(h.change_photo(edit(), None, 7, Instant::now()).is_none());
        assert!(!h.session.as_ref().unwrap().changed());
        // Asked for, then the form is saving.
        h.session.as_mut().unwrap().encoding = Some(8);
        h.session.as_mut().unwrap().saving = true;
        assert!(h.change_photo(edit(), None, 8, Instant::now()).is_none());
        assert!(!h.session.as_ref().unwrap().changed());
        // Asked for and idle: applied.
        h.session.as_mut().unwrap().saving = false;
        h.session.as_mut().unwrap().encoding = Some(9);
        assert!(h.change_photo(edit(), None, 9, Instant::now()).is_some());
        assert!(h.session.as_ref().unwrap().changed());
        // Removing needs no job.
        assert!(
            h.change_photo(PhotoEdit::Remove, None, 0, Instant::now())
                .is_none(),
            "a tick is already queued"
        );
    }
}
