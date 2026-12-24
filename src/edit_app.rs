//! Opening, changing, saving and closing an edit: the glue between the form (`editor`), the decisions (`decide`),
//! the draft files (`draft_io`) and EDS.

use std::sync::Arc;
use std::time::{Duration, Instant};

use contacts_core::{Card, ContactId, Draft, DraftState, Drafts, Edit, Field, repair};
use cosmic::app::Task;
use cosmic::widget;
use cosmic::widget::toaster::Toast;
use eds::SaveOutcome;

use crate::app::{App, Message};
use crate::decide::{
    self, DELETE_WAIT, DraftAction, FormAfter, Notice, after_merge, after_save, can_edit,
    default_book,
};
use crate::draft_io::Fault;
pub use crate::edit_host::EditHost;
use crate::editor::{Op, Session};
use crate::fl;
use crate::layout::{Pane, Zone};
use crate::photos::MAX_FILE;

pub type Key = (String, String);

pub fn key_of(id: &ContactId) -> Key {
    (id.book.clone(), id.uid.clone())
}

/// A pick-from-a-list control of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuId {
    Add,
    Label(contacts_core::ListKind, usize),
    Month(crate::editor::DateOf),
    Day(crate::editor::DateOf),
    Book,
    /// The address book of the import dialog.
    ImportBook,
}

#[derive(Clone, Debug)]
pub enum EditMsg {
    Op(Op),
    Begin,
    New,
    Done,
    Cancel,
    /// The Discard button of a form whose card is gone.
    Discard,
    /// Undo on the toast of a closed form, with the number it was set aside under.
    TakeBack(cosmic::widget::toaster::ToastId, u64),
    /// Opens the list of a control, or closes the open one.
    Menu(Option<MenuId>),
    NewBook(String),
    Review,
    SaveAsNew,
    TryAgain,
    CheckAgain,
    CopyElsewhere,
    Clash(Field, bool),
    FocusFirst,
    FocusClash(widget::Id),
    /// The Enter key reached no widget: open the shown card for editing.
    EnterOnCard,
    Saved(u64, SaveOutcome),
    Verified(Key, SaveOutcome),
    /// Time to check the saves that wait for their server again.
    VerifyTick,
    DraftTick,
    DraftsListed(Vec<Draft>),
    /// The sidebar entry, or a card's banner for one draft.
    Reopen(Option<Key>),
    DiscardDraft(Key),
    Delete,
    UndoDelete,
    DeleteTick,
    DeleteDone(ContactId, eds::DeleteOutcome),
    Undo,
    Redo,
    HistoryDone(u64, SaveOutcome),
    HistoryDeleted(u64, eds::DeleteOutcome),
    Picture(crate::picture::Msg),
    /// The window was closed or the menu asked to quit.
    CloseWindow,
    /// The edit's card, the name of the book it was copied to, and how the copy went.
    CopyDone((String, String), String, SaveOutcome),
}

/// What Ctrl+Z can take back.
#[allow(clippy::large_enum_variant)]
pub enum Step {
    Edit {
        key: Key,
        name: String,
        undo: contacts_core::Undo,
    },
    /// A contact made here: undo deletes it, redo makes it again from this text.
    Created {
        key: Key,
        name: String,
        text: String,
    },
}

pub struct HistoryJob {
    pub seq: u64,
    pub redo: bool,
    pub step: Step,
    /// The edit that was sent, for building the reverse step.
    pub edit: Option<Edit>,
}

/// A contact whose delete waits out its toast: the card as the person saw it.
#[derive(Clone, Debug)]
pub struct Seen {
    pub text: String,
    pub name: String,
}

pub fn read_link(l: &str) -> Option<Vec<u8>> {
    eds::read_photo(l, MAX_FILE).ok()
}

fn text_of(card: &Card) -> String {
    String::from_utf8_lossy(card.bytes()).into_owned()
}

/// The text to create a card from: pictures stored as links to local files are inlined, because EDS deletes
/// those files with the card they belong to, and refuses a create whose link points at a file that is gone.
pub(crate) fn creatable_text(card: &Card, uid: Option<&str>) -> String {
    String::from_utf8_lossy(&crate::share::card_text_as(card, &read_link, uid)).into_owned()
}

/// The matcher EDS asks "is every change of mine in the stored card?" with.
pub fn matcher_for(edit: Edit) -> eds::Matcher {
    Arc::new(move |_intended, stored| edit.missing(&Card::parse(stored), &read_link).is_empty())
}

pub fn await_save(
    rx: eds::Receiver<SaveOutcome>,
    wrap: impl FnOnce(SaveOutcome) -> Message + Send + 'static,
) -> Task<Message> {
    cosmic::task::future(async move { wrap(rx.recv().await.unwrap_or(SaveOutcome::Interrupted)) })
}

impl App {
    pub fn clash_id(&self) -> widget::Id {
        self.ed.clash_first.clone()
    }

    pub fn first_field_id(&self) -> widget::Id {
        self.ed.first_field.clone()
    }

    pub fn book_name(&self, uid: &str) -> String {
        self.state
            .book(uid)
            .map(|b| b.book.name.clone())
            .unwrap_or_default()
    }

    /// Names and UIDs of the books a contact can be saved in.
    pub fn writable_books(&self) -> (Vec<String>, Vec<String>) {
        self.state
            .books()
            .into_iter()
            .filter(|b| b.book.writable && b.book.status != eds::Status::Error)
            .map(|b| (b.book.name.clone(), b.book.uid.clone()))
            .unzip()
    }

    pub fn draft_state(&self, id: &ContactId) -> Option<DraftState> {
        self.ed.index.get(&key_of(id)).copied()
    }

    pub fn toast(&mut self, text: String, secs: u64) -> Task<Message> {
        self.toasts
            .push(Toast::new(text).duration(Duration::from_secs(secs)))
            .map(cosmic::Action::App)
    }

    fn focus_first(&self) -> Task<Message> {
        Task::future(async {
            tokio::time::sleep(Duration::from_millis(60)).await;
            cosmic::Action::App(Message::Edit(EditMsg::FocusFirst))
        })
    }

    fn open(&mut self, s: Session) -> Task<Message> {
        let due = self.ed.open(s);
        self.state.pane = Pane::Card;
        self.state.zone = Zone::Card;
        Task::batch([self.focus_first(), self.tick_task(due)])
    }

    /// Called before the selection moves. A form that is saving stops it, and `None` says so; any other form closes
    /// and keeps its changes as a draft, which the task's toast says.
    pub(crate) fn leave_edit(&mut self) -> Option<Task<Message>> {
        match self.ed.session.as_ref() {
            None => Some(Task::none()),
            Some(s) if s.saving => None,
            Some(_) => Some(self.set_aside(true)),
        }
    }

    /// Closes the form and, when it held changes, offers Undo.
    fn set_aside(&mut self, keep: bool) -> Task<Message> {
        match self.ed.set_aside(keep, Instant::now(), DELETE_WAIT) {
            Some(n) if keep => self.undo_toast(fl!("toast-draft-kept"), n),
            Some(n) => self.undo_toast(fl!("toast-discarded"), n),
            None => Task::none(),
        }
    }

    fn undo_toast(&mut self, text: String, n: u64) -> Task<Message> {
        self.toasts
            .push(
                Toast::new(text)
                    .action(fl!("edit-undo"), move |id| {
                        Message::Edit(EditMsg::TakeBack(id, n))
                    })
                    .duration(DELETE_WAIT),
            )
            .map(cosmic::Action::App)
    }

    /// Reopens a form that was closed with changes: `n` from its toast, `None` for Ctrl+Z.
    pub(crate) fn take_back(&mut self, n: Option<u64>) -> Option<Task<Message>> {
        if self.ed.session.as_ref().is_some_and(|s| s.saving) {
            return None;
        }
        let (s, state) = self.ed.take_back(n, Instant::now())?;
        let left = self.leave_edit()?;
        let id = ContactId::new(&s.book, &s.uid);
        if self.state.directory().get(&id).is_some() {
            self.state.select(id, true);
            self.after_selection();
        }
        let opened = self.open(s);
        self.write_draft(state.filter(|s| !matches!(s, DraftState::WaitingToSync)));
        Some(Task::batch([left, opened]))
    }

    /// Counts for the end-to-end script's state line.
    pub fn edit_summary(&self) -> String {
        let form = match &self.ed.session {
            None => "none",
            Some(s) if s.saving => "saving",
            Some(s) if !s.clashes.is_empty() => "clash",
            Some(_) => "open",
        };
        let notice = match self.ed.session.as_ref().and_then(|s| s.notice.as_ref()) {
            None => "none",
            Some(Notice::Saved) => "saved",
            Some(Notice::Combined) => "combined",
            Some(Notice::WaitingToSync) => "waiting",
            Some(Notice::Refused { .. }) => "refused",
            Some(Notice::Replaced) => "replaced",
            Some(Notice::DeletedElsewhere) => "deleted",
            Some(Notice::NotSaved) => "not-saved",
            Some(Notice::Unconfirmed) => "unconfirmed",
            Some(Notice::DraftOnly) => "draft-only",
            Some(Notice::Interrupted) => "interrupted",
            Some(Notice::Clash) => "clash",
        };
        format!(
            "edit={form} notice={notice} drafts={} pending_deletes={}",
            self.ed.index.len(),
            if self.ed.deletes.is_empty() { 0 } else { 1 }
        )
    }

    // ---- opening

    pub(crate) fn begin_edit(&mut self) -> Task<Message> {
        if self.ed.session.is_some() {
            return Task::none();
        }
        let Some(e) = self.state.selected_entry() else {
            return Task::none();
        };
        let id = e.id().clone();
        let writable = self.state.book(&id.book).map(|b| b.book.writable);
        if !can_edit(writable, e.contact().kind) {
            return Task::none();
        }
        let key = key_of(&id);
        if self.ed.index.contains_key(&key)
            && let Ok(Some(d)) = Drafts::new(&self.ed.dir).load(&key.0, &key.1)
        {
            return self.open(Session::reopen(&d));
        }
        let text = text_of(e.card());
        let s = Session::begin(&id.book, e.card(), &text, &read_link);
        self.open(s)
    }

    fn new_contact(&mut self) -> Task<Message> {
        if self.ed.session.is_some() {
            return Task::none();
        }
        let books: Vec<_> = self
            .state
            .books()
            .iter()
            .map(|b| (b.book.uid.clone(), b.book.writable, b.book.status))
            .collect();
        // While one book is listed, the new contact goes into it.
        let listed = match &self.state.nav {
            crate::state::Nav::Book(uid) => Some(uid.as_str()),
            _ => None,
        };
        let chosen = &self.state.config.default_book;
        let Some(book) = decide::new_contact_book(&books, listed, chosen) else {
            return self.toast(fl!("edit-no-book"), 4);
        };
        self.open(Session::create(&book))
    }

    fn reopen(&mut self, k: Option<Key>) -> Task<Message> {
        if self.ed.session.is_some() {
            return Task::none();
        }
        let mut keys: Vec<&Key> = self
            .ed
            .index
            .iter()
            .filter(|(_, s)| !matches!(s, DraftState::WaitingToSync))
            .map(|(k, _)| k)
            .collect();
        keys.sort();
        let Some(key) = k.or_else(|| keys.first().map(|k| (*k).clone())) else {
            return Task::none();
        };
        if self.state.book(&key.0).is_none() {
            return self.toast(fl!("edit-draft-book-missing"), 4);
        }
        match Drafts::new(&self.ed.dir).load(&key.0, &key.1) {
            Ok(Some(d)) => {
                let id = ContactId::new(&key.0, &key.1);
                let mut s = Session::reopen(&d);
                if d.state == DraftState::Replaced
                    && let Some(e) = self.state.directory().get(&id)
                {
                    let newer = text_of(e.card());
                    s.newer_text = Some(newer);
                    s.notice = Some(Notice::Replaced);
                }
                if self.state.directory().get(&id).is_some() {
                    let y = self.state.select(id, true);
                    let _ = y;
                }
                self.open(s)
            }
            _ => {
                self.ed.index.remove(&key);
                self.toast(fl!("edit-draft-unreadable"), 4)
            }
        }
    }

    // ---- changes and drafts

    fn change(&mut self, op: Op) -> Task<Message> {
        let due = self.ed.change(op, Instant::now());
        self.tick_task(due)
    }

    /// A tick for the draft timer, due at `due`.
    pub(crate) fn tick_task(&self, due: Option<Instant>) -> Task<Message> {
        let Some(due) = due else {
            return Task::none();
        };
        let wait = due.saturating_duration_since(Instant::now());
        Task::future(async move {
            tokio::time::sleep(wait).await;
            cosmic::Action::App(Message::Edit(EditMsg::DraftTick))
        })
    }

    fn draft_tick(&mut self) -> Task<Message> {
        let due = self.ed.tick(Instant::now());
        self.tick_task(due)
    }

    /// Writes the open form as a draft, in `state` or as the one it has.
    pub fn write_draft(&mut self, state: Option<DraftState>) {
        self.ed.write_draft(state);
    }

    fn drop_draft(&mut self, key: &Key) {
        self.ed.drop_draft(key);
    }

    // ---- leaving

    fn cancel(&mut self) -> Task<Message> {
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        if s.saving {
            return Task::none();
        }
        self.set_aside(false)
    }

    /// Closes the form. `forget` removes its draft: the person discarded it or never changed anything.
    fn close_session(&mut self, forget: bool) -> Task<Message> {
        if let Some(s) = self.ed.session.take() {
            let key = (s.book, s.uid);
            if forget {
                self.drop_draft(&key);
            }
        }
        self.ed.menu = None;
        Task::none()
    }

    // ---- saving

    fn done(&mut self) -> Task<Message> {
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        if s.saving || s.problem() {
            return Task::none();
        }
        if !s.changed() {
            return self.close_session(true);
        }
        if !s.clashes.is_empty() {
            self.resolve_clashes();
        }
        self.send_save()
    }

    fn send_save(&mut self) -> Task<Message> {
        self.write_draft(Some(DraftState::Saving));
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        self.ed.seq += 1;
        let seq = self.ed.seq;
        s.job = seq;
        s.saving = true;
        s.notice = None;
        let edit = s.edit.clone();
        let card = repair(&edit.card());
        let original = (!s.is_new && !s.force_new).then(|| s.original_text.clone());
        let edited = if original.is_some() {
            text_of(&card)
        } else {
            creatable_text(&card, None)
        };
        let save = eds::Save {
            book: s.book.clone(),
            original,
            edited,
            matcher: matcher_for(edit),
        };
        let rx = self.eds.save(save);
        await_save(rx, move |o| Message::Edit(EditMsg::Saved(seq, o)))
    }

    fn resolve_clashes(&mut self) {
        let Some(s) = self.ed.session.as_mut() else {
            return;
        };
        let (Some(pre), Some(newer)) = (s.premerge.clone(), s.newer.clone()) else {
            s.clashes.clear();
            return;
        };
        let merged = pre.merge_choosing(&newer, &read_link, &s.theirs);
        s.rebase(&newer, merged.form, &read_link);
        s.clashes.clear();
        s.theirs.clear();
        s.combined = true;
    }

    fn on_saved(&mut self, seq: u64, outcome: SaveOutcome) -> Task<Message> {
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        if s.job != seq {
            return Task::none();
        }
        s.saving = false;
        let key = (s.book.clone(), s.uid.clone());
        let combined = s.combined;
        let next = after_save(&outcome, combined);
        eprintln!(
            "{} edit: save outcome {}",
            crate::clock(),
            outcome_name(&outcome)
        );
        if let SaveOutcome::Changed { newer } = &outcome {
            return self.merge_newer(newer.clone(), true);
        }
        match next.draft {
            DraftAction::Delete => self.drop_draft(&key),
            DraftAction::Keep(st) => self.write_draft(Some(st)),
        }
        let s = self.ed.session.as_mut().expect("session");
        match &outcome {
            SaveOutcome::NotSaved { reason }
            | SaveOutcome::Unknown { reason }
            | SaveOutcome::DraftOnly { reason } => s.reason = reason.clone(),
            SaveOutcome::ReplacedByNewer { newer } => s.newer_text = Some(newer.clone()),
            _ => {}
        }
        match next.form {
            FormAfter::Close => self.finish_saved(&outcome, next),
            _ => {
                let s = self.ed.session.as_mut().expect("session");
                s.notice = Some(next.notice);
                Task::none()
            }
        }
    }

    /// The edit is done: the form closes, the history keeps the step, and a toast says what happened.
    fn finish_saved(&mut self, outcome: &SaveOutcome, next: decide::Next) -> Task<Message> {
        let Some(s) = self.ed.session.take() else {
            return Task::none();
        };
        self.ed.menu = None;
        let key = (s.book.clone(), s.uid.clone());
        let name =
            crate::names::display_name(s.edit.card().contact(), self.state.config.name_order);
        let book = self.book_name(&s.book);
        let card_text = match outcome {
            SaveOutcome::Saved { card } | SaveOutcome::WaitingToSync { card } => Some(card.clone()),
            _ => None,
        };
        if next.undoable
            && let Some(text) = &card_text
        {
            let saved = Card::parse(text);
            let step = if s.is_new || s.force_new {
                Step::Created {
                    key: key.clone(),
                    name: name.clone(),
                    text: creatable_text(&saved, None),
                }
            } else {
                Step::Edit {
                    key: key.clone(),
                    name: name.clone(),
                    undo: s.edit.undo(&saved, &read_link),
                }
            };
            self.ed.history.record(step);
        }
        if matches!(next.notice, Notice::WaitingToSync) {
            self.ed.index.insert(key.clone(), DraftState::WaitingToSync);
        }
        let message = match next.notice {
            Notice::Combined => fl!("toast-combined"),
            Notice::WaitingToSync => fl!("toast-waiting", book = book),
            Notice::Interrupted => String::new(),
            _ => fl!("toast-saved"),
        };
        let toast = if message.is_empty() {
            Task::none()
        } else {
            self.toast(message, 4)
        };
        // A contact written as new has the UID the stored card says, not the one the form had.
        let uid = card_text
            .as_deref()
            .map(|t| Card::parse(t).contact().uid.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| key.1.clone());
        let id = ContactId::new(&key.0, &uid);
        let show = if self.state.directory().get(&id).is_some() {
            self.state.select(id, true);
            Task::none()
        } else {
            self.await_saved(id)
        };
        Task::batch([toast, show])
    }

    /// Merges the form with a newer card. A clean merge is sent again when `send` is set; clashes stay on screen.
    fn merge_newer(&mut self, newer_text: String, send: bool) -> Task<Message> {
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        let before = s.merges;
        let result = s.merge_with(newer_text, &read_link);
        let next = after_merge(result, before);
        s.notice = None;
        match (next.notice, send) {
            (Notice::Combined, true) => self.send_save(),
            (Notice::Combined, false) => {
                self.write_draft(Some(DraftState::Editing));
                Task::none()
            }
            (n, _) => {
                let s = self.ed.session.as_mut().expect("session");
                s.notice = Some(n);
                self.write_draft(Some(DraftState::Editing));
                let id = self.ed.clash_first.clone();
                Task::future(async move {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    cosmic::Action::App(Message::Edit(EditMsg::FocusClash(id)))
                })
            }
        }
    }

    fn review(&mut self) -> Task<Message> {
        let newer = self.ed.session.as_ref().and_then(|s| s.newer_text.clone());
        match newer {
            Some(n) => self.merge_newer(n, false),
            None => Task::none(),
        }
    }

    fn save_as_new(&mut self) -> Task<Message> {
        if let Some(s) = self.ed.session.as_mut() {
            s.force_new = true;
        }
        self.send_save()
    }

    fn check_again(&mut self) -> Task<Message> {
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        self.ed.seq += 1;
        let seq = self.ed.seq;
        s.job = seq;
        s.saving = true;
        s.notice = None;
        let edit = s.edit.clone();
        let save = eds::Save {
            book: s.book.clone(),
            original: (!s.is_new && !s.force_new).then(|| s.original_text.clone()),
            edited: text_of(&repair(&edit.card())),
            matcher: matcher_for(edit),
        };
        let rx = self.eds.verify(save);
        await_save(rx, move |o| Message::Edit(EditMsg::Saved(seq, o)))
    }

    /// Saves a copy of the form in another writable book as a new contact.
    fn copy_elsewhere(&mut self) -> Task<Message> {
        let Some(s) = self.ed.session.as_ref().filter(|s| !s.saving) else {
            return Task::none();
        };
        // A book that cannot sync now would leave the copy as uncertain as the edit it is meant to save.
        let books: Vec<_> = self
            .state
            .books()
            .iter()
            .filter(|b| b.book.uid != s.book && b.book.status == eds::Status::Ready)
            .map(|b| (b.book.uid.clone(), b.book.writable, b.book.status))
            .collect();
        let ready = default_book(&books, &self.state.config.default_book);
        let Some(s) = self.ed.session.as_mut() else {
            return Task::none();
        };
        let Some(copy) = s.copy_for(ready, |card, uid| creatable_text(card, Some(uid))) else {
            return self.toast(fl!("edit-no-other-book"), 4);
        };
        s.saving = true;
        let from = (s.book.clone(), s.uid.clone());
        let save = eds::Save {
            book: copy.book.clone(),
            original: None,
            edited: copy.text,
            matcher: matcher_for(s.edit.clone()),
        };
        let name = self.book_name(&copy.book);
        let rx = self.eds.save(save);
        await_save(rx, move |o| {
            Message::Edit(EditMsg::CopyDone(from.clone(), name.clone(), o))
        })
    }

    /// The copy holds the edit, so a saved one closes the form and drops the draft. Anything less keeps both: the
    /// draft may still be the only copy.
    fn copy_done(&mut self, from: Key, book: String, o: SaveOutcome) -> Task<Message> {
        let same = self
            .ed
            .session
            .as_mut()
            .filter(|s| (&s.book, &s.uid) == (&from.0, &from.1))
            .map(|s| s.saving = false)
            .is_some();
        match o {
            SaveOutcome::Saved { .. } => {
                let toast = self.toast(fl!("toast-copied", book = book), 4);
                let close = if same {
                    self.close_session(true)
                } else {
                    Task::none()
                };
                Task::batch([toast, close])
            }
            SaveOutcome::WaitingToSync { .. } => self.toast(fl!("toast-waiting", book = book), 6),
            _ => self.toast(fl!("toast-copy-failed"), 4),
        }
    }

    // ---- drafts at start and after refreshes

    fn drafts_listed(&mut self, drafts: Vec<Draft>) -> Task<Message> {
        for d in drafts {
            let key = (d.book_uid.clone(), d.contact_uid.clone());
            self.ed.index.insert(key, d.state);
            if decide::verify_at_start(d.state) {
                self.ed.to_verify.push(d);
            }
        }
        self.verify_ready(&[], false)
    }

    /// Checks the drafts whose book has loaded, and those whose card changed.
    pub fn verify_ready(&mut self, touched: &[ContactId], all: bool) -> Task<Message> {
        let mut tasks = Vec::new();
        let waiting: Vec<Key> = self
            .ed
            .index
            .iter()
            .filter(|(_, s)| matches!(s, DraftState::WaitingToSync))
            .map(|(k, _)| k.clone())
            .collect();
        let mut ready: Vec<Draft> = Vec::new();
        let (loaded, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.ed.to_verify)
            .into_iter()
            .partition(|d| self.state.book(&d.book_uid).is_some_and(|b| b.loaded));
        self.ed.to_verify = rest;
        ready.extend(loaded);
        for k in waiting {
            let id = ContactId::new(&k.0, &k.1);
            let is_ready = self.state.book(&k.0).is_some_and(|b| b.loaded);
            let online = self
                .state
                .book(&k.0)
                .is_some_and(|b| b.book.status == eds::Status::Ready);
            if is_ready
                && (touched.contains(&id) || (all && online))
                && !ready
                    .iter()
                    .any(|d| (d.book_uid.clone(), d.contact_uid.clone()) == k)
                && let Ok(Some(d)) = Drafts::new(&self.ed.dir).load(&k.0, &k.1)
            {
                ready.push(d);
            }
        }
        for d in ready {
            let key = (d.book_uid.clone(), d.contact_uid.clone());
            if !self.ed.verifying.insert(key.clone()) {
                continue;
            }
            eprintln!("{} edit: checking a save against its book", crate::clock());
            let edit = Edit::reopen(&d);
            let original = text_of(edit.original());
            let is_new = original.lines().filter(|l| !l.trim().is_empty()).all(|l| {
                ["BEGIN:", "VERSION:", "UID:", "END:"]
                    .iter()
                    .any(|p| l.starts_with(p))
            });
            let save = eds::Save {
                book: d.book_uid.clone(),
                original: (!is_new).then_some(original),
                edited: text_of(&repair(&edit.card())),
                matcher: matcher_for(edit),
            };
            let rx = self.eds.verify(save);
            tasks.push(await_save(rx, move |o| {
                Message::Edit(EditMsg::Verified(key, o))
            }));
        }
        Task::batch(tasks)
    }

    fn verified(&mut self, key: Key, outcome: SaveOutcome) -> Task<Message> {
        self.ed.verifying.remove(&key);
        let next = after_save(&outcome, false);
        eprintln!(
            "{} edit: verify outcome {}",
            crate::clock(),
            outcome_name(&outcome)
        );
        match next.draft {
            DraftAction::Delete => {
                self.drop_draft(&key);
                return self.toast(fl!("toast-saved"), 4);
            }
            DraftAction::Keep(st) => {
                if let Ok(Some(d)) = Drafts::new(&self.ed.dir).load(&key.0, &key.1) {
                    let edit = Edit::reopen(&d);
                    self.ed.writer.write(edit.draft(&key.0, &key.1, st));
                    self.ed.index.insert(key, st);
                }
            }
        }
        Task::none()
    }

    pub fn draft_faults(&mut self) -> Task<Message> {
        let faults = self.ed.writer.faults();
        if faults.is_empty() {
            return Task::none();
        }
        for f in &faults {
            match f {
                Fault::NewerFormat => {
                    eprintln!("{} edit: a draft is in a newer format", crate::clock())
                }
                Fault::Failed(k) => eprintln!("{} edit: draft write failed: {k}", crate::clock()),
            }
        }
        let text = if faults.contains(&Fault::NewerFormat) {
            fl!("edit-draft-newer")
        } else {
            fl!("edit-draft-failed")
        };
        self.toast(text, 6)
    }

    // ---- the messages

    pub fn on_edit(&mut self, m: EditMsg) -> Task<Message> {
        match m {
            EditMsg::Op(op) => {
                self.ed.menu = None;
                let t = self.change(op);
                Task::batch([t, self.draft_faults()])
            }
            EditMsg::Begin | EditMsg::EnterOnCard => self.begin_edit(),
            EditMsg::New => self.new_contact(),
            EditMsg::Done => self.done(),
            EditMsg::Cancel => self.cancel(),
            EditMsg::Discard => self.set_aside(false),
            EditMsg::TakeBack(toast, n) => {
                self.toasts.remove(toast);
                self.take_back(Some(n)).unwrap_or_else(Task::none)
            }
            EditMsg::Menu(m) => {
                self.ed.menu = m;
                Task::none()
            }
            EditMsg::NewBook(b) => {
                let due = self.ed.set_new_book(&b, Instant::now());
                self.tick_task(due)
            }
            EditMsg::Review => self.review(),
            EditMsg::SaveAsNew => self.save_as_new(),
            EditMsg::TryAgain => self.send_save(),
            EditMsg::CheckAgain => self.check_again(),
            EditMsg::CopyElsewhere => self.copy_elsewhere(),
            EditMsg::CopyDone(from, book, o) => self.copy_done(from, book, o),
            EditMsg::Clash(f, theirs) => {
                if let Some(s) = self.ed.session.as_mut() {
                    if theirs {
                        s.theirs.insert(f);
                    } else {
                        s.theirs.remove(&f);
                    }
                }
                Task::none()
            }
            EditMsg::FocusClash(id) => widget::button::focus(id),
            EditMsg::FocusFirst => widget::text_input::focus(self.ed.first_field.clone()),
            EditMsg::Saved(seq, o) => self.on_saved(seq, o),
            EditMsg::Verified(k, o) => self.verified(k, o),
            EditMsg::VerifyTick => self.verify_ready(&[], true),
            EditMsg::DraftTick => self.draft_tick(),
            EditMsg::DraftsListed(d) => self.drafts_listed(d),
            EditMsg::Reopen(k) => self.reopen(k),
            EditMsg::DiscardDraft(k) => {
                match self.ed.discard_stored(&k, Instant::now(), DELETE_WAIT) {
                    Some(n) => self.undo_toast(fl!("toast-discarded"), n),
                    None => Task::none(),
                }
            }
            EditMsg::Delete => self.delete_selected(),
            EditMsg::UndoDelete => self.undo_delete(),
            EditMsg::DeleteTick => self.delete_tick(),
            EditMsg::DeleteDone(id, o) => self.delete_done(id, o),
            EditMsg::Undo => self.history_run(false),
            EditMsg::Redo => self.history_run(true),
            EditMsg::HistoryDone(seq, o) => self.history_done(seq, o),
            EditMsg::HistoryDeleted(seq, o) => self.history_deleted(seq, o),
            EditMsg::Picture(p) => self.picture_msg(p),
            EditMsg::CloseWindow => self.close_window(),
        }
    }
}

pub fn outcome_name(o: &SaveOutcome) -> &'static str {
    match o {
        SaveOutcome::Saved { .. } => "saved",
        SaveOutcome::WaitingToSync { .. } => "waiting-to-sync",
        SaveOutcome::RefusedByServer { .. } => "refused",
        SaveOutcome::ReplacedByNewer { .. } => "replaced",
        SaveOutcome::DeletedElsewhere => "deleted-elsewhere",
        SaveOutcome::NotSaved { .. } => "not-saved",
        SaveOutcome::Changed { .. } => "changed",
        SaveOutcome::Unknown { .. } => "unknown",
        SaveOutcome::DraftOnly { .. } => "draft-only",
        SaveOutcome::Interrupted => "interrupted",
    }
}
