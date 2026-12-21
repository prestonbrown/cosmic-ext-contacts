//! Writes and deletes draft files on a thread of their own, in the order they were asked for, so the window never
//! waits for the disk.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use contacts_core::{Draft, DraftError, Drafts};

/// What the writer reports back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The draft on disk is in a newer format and was left alone.
    NewerFormat,
    /// Any other failure; the code names the kind.
    Failed(String),
}

enum Cmd {
    Write(Box<Draft>),
    Delete(String, String),
    /// Replies once every earlier command is done.
    Flush(Sender<()>),
}

pub struct DraftWriter {
    tx: Sender<Cmd>,
    faults: Receiver<Fault>,
    thread: Option<JoinHandle<()>>,
}

/// `$XDG_STATE_HOME/cosmic-ext-contacts/drafts`, or under `~/.local/state`.
pub fn default_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from(".local/state"));
    base.join("cosmic-ext-contacts").join("drafts")
}

fn fault_of(e: &DraftError) -> Fault {
    match e {
        DraftError::UnknownVersion(_) => Fault::NewerFormat,
        DraftError::Io(e) => Fault::Failed(format!("{:?}", e.kind())),
        _ => Fault::Failed("draft".into()),
    }
}

impl DraftWriter {
    pub fn start(dir: PathBuf) -> DraftWriter {
        let (tx, rx) = channel::<Cmd>();
        let (ftx, faults) = channel::<Fault>();
        let thread = std::thread::Builder::new()
            .name("drafts".into())
            .spawn(move || {
                let drafts = Drafts::new(dir);
                while let Ok(cmd) = rx.recv() {
                    let result = match cmd {
                        Cmd::Write(d) => drafts.save(&d).map(|_| ()),
                        Cmd::Delete(b, c) => drafts.delete(&b, &c).map(|_| ()),
                        Cmd::Flush(done) => {
                            let _ = done.send(());
                            continue;
                        }
                    };
                    if let Err(e) = result {
                        let _ = ftx.send(fault_of(&e));
                    }
                }
            })
            .ok();
        DraftWriter { tx, faults, thread }
    }

    pub fn write(&self, d: Draft) {
        let _ = self.tx.send(Cmd::Write(Box::new(d)));
    }

    pub fn delete(&self, book: &str, uid: &str) {
        let _ = self.tx.send(Cmd::Delete(book.to_string(), uid.to_string()));
    }

    /// Waits until everything asked for so far is on disk, up to `limit`.
    pub fn flush(&self, limit: std::time::Duration) {
        let (tx, rx) = channel();
        if self.tx.send(Cmd::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(limit);
        }
    }

    /// Failures since the last call.
    pub fn faults(&self) -> Vec<Fault> {
        self.faults.try_iter().collect()
    }
}

impl Drop for DraftWriter {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            // The channel closes when `tx` drops with the struct; do not wait for the thread here.
            drop(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::{Card, DraftState, Edit, NoPhotos};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nEND:VCARD\r\n";

    fn draft() -> Draft {
        let mut e = Edit::begin(&Card::parse(CARD), &NoPhotos);
        e.form.name.given = "Anna".into();
        e.draft("book", "u1", DraftState::Editing)
    }

    #[test]
    fn a_written_draft_is_a_private_file_and_a_delete_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let drafts = dir.path().join("drafts");
        let w = DraftWriter::start(drafts.clone());
        w.write(draft());
        w.flush(Duration::from_secs(5));
        let reader = Drafts::new(&drafts);
        let loaded = reader.load("book", "u1").unwrap().expect("a draft file");
        assert_eq!(loaded.state, DraftState::Editing);
        let path = reader.path_for("book", "u1");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(&drafts).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        w.delete("book", "u1");
        w.flush(Duration::from_secs(5));
        assert!(reader.load("book", "u1").unwrap().is_none());
        assert!(w.faults().is_empty());
    }

    #[test]
    fn commands_run_in_order_so_a_late_write_cannot_outlive_a_delete() {
        let dir = tempfile::tempdir().unwrap();
        let w = DraftWriter::start(dir.path().join("d"));
        w.write(draft());
        w.delete("book", "u1");
        w.flush(Duration::from_secs(5));
        assert!(
            Drafts::new(dir.path().join("d"))
                .load("book", "u1")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_draft_of_a_newer_format_is_reported_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let drafts = dir.path().join("d");
        let w = DraftWriter::start(drafts.clone());
        w.write(draft());
        w.flush(Duration::from_secs(5));
        let path = Drafts::new(&drafts).path_for("book", "u1");
        let text = std::fs::read(&path).unwrap();
        let newer = String::from_utf8_lossy(&text).replacen("draft 1\n", "draft 9\n", 1);
        std::fs::write(&path, newer.as_bytes()).unwrap();
        w.write(draft());
        w.delete("book", "u1");
        w.flush(Duration::from_secs(5));
        assert_eq!(w.faults(), vec![Fault::NewerFormat, Fault::NewerFormat]);
        assert_eq!(std::fs::read(&path).unwrap(), newer.as_bytes());
    }
}
