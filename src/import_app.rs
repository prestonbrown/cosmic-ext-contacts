//! File > Import: choose a vCard file, say what it holds and where it goes, then save its cards one at a time.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use contacts_core::{Card, ContactId};
use cosmic::app::Task;
use cosmic::iced::Length;
use cosmic::widget::{self, button, text};
use cosmic::{Element, theme};
use eds::SaveOutcome;

use crate::app::{App, Message};
use crate::decide::default_book;
use crate::edit_app::{await_save, read_link};
use crate::fl;
use crate::form_row::radio;
use crate::import::{self, ImportError, Parsed};
use crate::layers::{DIALOG_PRIMARY, focus_primary};
use crate::share::card_text;

#[derive(Clone, Debug)]
pub enum ImportMsg {
    /// The file chooser answered: the file's name and what it held. `None` when nothing was chosen.
    Read(Option<(String, Result<Arc<Parsed>, ReadError>)>),
    Book(usize),
    Update(bool),
    Start,
    Saved(SaveOutcome),
    /// The book was closed or its server away a moment ago: send the same card again.
    Again,
    /// Go on after the book could not be reached.
    Resume,
    Stop,
    Close,
}

#[derive(Clone, Copy, Debug)]
pub enum ReadError {
    Unread,
    Refused(ImportError),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
    pub failed: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Confirm,
    Running { stopping: bool },
    Done(End),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Finished,
    Stopped,
    /// The book or its server went away and did not come back.
    Lost,
}

pub struct Import {
    file: String,
    parsed: Arc<Parsed>,
    names: Vec<String>,
    books: Vec<String>,
    book: usize,
    update: bool,
    stage: Stage,
    /// The card being saved, or the next one.
    next: usize,
    /// The save in flight replaces a card.
    replacing: bool,
    counts: Counts,
    /// The names of the cards that could not be saved.
    failed: Vec<String>,
    /// The card whose own UID was refused and that is sent under its plain one.
    renamed: Option<usize>,
    /// Where replaced cards were kept.
    backup: Option<PathBuf>,
    /// The card whose stored version was kept last, so a second try does not keep it twice.
    kept: Option<usize>,
    /// How often the card being saved found its book closed or its server away.
    waits: u32,
}

/// A book closes while EDS restarts, and a connection can drop for a moment. The card is sent again this often, this
/// far apart, before the import stops.
const BOOK_WAITS: u32 = 60;
const SERVER_WAITS: u32 = 10;
const WAIT: Duration = Duration::from_millis(500);

/// How many failed cards the result names.
const NAMED: usize = 5;
/// A longer name is cut in the result.
const NAME_CHARS: usize = 40;

/// Whether the result needs a window: something could not be saved. Anything else is said in a toast.
fn keeps_window(end: End, failed: usize) -> bool {
    end == End::Lost || failed > 0
}

/// What the answer to one card leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Stored,
    Failed,
    /// Send it again in a moment.
    Wait,
    /// The server refused it, perhaps for its UID: send it under its plain one.
    Rename,
    /// The book or its server is gone: end the import with this card not imported.
    Lost,
}

/// `waits` is how often this card was sent again already, `can_rename` whether a plain UID is left to try.
fn after_save(o: &SaveOutcome, waits: u32, can_rename: bool) -> After {
    let wait = |limit| {
        if waits < limit {
            After::Wait
        } else {
            After::Lost
        }
    };
    match o {
        SaveOutcome::Saved { .. } | SaveOutcome::WaitingToSync { .. } => After::Stored,
        // The call ran into its own long time limit, and the next card would too.
        SaveOutcome::NotSaved { reason } if reason == "timeout" => After::Lost,
        SaveOutcome::NotSaved { reason }
            if reason == "book-unavailable" || eds::is_transient(reason) =>
        {
            wait(BOOK_WAITS)
        }
        SaveOutcome::NotSaved { reason } if eds::is_unreachable(reason) => wait(SERVER_WAITS),
        SaveOutcome::NotSaved { reason } if can_rename && eds::is_refusal_code(reason) => {
            After::Rename
        }
        SaveOutcome::RefusedByServer {
            local_copy_removed: true,
            ..
        } if can_rename => After::Rename,
        _ => After::Failed,
    }
}

/// The first names, separated by commas, and how many more there are.
fn first_names(names: &[String]) -> (String, usize) {
    let short = |n: &String| match n.char_indices().nth(NAME_CHARS) {
        Some((cut, _)) => format!("{}…", n[..cut].trim_end()),
        None => n.clone(),
    };
    let shown: Vec<_> = names.iter().take(NAMED).map(short).collect();
    (shown.join(", "), names.len().saturating_sub(NAMED))
}

impl Import {
    /// What the dialog's main button does now.
    pub(crate) fn primary(&self) -> Option<ImportMsg> {
        match self.stage {
            Stage::Confirm => (!self.parsed.cards.is_empty()).then_some(ImportMsg::Start),
            Stage::Running { stopping } => (!stopping).then_some(ImportMsg::Stop),
            Stage::Done(End::Lost) => Some(ImportMsg::Resume),
            Stage::Done(_) => Some(ImportMsg::Close),
        }
    }

    /// What came of the import, one short line each.
    fn result(&self, end: End) -> Vec<String> {
        let (c, total) = (self.counts, self.parsed.cards.len());
        let mut out = Vec::new();
        if end == End::Lost {
            out.push(fl!("import-lost", book = self.names[self.book].clone()));
        }
        out.push(fl!("import-added", count = c.added));
        if c.updated > 0 {
            out.push(fl!("import-updated", count = c.updated));
        }
        if c.skipped > 0 {
            out.push(fl!("import-skipped", count = c.skipped));
        }
        if c.failed > 0 {
            let (names, more) = first_names(&self.failed);
            out.push(match more {
                0 => fl!("import-failed", count = c.failed, names = names),
                _ => fl!(
                    "import-failed-more",
                    count = c.failed,
                    names = names,
                    more = more
                ),
            });
        }
        if end != End::Finished && total > self.next {
            out.push(fl!("import-not-done", count = (total - self.next)));
        }
        if let Some(p) = &self.backup {
            out.push(fl!("import-old-cards", file = home_short(p)));
        }
        out
    }

    /// Counts the card at hand as one that could not be saved, and keeps its name.
    fn fail(&mut self, order: crate::settings::NameOrder) {
        self.counts.failed += 1;
        let card = Card::parse(&self.parsed.cards[self.next].text);
        self.failed
            .push(crate::names::display_name(card.contact(), order));
    }
}

impl App {
    pub(crate) fn choose_import(&mut self) -> Task<Message> {
        if self.ed.session.is_some() || self.import.is_some() {
            return Task::none();
        }
        cosmic::task::future(async {
            let Some(path) = choose_path().await else {
                return Message::Import(ImportMsg::Read(None));
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let read = tokio::task::spawn_blocking(move || read_file(&path))
                .await
                .unwrap_or(Err(ReadError::Unread));
            Message::Import(ImportMsg::Read(Some((name, read.map(Arc::new)))))
        })
    }

    /// The books that can take cards now and whose contents are known.
    fn import_books(&self) -> Vec<(String, String)> {
        self.state
            .books()
            .into_iter()
            .filter(|b| {
                b.loaded
                    && b.book.writable
                    && !matches!(
                        b.book.status,
                        // Loading: also a book that waits for its account.
                        eds::Status::Error | eds::Status::NeedsSignIn | eds::Status::Loading
                    )
            })
            .map(|b| (b.book.name.clone(), b.book.uid.clone()))
            .collect()
    }

    pub(crate) fn import_msg(&mut self, m: ImportMsg) -> Task<Message> {
        match m {
            ImportMsg::Read(None) => {}
            ImportMsg::Read(Some((file, Err(e)))) => {
                let _ = file;
                let message = match e {
                    ReadError::Unread => fl!("import-unread"),
                    ReadError::Refused(ImportError::TooBig) => fl!("import-too-big"),
                    ReadError::Refused(ImportError::TooManyCards) => fl!("import-too-many"),
                    ReadError::Refused(ImportError::NoCards) => fl!("import-no-cards"),
                };
                return self.toast(message, 5);
            }
            // A second chooser was open: the first file is already on screen or being saved.
            ImportMsg::Read(Some(_)) if self.import.is_some() => {}
            ImportMsg::Read(Some((file, Ok(parsed)))) => {
                let (names, books): (Vec<_>, Vec<_>) = self.import_books().into_iter().unzip();
                let usable: Vec<_> = books
                    .iter()
                    .map(|u| (u.clone(), true, eds::Status::Ready))
                    .collect();
                let Some(chosen) = default_book(&usable, &self.state.config.default_book) else {
                    return self.toast(fl!("import-no-book"), 5);
                };
                let book = books.iter().position(|u| *u == chosen).unwrap_or(0);
                self.import = Some(Import {
                    file,
                    parsed,
                    names,
                    books,
                    book,
                    update: false,
                    stage: Stage::Confirm,
                    next: 0,
                    replacing: false,
                    counts: Counts::default(),
                    failed: Vec::new(),
                    renamed: None,
                    backup: None,
                    kept: None,
                    waits: 0,
                });
                self.ed.menu = None;
                return focus_primary();
            }
            ImportMsg::Book(i) => {
                self.ed.menu = None;
                if let Some(imp) = &mut self.import
                    && i < imp.books.len()
                {
                    imp.book = i;
                }
            }
            ImportMsg::Update(v) => {
                if let Some(imp) = &mut self.import {
                    imp.update = v;
                }
            }
            ImportMsg::Start => {
                if let Some(imp) = &mut self.import
                    && imp.stage == Stage::Confirm
                {
                    imp.stage = Stage::Running { stopping: false };
                    return Task::batch([self.import_next(), focus_primary()]);
                }
            }
            ImportMsg::Saved(o) => {
                let Some(imp) = &mut self.import else {
                    return Task::none();
                };
                let card = &imp.parsed.cards[imp.next];
                let can_rename = !imp.replacing
                    && imp.renamed != Some(imp.next)
                    && import::plain_uid(&card.uid).is_some();
                match after_save(&o, imp.waits, can_rename) {
                    After::Wait => {
                        imp.waits += 1;
                        return Task::future(async {
                            tokio::time::sleep(WAIT).await;
                            cosmic::Action::App(Message::Import(ImportMsg::Again))
                        });
                    }
                    After::Lost => return self.end_import(End::Lost),
                    After::Rename => {
                        imp.renamed = Some(imp.next);
                        return self.import_next();
                    }
                    After::Stored if imp.replacing => imp.counts.updated += 1,
                    After::Stored => imp.counts.added += 1,
                    After::Failed => imp.fail(self.state.config.name_order),
                }
                imp.waits = 0;
                imp.next += 1;
                return self.import_next();
            }
            ImportMsg::Resume => {
                if let Some(imp) = &mut self.import
                    && imp.stage == Stage::Done(End::Lost)
                {
                    imp.stage = Stage::Running { stopping: false };
                    imp.waits = 0;
                    return Task::batch([self.import_next(), focus_primary()]);
                }
            }
            ImportMsg::Again => return self.import_next(),
            ImportMsg::Stop => {
                if let Some(imp) = &mut self.import
                    && matches!(imp.stage, Stage::Running { .. })
                {
                    imp.stage = Stage::Running { stopping: true };
                }
            }
            ImportMsg::Close => {
                self.import = None;
                self.ed.menu = None;
            }
        }
        Task::none()
    }

    /// Sends the next card that needs writing, counting the ones left alone on the way.
    fn import_next(&mut self) -> Task<Message> {
        let Some(imp) = &mut self.import else {
            return Task::none();
        };
        let Stage::Running { stopping } = imp.stage else {
            return Task::none();
        };
        let parsed = imp.parsed.clone();
        let book = imp.books[imp.book].clone();
        while let Some(card) = parsed.cards.get(imp.next).filter(|_| !stopping) {
            let own = |uid: &str| {
                self.state
                    .directory()
                    .get(&ContactId::new(&book, uid))
                    .map(|e| e.card())
            };
            // An earlier import may have stored the card under its plain UID.
            let plain = import::plain_uid(&card.uid);
            let (existing, stored_plain) = match (own(&card.uid), plain.as_deref().and_then(own)) {
                (None, Some(c)) => (Some(c), true),
                (c, _) => (c, false),
            };
            let renamed = plain
                .filter(|_| stored_plain || imp.renamed == Some(imp.next))
                .map(|uid| card.renamed(&uid));
            let card = renamed.as_ref().unwrap_or(card);
            imp.replacing = existing.is_some();
            let save = match existing {
                None => eds::Save {
                    book: book.clone(),
                    original: None,
                    edited: card.text.clone(),
                    matcher: import::matcher(),
                },
                Some(_) if !imp.update => {
                    imp.counts.skipped += 1;
                    imp.next += 1;
                    continue;
                }
                Some(old) => {
                    let text = card_text(old, &read_link);
                    if import::is_same(&Card::from_bytes(&text), card) {
                        imp.counts.updated += 1;
                        imp.next += 1;
                        continue;
                    }
                    if imp.kept != Some(imp.next) {
                        if keep_replaced(&mut imp.backup, &self.ed.dir, &text).is_err() {
                            imp.fail(self.state.config.name_order);
                            imp.next += 1;
                            continue;
                        }
                        imp.kept = Some(imp.next);
                    }
                    eds::Save {
                        book: book.clone(),
                        original: Some(String::from_utf8_lossy(old.bytes()).into_owned()),
                        edited: import::replacement(old, card),
                        matcher: import::matcher(),
                    }
                }
            };
            let rx = self.eds.save(save);
            return await_save(rx, |o| Message::Import(ImportMsg::Saved(o)));
        }
        self.end_import(if stopping {
            End::Stopped
        } else {
            End::Finished
        })
    }

    fn end_import(&mut self, end: End) -> Task<Message> {
        let Some(imp) = &mut self.import else {
            return Task::none();
        };
        let c = imp.counts;
        eprintln!(
            "{} import: {end:?} added {} replaced {} skipped {} failed {}",
            crate::clock(),
            c.added,
            c.updated,
            c.skipped,
            c.failed
        );
        imp.stage = Stage::Done(end);
        if keeps_window(end, c.failed) {
            return focus_primary();
        }
        let mut lines = imp.result(end);
        if end == End::Stopped {
            lines.insert(0, fl!("import-stopped-title"));
        }
        // The path of the old cards takes longer to read.
        let secs = if imp.backup.is_some() { 15 } else { 6 };
        self.import = None;
        self.toast(lines.join(" · "), secs)
    }

    /// Escape on the import dialog: leave it, or stop a running import.
    pub(crate) fn escape_import(&mut self) -> Task<Message> {
        let running = self
            .import
            .as_ref()
            .is_some_and(|i| matches!(i.stage, Stage::Running { .. }));
        self.import_msg(if running {
            ImportMsg::Stop
        } else {
            ImportMsg::Close
        })
    }

    /// The import's state for the line the end-to-end scripts read.
    pub(crate) fn import_summary(&self) -> String {
        let Some(i) = &self.import else {
            return "import=none".to_string();
        };
        let c = i.counts;
        let stage = match i.stage {
            Stage::Confirm => "confirm",
            Stage::Running { .. } => "running",
            Stage::Done(End::Lost) => "lost",
            Stage::Done(_) => "done",
        };
        format!(
            "import={stage} cards={} added={} replaced={} skipped={} failed={}",
            i.parsed.cards.len(),
            c.added,
            c.updated,
            c.skipped,
            c.failed
        )
    }

    pub(crate) fn import_dialog(&self) -> Option<Element<'_, Message>> {
        let imp = self.import.as_ref()?;
        let sp = theme::spacing();
        let msg = |m| Message::Import(m);
        let lines = |v: Vec<String>| {
            v.into_iter().fold(
                widget::column::with_capacity(6).spacing(sp.space_xxs),
                |c, l| c.push(text::body(l)),
            )
        };
        let total = imp.parsed.cards.len();
        Some(match imp.stage {
            Stage::Confirm => {
                let book = &imp.books[imp.book];
                let there = imp
                    .parsed
                    .cards
                    .iter()
                    .filter(|card| {
                        let has = |uid: &str| {
                            let id = ContactId::new(book, uid);
                            self.state.directory().get(&id).is_some()
                        };
                        has(&card.uid) || import::plain_uid(&card.uid).is_some_and(|u| has(&u))
                    })
                    .count();
                let mut found = vec![fl!("import-found", count = total)];
                if imp.parsed.unreadable > 0 {
                    found.push(fl!("import-unreadable", count = imp.parsed.unreadable));
                }
                let mut body = lines(found)
                    .spacing(sp.space_xs)
                    .push(text::heading(fl!("import-into")))
                    .push(crate::edit_view::choice(
                        self,
                        crate::edit_app::MenuId::ImportBook,
                        imp.names[imp.book].clone(),
                        imp.names.clone(),
                        Length::Fixed(280.0),
                        false,
                        move |i| msg(ImportMsg::Book(i)),
                    ));
                if there > 0 {
                    let name = imp.names[imp.book].clone();
                    body = body
                        .push(text::body(fl!(
                            "import-duplicates",
                            count = there,
                            book = name
                        )))
                        .push(radio(
                            fl!("import-skip"),
                            !imp.update,
                            msg(ImportMsg::Update(false)),
                        ))
                        .push(radio(
                            fl!("import-update"),
                            imp.update,
                            msg(ImportMsg::Update(true)),
                        ));
                }
                let start = button::suggested(fl!("import-start"))
                    .id(DIALOG_PRIMARY.clone())
                    .on_press_maybe((total > 0).then(|| msg(ImportMsg::Start)));
                widget::dialog()
                    .title(fl!("import-title", file = imp.file.clone()))
                    .control(body)
                    .primary_action(start)
                    .secondary_action(
                        button::standard(fl!("edit-cancel")).on_press(msg(ImportMsg::Close)),
                    )
                    .into()
            }
            Stage::Running { stopping } => {
                let done = (imp.next + 1).min(total);
                widget::dialog()
                    .title(fl!("import-title", file = imp.file.clone()))
                    .body(fl!("import-running", done = done, total = total))
                    .primary_action(
                        button::standard(fl!("import-stop"))
                            .id(DIALOG_PRIMARY.clone())
                            .on_press_maybe((!stopping).then(|| msg(ImportMsg::Stop))),
                    )
                    .into()
            }
            Stage::Done(end) => {
                let title = match end {
                    End::Lost => fl!("import-stopped-title"),
                    _ => fl!("import-failed-title"),
                };
                let dialog = widget::dialog()
                    .title(title)
                    .control(lines(imp.result(end)));
                if end == End::Lost {
                    dialog
                        .primary_action(
                            button::suggested(fl!("import-resume"))
                                .id(DIALOG_PRIMARY.clone())
                                .on_press(msg(ImportMsg::Resume)),
                        )
                        .secondary_action(
                            button::standard(fl!("close")).on_press(msg(ImportMsg::Close)),
                        )
                        .into()
                } else {
                    dialog
                        .primary_action(
                            button::suggested(fl!("close"))
                                .id(DIALOG_PRIMARY.clone())
                                .on_press(msg(ImportMsg::Close)),
                        )
                        .into()
                }
            }
        })
    }
}

/// The path as people write it, with the home folder as `~`.
fn home_short(p: &Path) -> String {
    match std::env::var_os("HOME").and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// Appends a card about to be replaced to this import's backup file, readable only by the user.
fn keep_replaced(backup: &mut Option<PathBuf>, drafts: &Path, card: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = match backup {
        Some(p) => p.clone(),
        None => {
            let dir = drafts.parent().unwrap_or(drafts);
            std::fs::create_dir_all(dir)?;
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            dir.join(format!("replaced-{secs}.vcf"))
        }
    };
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&path)?;
    f.write_all(card)?;
    f.sync_all()?;
    *backup = Some(path);
    Ok(())
}

/// Reads at most `MAX_FILE` and one byte more, which `parse` refuses, so an endless file cannot fill memory.
fn read_file(path: &Path) -> Result<Parsed, ReadError> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    // A named pipe would block the open itself.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| ReadError::Unread)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(ReadError::Unread);
    }
    let mut bytes = Vec::new();
    file.take(import::MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ReadError::Unread)?;
    import::parse(&bytes, || {
        contacts_core::Edit::create()
            .original()
            .contact()
            .uid
            .clone()
    })
    .map_err(ReadError::Refused)
}

async fn choose_path() -> Option<PathBuf> {
    // The tests have no file chooser portal: they name the file.
    if std::env::var("CONTACTS_TEST_MODE").as_deref() == Ok("1")
        && let Some(p) = std::env::var_os("CONTACTS_TEST_IMPORT")
    {
        return Some(PathBuf::from(p));
    }
    use cosmic::dialog::file_chooser::{self, FileFilter};
    let r = file_chooser::open::Dialog::new()
        .title(fl!("import-open-title"))
        .filter(
            FileFilter::new(&fl!("import-file-types"))
                .glob("*.vcf")
                .glob("*.vcard"),
        )
        .open_file()
        .await;
    r.ok()?.url().to_file_path().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFUSED: &str =
        "org.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code400";
    const NO_SERVER: &str = "org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark.Code39";

    #[test]
    fn only_a_failure_keeps_the_result_on_screen() {
        assert!(!keeps_window(End::Finished, 0));
        assert!(!keeps_window(End::Stopped, 0));
        assert!(keeps_window(End::Finished, 1));
        assert!(keeps_window(End::Stopped, 1));
        assert!(keeps_window(End::Lost, 0));
    }

    #[test]
    fn a_book_or_server_that_goes_away_is_waited_for_and_then_ends_the_import() {
        let after =
            |r: &str, waits| after_save(&SaveOutcome::NotSaved { reason: r.into() }, waits, true);
        assert_eq!(after("book-unavailable", 0), After::Wait);
        assert_eq!(after("org.freedesktop.DBus.Error.NoReply", 59), After::Wait);
        assert_eq!(after("book-unavailable", 60), After::Lost);
        assert_eq!(after(NO_SERVER, 9), After::Wait);
        assert_eq!(after(NO_SERVER, 10), After::Lost);
        assert_eq!(after("timeout", 0), After::Lost);
        assert_eq!(after("not-written", 0), After::Failed);
        assert_eq!(
            after_save(&SaveOutcome::Interrupted, 0, true),
            After::Failed
        );
    }

    #[test]
    fn only_a_refused_card_is_tried_once_under_its_plain_uid() {
        let refused = SaveOutcome::NotSaved {
            reason: REFUSED.into(),
        };
        assert_eq!(after_save(&refused, 0, true), After::Rename);
        assert_eq!(after_save(&refused, 0, false), After::Failed);
        let kept = |local_copy_removed| SaveOutcome::RefusedByServer {
            card: String::new(),
            local_copy_removed,
        };
        assert_eq!(after_save(&kept(true), 0, true), After::Rename);
        assert_eq!(
            after_save(&kept(false), 0, true),
            After::Failed,
            "the refused card is still in the book, so a second one would be a copy"
        );
    }

    #[test]
    fn the_result_names_five_cards_and_counts_the_rest() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            first_names(&names(&["Ann", "Boris"])),
            ("Ann, Boris".to_string(), 0)
        );
        assert_eq!(
            first_names(&names(&["A", "B", "C", "D", "E", "F", "G"])),
            ("A, B, C, D, E".to_string(), 2)
        );
        let long = "é".repeat(41);
        assert_eq!(first_names(&[long]), (format!("{}…", "é".repeat(40)), 0));
    }

    #[test]
    fn replaced_cards_are_kept_in_one_private_file_that_imports_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let drafts = dir.path().join("app/drafts");
        let card = |n: &str| format!("BEGIN:VCARD\r\nUID:{n}\r\nFN:{n}\r\nEND:VCARD\r\n");
        let mut backup = None;
        keep_replaced(&mut backup, &drafts, card("a").as_bytes()).unwrap();
        keep_replaced(&mut backup, &drafts, card("b").as_bytes()).unwrap();
        let path = backup.unwrap();
        assert_eq!(path.parent().unwrap(), dir.path().join("app"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let read = read_file(&path).unwrap();
        let uids: Vec<_> = read.cards.iter().map(|c| c.uid.as_str()).collect();
        assert_eq!(uids, ["a", "b"]);
    }
}
