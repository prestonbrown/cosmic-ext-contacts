//! The decisions of editing, as plain data: what a save outcome leads to, when a draft is written, what the undo
//! history holds, and how a delete waits out its toast. No widgets and no I/O; `app.rs` carries the answers out.

use std::time::{Duration, Instant};

use contacts_core::{ContactId, DraftState, Kind};
use eds::{DeleteOutcome, SaveOutcome, Status};

// ---- what a save outcome leads to

/// What happens to the draft file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftAction {
    Delete,
    Keep(DraftState),
}

/// What happens to the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormAfter {
    /// The edit is done.
    Close,
    /// The form stays (or comes back from the draft) with a banner.
    Stay,
    /// Merge the edit with the newer card, then save again.
    Merge,
}

/// What the person is told. The text is the view's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Saved,
    /// Saved after a merge with a newer version.
    Combined,
    WaitingToSync,
    /// The server refused the card. `local_copy_removed` is true for a new card.
    Refused {
        local_copy_removed: bool,
    },
    /// A newer version replaced the edit. Review opens Mine and Theirs.
    Replaced,
    /// Save as new, or Discard.
    DeletedElsewhere,
    NotSaved,
    /// The save may have gone through; Check again reads the card.
    Unconfirmed,
    /// The card is in neither place: the draft is the only copy.
    DraftOnly,
    /// The window closed first; the next start checks.
    Interrupted,
    /// Both sides changed the same field.
    Clash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Next {
    pub draft: DraftAction,
    pub form: FormAfter,
    pub notice: Notice,
    /// The save goes on the undo history.
    pub undoable: bool,
}

/// What a merge found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeResult {
    Clean,
    Clashes,
}

/// A save is merged and sent again at most this many times for newer versions that keep arriving.
pub const MAX_MERGES: u8 = 3;

fn next(draft: DraftAction, form: FormAfter, notice: Notice, undoable: bool) -> Next {
    Next {
        draft,
        form,
        notice,
        undoable,
    }
}

/// The design's two tables: what a save (or a later check of a waiting save) leads to. `combined` is true when the
/// card sent was already merged with a newer version.
pub fn after_save(outcome: &SaveOutcome, combined: bool) -> Next {
    use DraftAction::{Delete, Keep};
    use FormAfter::{Close, Merge, Stay};
    match outcome {
        SaveOutcome::Saved { .. } => next(
            Delete,
            Close,
            if combined {
                Notice::Combined
            } else {
                Notice::Saved
            },
            true,
        ),
        SaveOutcome::WaitingToSync { .. } => next(
            Keep(DraftState::WaitingToSync),
            Close,
            Notice::WaitingToSync,
            false,
        ),
        SaveOutcome::RefusedByServer {
            local_copy_removed, ..
        } => next(
            Keep(DraftState::Failed),
            Stay,
            Notice::Refused {
                local_copy_removed: *local_copy_removed,
            },
            false,
        ),
        SaveOutcome::ReplacedByNewer { .. } => {
            next(Keep(DraftState::Replaced), Stay, Notice::Replaced, false)
        }
        SaveOutcome::DeletedElsewhere => next(
            Keep(DraftState::Failed),
            Stay,
            Notice::DeletedElsewhere,
            false,
        ),
        SaveOutcome::NotSaved { .. } => {
            next(Keep(DraftState::Failed), Stay, Notice::NotSaved, false)
        }
        SaveOutcome::Changed { .. } => next(
            Keep(DraftState::Editing),
            Merge,
            if combined {
                Notice::Combined
            } else {
                Notice::Clash
            },
            false,
        ),
        SaveOutcome::Unknown { .. } => {
            next(Keep(DraftState::Saving), Stay, Notice::Unconfirmed, false)
        }
        SaveOutcome::DraftOnly { .. } => {
            next(Keep(DraftState::Failed), Stay, Notice::DraftOnly, false)
        }
        SaveOutcome::Interrupted => {
            next(Keep(DraftState::Saving), Stay, Notice::Interrupted, false)
        }
    }
}

/// What the merge of an edit with a newer card leads to: a clean merge is saved again, clashes keep the form open.
pub fn after_merge(result: MergeResult, merges_so_far: u8) -> Next {
    match result {
        MergeResult::Clean if merges_so_far < MAX_MERGES => next(
            DraftAction::Keep(DraftState::Saving),
            FormAfter::Close,
            Notice::Combined,
            false,
        ),
        MergeResult::Clean => next(
            DraftAction::Keep(DraftState::Editing),
            FormAfter::Stay,
            Notice::NotSaved,
            false,
        ),
        MergeResult::Clashes => next(
            DraftAction::Keep(DraftState::Editing),
            FormAfter::Stay,
            Notice::Clash,
            false,
        ),
    }
}

/// Whether a draft in this state is checked against the book when the app starts.
pub fn verify_at_start(state: DraftState) -> bool {
    matches!(state, DraftState::Saving | DraftState::WaitingToSync)
}

/// The state a draft is written in while the form is open.
pub fn open_state() -> DraftState {
    DraftState::Editing
}

// ---- drafts while editing

/// A draft is written this long after the last change, and never later than `DRAFT_MAX_WAIT` after the first
/// change that is not yet on disk.
pub const DRAFT_QUIET: Duration = Duration::from_millis(300);
pub const DRAFT_MAX_WAIT: Duration = Duration::from_millis(800);

#[derive(Clone, Copy, Debug, Default)]
pub struct DraftTimer {
    first: Option<Instant>,
    last: Option<Instant>,
    /// A tick that will look at the timer is on its way.
    queued: bool,
}

impl DraftTimer {
    pub fn changed(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    pub fn pending(&self) -> bool {
        self.first.is_some()
    }

    /// When the next write is due, if a change is waiting.
    pub fn due_at(&self) -> Option<Instant> {
        let (first, last) = (self.first?, self.last?);
        Some((last + DRAFT_QUIET).min(first + DRAFT_MAX_WAIT))
    }

    pub fn due(&self, now: Instant) -> bool {
        self.due_at().is_some_and(|d| now >= d)
    }

    pub fn written(&mut self) {
        *self = DraftTimer {
            queued: self.queued,
            ..DraftTimer::default()
        };
    }

    /// When a tick has to be queued for a change that waits and has no tick on its way.
    pub fn arm(&mut self) -> Option<Instant> {
        if self.queued {
            return None;
        }
        let due = self.due_at()?;
        self.queued = true;
        Some(due)
    }

    /// The queued tick arrived.
    pub fn fired(&mut self) {
        self.queued = false;
    }
}

// ---- leaving the form

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// Nothing changed: close, and no draft remains.
    Close,
    /// Something changed: ask first.
    Ask,
}

pub fn on_cancel(changed: bool) -> Leave {
    if changed { Leave::Ask } else { Leave::Close }
}

/// Whether a form can be opened on a card.
pub fn can_edit(book_writable: Option<bool>, kind: Kind) -> bool {
    book_writable == Some(true) && !matches!(kind, Kind::MailingList | Kind::AppleGroup)
}

/// The book a new contact goes to: the one chosen in settings when it is there and writable, else the book on
/// this computer, else the first writable book. `books` is `(uid, writable, status)` in display order.
pub fn default_book(books: &[(String, bool, Status)], chosen: &str) -> Option<String> {
    let usable = |uid: &str| {
        books
            .iter()
            .any(|(u, w, s)| u == uid && *w && *s != Status::Error)
    };
    if usable(chosen) {
        return Some(chosen.to_string());
    }
    if usable(LOCAL_BOOK) {
        return Some(LOCAL_BOOK.to_string());
    }
    books
        .iter()
        .find(|(_, w, s)| *w && *s != Status::Error)
        .map(|(u, _, _)| u.clone())
}

/// The book a new contact goes to: the one being listed when it takes contacts, else the default.
pub fn new_contact_book(
    books: &[(String, bool, Status)],
    listed: Option<&str>,
    chosen: &str,
) -> Option<String> {
    listed
        .and_then(|uid| default_book(books, uid).filter(|b| b == uid))
        .or_else(|| default_book(books, chosen))
}

/// The UID of the book that holds contacts on this computer.
pub const LOCAL_BOOK: &str = "system-address-book";

// ---- undo history

/// The last `HISTORY_LIMIT` saved actions, for Ctrl+Z and Ctrl+Shift+Z.
pub const HISTORY_LIMIT: usize = 20;

#[derive(Clone, Debug)]
pub struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        History {
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }
}

impl<T> History<T> {
    /// A new saved action. Redo is gone.
    pub fn record(&mut self, step: T) {
        self.redo.clear();
        self.undo.push(step);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
    }

    /// Takes the step to undo. Give it back with `restore_undo` if the revert fails, or put the step that
    /// redoes it with `done_undo`.
    pub fn take_undo(&mut self) -> Option<T> {
        self.undo.pop()
    }

    pub fn restore_undo(&mut self, step: T) {
        self.undo.push(step);
    }

    pub fn done_undo(&mut self, redo: T) {
        self.redo.push(redo);
        if self.redo.len() > HISTORY_LIMIT {
            self.redo.remove(0);
        }
    }

    pub fn take_redo(&mut self) -> Option<T> {
        self.redo.pop()
    }

    pub fn restore_redo(&mut self, step: T) {
        self.redo.push(step);
    }

    /// The undo that redoes it, kept on the undo side without clearing redo.
    pub fn done_redo(&mut self, undo: T) {
        self.undo.push(undo);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

// ---- delete with a toast

/// How long the toast, and so the wait before the real delete, lasts.
pub const DELETE_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct Pending<T> {
    pub id: ContactId,
    pub due: Instant,
    pub data: T,
}

#[derive(Clone, Debug)]
pub struct DeleteQueue<T> {
    items: Vec<Pending<T>>,
    /// Sent and not answered yet.
    sent: Vec<Pending<T>>,
}

impl<T> Default for DeleteQueue<T> {
    fn default() -> Self {
        DeleteQueue {
            items: Vec::new(),
            sent: Vec::new(),
        }
    }
}

impl<T: Clone> DeleteQueue<T> {
    pub fn start(&mut self, id: ContactId, data: T, now: Instant) {
        self.items.retain(|p| p.id != id);
        self.items.push(Pending {
            id,
            due: now + DELETE_WAIT,
            data,
        });
    }

    /// Takes the delete back. `None` when it was already sent.
    pub fn undo(&mut self, id: &ContactId) -> Option<T> {
        let i = self.items.iter().position(|p| &p.id == id)?;
        Some(self.items.remove(i).data)
    }

    /// The most recent pending delete, for the toast's Undo and Ctrl+Z.
    pub fn latest(&self) -> Option<&ContactId> {
        self.items.last().map(|p| &p.id)
    }

    pub fn hides(&self, id: &ContactId) -> bool {
        self.items.iter().any(|p| &p.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Takes every delete whose wait is over.
    pub fn take_due(&mut self, now: Instant) -> Vec<Pending<T>> {
        let (due, rest): (Vec<_>, Vec<_>) = self.items.drain(..).partition(|p| now >= p.due);
        self.items = rest;
        self.sent.extend(due.iter().cloned());
        due
    }

    /// The answer to a sent delete arrived.
    pub fn answered(&mut self, id: &ContactId) {
        self.sent.retain(|p| &p.id != id);
    }

    /// Takes every delete that has no answer yet, sent or not, for a closing window.
    pub fn take_all(&mut self) -> Vec<Pending<T>> {
        let mut all = std::mem::take(&mut self.sent);
        all.append(&mut self.items);
        all
    }
}

/// What a finished delete leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterDelete {
    /// The card is gone; nothing to say.
    Gone,
    /// The card stays and the person is told why.
    Back(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Changed,
    Offline,
    Failed,
}

pub fn after_delete(outcome: &DeleteOutcome) -> AfterDelete {
    match outcome {
        DeleteOutcome::Deleted | DeleteOutcome::AlreadyGone => AfterDelete::Gone,
        DeleteOutcome::Changed { .. } => AfterDelete::Back(Why::Changed),
        DeleteOutcome::Offline => AfterDelete::Back(Why::Offline),
        DeleteOutcome::Failed { .. } | DeleteOutcome::Interrupted => AfterDelete::Back(Why::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> String {
        "BEGIN:VCARD\r\nEND:VCARD\r\n".into()
    }

    /// Each row of the design's tables: outcome, draft, form, notice, undoable.
    #[test]
    fn every_save_outcome_has_its_row() {
        use DraftAction::{Delete, Keep};
        use FormAfter::{Close, Merge, Stay};
        let rows: Vec<(SaveOutcome, DraftAction, FormAfter, Notice, bool)> = vec![
            (
                SaveOutcome::Saved { card: card() },
                Delete,
                Close,
                Notice::Saved,
                true,
            ),
            (
                SaveOutcome::WaitingToSync { card: card() },
                Keep(DraftState::WaitingToSync),
                Close,
                Notice::WaitingToSync,
                false,
            ),
            (
                SaveOutcome::RefusedByServer {
                    card: card(),
                    local_copy_removed: true,
                },
                Keep(DraftState::Failed),
                Stay,
                Notice::Refused {
                    local_copy_removed: true,
                },
                false,
            ),
            (
                SaveOutcome::ReplacedByNewer { newer: card() },
                Keep(DraftState::Replaced),
                Stay,
                Notice::Replaced,
                false,
            ),
            (
                SaveOutcome::DeletedElsewhere,
                Keep(DraftState::Failed),
                Stay,
                Notice::DeletedElsewhere,
                false,
            ),
            (
                SaveOutcome::NotSaved { reason: "x".into() },
                Keep(DraftState::Failed),
                Stay,
                Notice::NotSaved,
                false,
            ),
            (
                SaveOutcome::Changed { newer: card() },
                Keep(DraftState::Editing),
                Merge,
                Notice::Clash,
                false,
            ),
            (
                SaveOutcome::Unknown { reason: "x".into() },
                Keep(DraftState::Saving),
                Stay,
                Notice::Unconfirmed,
                false,
            ),
            (
                SaveOutcome::DraftOnly { reason: "x".into() },
                Keep(DraftState::Failed),
                Stay,
                Notice::DraftOnly,
                false,
            ),
            (
                SaveOutcome::Interrupted,
                Keep(DraftState::Saving),
                Stay,
                Notice::Interrupted,
                false,
            ),
        ];
        for (outcome, draft, form, notice, undoable) in rows {
            let n = after_save(&outcome, false);
            assert_eq!(
                n,
                Next {
                    draft,
                    form,
                    notice,
                    undoable
                },
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn only_saved_deletes_the_draft() {
        let outcomes = [
            SaveOutcome::WaitingToSync { card: card() },
            SaveOutcome::DeletedElsewhere,
            SaveOutcome::Interrupted,
            SaveOutcome::Unknown { reason: "x".into() },
            SaveOutcome::ReplacedByNewer { newer: card() },
        ];
        for o in outcomes {
            assert_ne!(after_save(&o, false).draft, DraftAction::Delete, "{o:?}");
        }
        assert_eq!(
            after_save(&SaveOutcome::Saved { card: card() }, true).draft,
            DraftAction::Delete
        );
    }

    #[test]
    fn a_merged_save_says_combined() {
        let n = after_save(&SaveOutcome::Saved { card: card() }, true);
        assert_eq!(n.notice, Notice::Combined);
        assert!(n.undoable);
    }

    #[test]
    fn a_clean_merge_is_sent_again_until_the_limit() {
        assert_eq!(after_merge(MergeResult::Clean, 0).notice, Notice::Combined);
        assert_eq!(after_merge(MergeResult::Clean, 0).form, FormAfter::Close);
        let stuck = after_merge(MergeResult::Clean, MAX_MERGES);
        assert_eq!(stuck.form, FormAfter::Stay);
        assert_eq!(stuck.notice, Notice::NotSaved);
        let clash = after_merge(MergeResult::Clashes, 0);
        assert_eq!((clash.form, clash.notice), (FormAfter::Stay, Notice::Clash));
        assert_eq!(clash.draft, DraftAction::Keep(DraftState::Editing));
    }

    #[test]
    fn saving_and_waiting_drafts_are_checked_at_start() {
        assert!(verify_at_start(DraftState::Saving));
        assert!(verify_at_start(DraftState::WaitingToSync));
        assert!(!verify_at_start(DraftState::Editing));
        assert!(!verify_at_start(DraftState::Failed));
        assert!(!verify_at_start(DraftState::Replaced));
    }

    #[test]
    fn a_draft_is_due_after_a_quiet_moment_and_never_later_than_the_cap() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut t = DraftTimer::default();
        assert!(!t.pending());
        assert!(!t.due(t0 + ms(5000)));
        t.changed(t0);
        assert!(!t.due(t0 + ms(299)));
        assert!(t.due(t0 + ms(300)));
        // Steady typing every 100 ms keeps pushing the quiet point; the cap stops it at 800 ms.
        let mut t = DraftTimer::default();
        for i in 0..8 {
            t.changed(t0 + ms(i * 100));
        }
        assert_eq!(t.due_at(), Some(t0 + ms(800)));
        assert!(!t.due(t0 + ms(799)));
        assert!(t.due(t0 + ms(800)));
        t.written();
        assert!(!t.pending());
        assert!(t.due_at().is_none());
    }

    #[test]
    fn leaving_asks_only_when_something_changed() {
        assert_eq!(on_cancel(false), Leave::Close);
        assert_eq!(on_cancel(true), Leave::Ask);
    }

    #[test]
    fn edit_is_offered_on_writable_people_and_companies_only() {
        assert!(can_edit(Some(true), Kind::Person));
        assert!(can_edit(Some(true), Kind::Company));
        assert!(!can_edit(Some(false), Kind::Person));
        assert!(!can_edit(None, Kind::Person));
        assert!(!can_edit(Some(true), Kind::MailingList));
        assert!(!can_edit(Some(true), Kind::AppleGroup));
    }

    fn book(uid: &str, writable: bool) -> (String, bool, Status) {
        (uid.to_string(), writable, Status::Ready)
    }

    #[test]
    fn the_default_book_falls_back_in_order() {
        let books = [
            book("dav", true),
            book("system-address-book", true),
            book("ro", false),
        ];
        assert_eq!(default_book(&books, "dav").as_deref(), Some("dav"));
        assert_eq!(
            default_book(&books, "ro").as_deref(),
            Some("system-address-book")
        );
        assert_eq!(
            default_book(&books, "").as_deref(),
            Some("system-address-book")
        );
        let no_local = [book("ro", false), book("dav", true)];
        assert_eq!(default_book(&no_local, "gone").as_deref(), Some("dav"));
        assert_eq!(default_book(&[book("ro", false)], ""), None);
        let broken = [("dav".to_string(), true, Status::Error)];
        assert_eq!(default_book(&broken, "dav"), None);
    }

    #[test]
    fn a_new_contact_goes_to_the_listed_book_or_the_chosen_default() {
        let books = [
            (LOCAL_BOOK.to_string(), true, Status::Ready),
            ("dav".to_string(), true, Status::Ready),
            ("team".to_string(), true, Status::Ready),
            ("ro".to_string(), false, Status::Ready),
        ];
        let to = |listed| new_contact_book(&books, listed, "dav");
        assert_eq!(to(Some("team")).as_deref(), Some("team"));
        assert_eq!(to(Some("ro")).as_deref(), Some("dav"), "a read-only book");
        assert_eq!(to(None).as_deref(), Some("dav"));
    }

    #[test]
    fn history_keeps_twenty_and_a_new_action_clears_redo() {
        let mut h = History::default();
        for i in 0..25 {
            h.record(i);
        }
        let mut seen = Vec::new();
        while let Some(x) = h.take_undo() {
            seen.push(x);
        }
        assert_eq!(seen.len(), 20);
        assert_eq!(seen[0], 24);
        assert_eq!(seen[19], 5);
        h.record(1);
        let s = h.take_undo().unwrap();
        h.done_undo(s + 100);
        assert!(h.can_redo());
        h.record(2);
        assert!(!h.can_redo());
    }

    #[test]
    fn undo_then_redo_moves_a_step_between_sides() {
        let mut h = History::default();
        h.record("a");
        h.record("b");
        let u = h.take_undo().unwrap();
        assert_eq!(u, "b");
        h.done_undo("redo-b");
        assert!(h.can_undo() && h.can_redo());
        let r = h.take_redo().unwrap();
        assert_eq!(r, "redo-b");
        h.done_redo("undo-b");
        assert!(!h.can_redo());
        assert_eq!(h.take_undo(), Some("undo-b"));
        assert_eq!(h.take_undo(), Some("a"));
        // A failed revert puts the step back where it was.
        h.restore_undo("a");
        assert_eq!(h.take_undo(), Some("a"));
    }

    fn id(uid: &str) -> ContactId {
        ContactId::new("b", uid)
    }

    #[test]
    fn a_delete_waits_ten_seconds_and_undo_cancels_it() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut q = DeleteQueue::default();
        q.start(id("1"), "one", t0);
        q.start(id("2"), "two", t0 + s(4));
        assert!(q.hides(&id("1")) && q.hides(&id("2")));
        assert_eq!(q.latest(), Some(&id("2")));
        assert!(q.take_due(t0 + s(9)).is_empty());
        let due = q.take_due(t0 + s(10));
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].data, "one");
        assert!(!q.hides(&id("1")));
        assert_eq!(q.undo(&id("2")), Some("two"));
        assert_eq!(q.undo(&id("2")), None, "the second undo finds nothing");
        assert!(q.is_empty());
    }

    #[test]
    fn closing_sends_every_pending_delete() {
        let t0 = Instant::now();
        let mut q = DeleteQueue::default();
        q.start(id("1"), (), t0);
        q.start(id("2"), (), t0);
        assert_eq!(q.take_all().len(), 2);
        assert!(q.is_empty());
    }

    #[test]
    fn closing_takes_a_sent_delete_until_its_answer_arrives() {
        let t0 = Instant::now();
        let mut q = DeleteQueue::default();
        q.start(id("1"), (), t0);
        q.start(id("2"), (), t0);
        q.start(id("3"), (), t0 + Duration::from_secs(5));
        assert_eq!(q.take_due(t0 + Duration::from_secs(10)).len(), 2);
        q.answered(&id("1"));
        let ids: Vec<_> = q.take_all().into_iter().map(|p| p.id).collect();
        assert_eq!(ids, [id("2"), id("3")]);
        assert!(q.take_all().is_empty());
    }

    #[test]
    fn a_refused_delete_brings_the_card_back_with_its_reason() {
        let back = |o| after_delete(&o);
        assert_eq!(back(DeleteOutcome::Deleted), AfterDelete::Gone);
        assert_eq!(back(DeleteOutcome::AlreadyGone), AfterDelete::Gone);
        assert_eq!(
            back(DeleteOutcome::Changed { newer: card() }),
            AfterDelete::Back(Why::Changed)
        );
        assert_eq!(
            back(DeleteOutcome::Offline),
            AfterDelete::Back(Why::Offline)
        );
        assert_eq!(
            back(DeleteOutcome::Failed { reason: "x".into() }),
            AfterDelete::Back(Why::Failed)
        );
        assert_eq!(
            back(DeleteOutcome::Interrupted),
            AfterDelete::Back(Why::Failed)
        );
    }

    #[test]
    fn a_waiting_change_gets_exactly_one_tick_until_it_arrives() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut t = DraftTimer::default();
        assert_eq!(t.arm(), None, "nothing waits");
        t.changed(t0);
        assert_eq!(t.arm(), Some(t0 + ms(300)));
        assert_eq!(t.arm(), None, "a tick is on its way");
        t.changed(t0 + ms(100));
        assert_eq!(t.arm(), None);
        t.written();
        assert_eq!(
            t.arm(),
            None,
            "the tick on its way still counts after a write"
        );
        t.fired();
        t.changed(t0 + ms(5000));
        assert_eq!(t.arm(), Some(t0 + ms(5300)));
    }
}
