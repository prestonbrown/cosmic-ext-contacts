//! File > Import: choose a vCard file, say what it holds and where it goes, then save its cards one at a time.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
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
use crate::import::{self, ImportError, Parsed};
use crate::share::card_text;

/// The dialog's main button, in every stage.
static PRIMARY: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("import-primary"));

/// Puts the keyboard on the dialog's main button once the dialog is drawn.
fn focus_primary() -> Task<Message> {
    Task::future(async {
        tokio::time::sleep(Duration::from_millis(60)).await;
        cosmic::Action::App(Message::Import(ImportMsg::Focus))
    })
}

#[derive(Clone, Debug)]
pub enum ImportMsg {
    Focus,
    /// The file chooser answered: the file's name and what it held. `None` when nothing was chosen.
    Read(Option<(String, Result<Arc<Parsed>, ReadError>)>),
    Book(usize),
    Update(bool),
    Start,
    Saved(SaveOutcome),
    /// The book was closed a moment ago: send the same card again.
    Again,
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
    Done { stopped: bool },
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
    /// Where replaced cards were kept.
    backup: Option<PathBuf>,
    /// The card whose stored version was kept last, so a second try does not keep it twice.
    kept: Option<usize>,
    /// How often the card being saved found its book closed.
    waits: u32,
}

/// A book closes while EDS restarts. The card is sent again this often, this far apart, before it counts as failed.
const BOOK_WAITS: u32 = 60;
const BOOK_WAIT: Duration = Duration::from_millis(500);

/// Whether a save wrote nothing because its book was closed or closed under it. A call that ran into its own time
/// limit is not one: trying it again could take hours.
fn book_was_closed(o: &SaveOutcome) -> bool {
    matches!(o, SaveOutcome::NotSaved { reason }
        if reason == "book-unavailable" || (eds::is_transient(reason) && reason != "timeout"))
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
                    && !matches!(b.book.status, eds::Status::Error | eds::Status::NeedsSignIn)
            })
            .map(|b| (b.book.name.clone(), b.book.uid.clone()))
            .collect()
    }

    pub(crate) fn import_msg(&mut self, m: ImportMsg) -> Task<Message> {
        match m {
            ImportMsg::Focus => return widget::button::focus(PRIMARY.clone()),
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
                    backup: None,
                    kept: None,
                    waits: 0,
                });
                return focus_primary();
            }
            ImportMsg::Book(i) => {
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
                if book_was_closed(&o) && imp.waits < BOOK_WAITS {
                    imp.waits += 1;
                    return Task::future(async {
                        tokio::time::sleep(BOOK_WAIT).await;
                        cosmic::Action::App(Message::Import(ImportMsg::Again))
                    });
                }
                // A book that stayed closed is not waited for again until it takes a card.
                if !book_was_closed(&o) {
                    imp.waits = 0;
                }
                match o {
                    SaveOutcome::Saved { .. } | SaveOutcome::WaitingToSync { .. } => {
                        if imp.replacing {
                            imp.counts.updated += 1;
                        } else {
                            imp.counts.added += 1;
                        }
                    }
                    _ => imp.counts.failed += 1,
                }
                imp.next += 1;
                return self.import_next();
            }
            ImportMsg::Again => return self.import_next(),
            ImportMsg::Stop => {
                if let Some(imp) = &mut self.import
                    && matches!(imp.stage, Stage::Running { .. })
                {
                    imp.stage = Stage::Running { stopping: true };
                }
            }
            ImportMsg::Close => self.import = None,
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
            let id = ContactId::new(&book, &card.uid);
            let existing = self.state.directory().get(&id).map(|e| e.card());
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
                            imp.counts.failed += 1;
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
        let c = imp.counts;
        eprintln!(
            "{} import: added {} replaced {} skipped {} failed {}",
            crate::clock(),
            c.added,
            c.updated,
            c.skipped,
            c.failed
        );
        imp.stage = Stage::Done { stopped: stopping };
        focus_primary()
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
            Stage::Done { .. } => "done",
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
        let c = imp.counts;
        Some(match imp.stage {
            Stage::Confirm => {
                let book = &imp.books[imp.book];
                let there = imp
                    .parsed
                    .cards
                    .iter()
                    .filter(|card| {
                        self.state
                            .directory()
                            .get(&ContactId::new(book, &card.uid))
                            .is_some()
                    })
                    .count();
                let mut found = vec![fl!("import-found", count = total)];
                if imp.parsed.unreadable > 0 {
                    found.push(fl!("import-unreadable", count = imp.parsed.unreadable));
                }
                // Buttons, so that the keyboard reaches every choice.
                let choice = |label: String, chosen: bool, on: ImportMsg| {
                    button::custom(text::body(label))
                        .class(if chosen {
                            theme::Button::Suggested
                        } else {
                            theme::Button::Standard
                        })
                        .padding([sp.space_xxs, sp.space_s])
                        .width(Length::Fill)
                        .on_press(msg(on))
                };
                let mut body = lines(found)
                    .spacing(sp.space_xs)
                    .push(text::heading(fl!("import-into")));
                for (i, name) in imp.names.iter().enumerate() {
                    body = body.push(choice(name.clone(), i == imp.book, ImportMsg::Book(i)));
                }
                if there > 0 {
                    let name = imp.names[imp.book].clone();
                    body = body
                        .push(text::body(fl!(
                            "import-duplicates",
                            count = there,
                            book = name
                        )))
                        .push(choice(
                            fl!("import-skip"),
                            !imp.update,
                            ImportMsg::Update(false),
                        ))
                        .push(choice(
                            fl!("import-update"),
                            imp.update,
                            ImportMsg::Update(true),
                        ));
                    if imp.update {
                        body = body.push(text::caption(fl!("import-update-note")));
                    }
                }
                let start = button::suggested(fl!("import-start"))
                    .id(PRIMARY.clone())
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
                            .id(PRIMARY.clone())
                            .on_press_maybe((!stopping).then(|| msg(ImportMsg::Stop))),
                    )
                    .into()
            }
            Stage::Done { stopped } => {
                let mut out = vec![fl!("import-added", count = c.added)];
                for (n, line) in [
                    (c.updated, fl!("import-updated", count = c.updated)),
                    (c.skipped, fl!("import-skipped", count = c.skipped)),
                    (c.failed, fl!("import-failed", count = c.failed)),
                ] {
                    if n > 0 {
                        out.push(line);
                    }
                }
                if stopped && total > imp.next {
                    out.push(fl!("import-not-done", count = (total - imp.next)));
                }
                if let Some(p) = &imp.backup {
                    out.push(fl!("import-backup", file = home_short(p)));
                }
                widget::dialog()
                    .title(if stopped {
                        fl!("import-stopped-title")
                    } else {
                        fl!("import-done-title")
                    })
                    .control(lines(out))
                    .primary_action(
                        button::suggested(fl!("close"))
                            .id(PRIMARY.clone())
                            .on_press(msg(ImportMsg::Close)),
                    )
                    .into()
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

    #[test]
    fn only_a_closed_book_is_waited_for() {
        let not_saved = |r: &str| SaveOutcome::NotSaved { reason: r.into() };
        assert!(book_was_closed(&not_saved("book-unavailable")));
        assert!(book_was_closed(&not_saved(
            "org.freedesktop.DBus.Error.NoReply"
        )));
        assert!(!book_was_closed(&not_saved("timeout")));
        assert!(!book_was_closed(&not_saved("not-written")));
        assert!(!book_was_closed(&SaveOutcome::Interrupted));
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
