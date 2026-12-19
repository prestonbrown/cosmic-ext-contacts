//! Drafts: one file per card being edited, so an edit survives a crash, a logout or a service restart.
//!
//! A file holds the card as it was when editing began, the edited card, the book and contact UIDs and a state. The
//! folder is mode 0700 and each file 0600. A file is written to a temporary name and renamed over the draft, so a
//! reader sees the old draft or the new one. A file that is cut short, damaged or not a draft is reported and left
//! alone; saving over one moves it aside as `*.damaged-*`.

use crate::photo::Picture;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &str = "cosmic-ext-contacts-draft 1\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftState {
    /// The form is open or was closed with changes.
    Editing,
    /// A save was sent and its result is not known.
    Saving,
    /// EDS has the edit and the server does not yet.
    WaitingToSync,
    /// The save failed; the draft is the only copy.
    Failed,
    /// A newer version replaced the edit.
    Replaced,
}

impl DraftState {
    const ALL: [(&'static str, DraftState); 5] = [
        ("editing", DraftState::Editing),
        ("saving", DraftState::Saving),
        ("waiting-to-sync", DraftState::WaitingToSync),
        ("failed", DraftState::Failed),
        ("replaced", DraftState::Replaced),
    ];

    fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, s)| *s == self)
            .map_or("editing", |(w, _)| w)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub book_uid: String,
    pub contact_uid: String,
    pub state: DraftState,
    /// The card as editing began; None for a new card.
    pub original: Option<Vec<u8>>,
    /// The original's picture as read when editing began. A server may replace the file behind the original's link,
    /// so the merge on reopening takes this as the base picture (`Pictures::base`).
    pub original_picture: Picture,
    pub edited: Vec<u8>,
}

#[derive(Debug)]
pub enum DraftError {
    Io(io::Error),
    /// The file does not start like a draft.
    Foreign,
    /// The file ends before the draft does.
    Truncated,
    /// The file has the right start and the wrong content.
    Corrupt(&'static str),
    /// The draft's file name belongs to another card.
    Collision,
}

impl std::fmt::Display for DraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DraftError::Io(e) => write!(f, "io error: {}", e.kind()),
            DraftError::Foreign => write!(f, "not a draft file"),
            DraftError::Truncated => write!(f, "draft file is cut short"),
            DraftError::Corrupt(why) => write!(f, "draft file is damaged: {why}"),
            DraftError::Collision => write!(f, "file name belongs to another card"),
        }
    }
}

impl std::error::Error for DraftError {}

impl From<io::Error> for DraftError {
    fn from(e: io::Error) -> Self {
        DraftError::Io(e)
    }
}

/// A file in the drafts folder that did not load.
#[derive(Debug)]
pub struct Problem {
    pub path: PathBuf,
    pub error: DraftError,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub drafts: Vec<Draft>,
    pub problems: Vec<Problem>,
}

/// The drafts folder.
#[derive(Clone, Debug)]
pub struct Drafts {
    dir: PathBuf,
}

fn fnv(seed: u64, parts: &[&[u8]]) -> u64 {
    let mut h = seed;
    for p in parts {
        for &b in p.iter() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn pct(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_graphic() && b != b'%' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unpct(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn picture_word(p: &Picture) -> String {
    match p {
        Picture::Absent => "none".into(),
        Picture::Unknown => "unknown".into(),
        Picture::Link(l) => format!("link {}", pct(l)),
        Picture::Bytes(d) => {
            let hex: String = d.iter().map(|b| format!("{b:02x}")).collect();
            format!("sha256 {hex}")
        }
    }
}

fn parse_picture(w: &str) -> Result<Picture, DraftError> {
    let bad = DraftError::Corrupt("picture");
    match w {
        "none" => Ok(Picture::Absent),
        "unknown" => Ok(Picture::Unknown),
        _ => {
            if let Some(l) = w.strip_prefix("link ") {
                return unpct(l).map(Picture::Link).ok_or(bad);
            }
            let hex = w
                .strip_prefix("sha256 ")
                .ok_or(DraftError::Corrupt("picture"))?;
            if hex.len() != 64 {
                return Err(bad);
            }
            let mut d = [0u8; 32];
            for (i, b) in d.iter_mut().enumerate() {
                *b = u8::from_str_radix(
                    hex.get(2 * i..2 * i + 2)
                        .ok_or(DraftError::Corrupt("picture"))?,
                    16,
                )
                .map_err(|_| DraftError::Corrupt("picture"))?;
            }
            Ok(Picture::Bytes(d))
        }
    }
}

fn encode(d: &Draft) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(d.edited.len() + d.original.as_ref().map_or(0, Vec::len) + 256);
    out.extend_from_slice(MAGIC.as_bytes());
    out.extend_from_slice(
        format!(
            "book {}\ncontact {}\nstate {}\n",
            pct(&d.book_uid),
            pct(&d.contact_uid),
            d.state.word()
        )
        .as_bytes(),
    );
    match &d.original {
        Some(o) => {
            out.extend_from_slice(format!("original {}\n", o.len()).as_bytes());
            out.extend_from_slice(o);
            out.push(b'\n');
        }
        None => out.extend_from_slice(b"original none\n"),
    }
    out.extend_from_slice(format!("picture {}\n", picture_word(&d.original_picture)).as_bytes());
    out.extend_from_slice(format!("edited {}\n", d.edited.len()).as_bytes());
    out.extend_from_slice(&d.edited);
    out.push(b'\n');
    let sum = fnv(0xcbf29ce484222325, &[&out]);
    out.extend_from_slice(format!("check {sum:016x}\n").as_bytes());
    out
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn line(&mut self) -> Result<&'a str, DraftError> {
        let rest = &self.b[self.pos..];
        let n = rest
            .iter()
            .position(|&c| c == b'\n')
            .ok_or(DraftError::Truncated)?;
        self.pos += n + 1;
        std::str::from_utf8(&rest[..n]).map_err(|_| DraftError::Corrupt("text"))
    }

    fn field(&mut self, name: &'static str) -> Result<&'a str, DraftError> {
        let l = self.line()?;
        l.strip_prefix(name)
            .and_then(|r| r.strip_prefix(' '))
            .ok_or(DraftError::Corrupt(name))
    }

    fn blob(&mut self, len: usize) -> Result<Vec<u8>, DraftError> {
        let end = self
            .pos
            .checked_add(len)
            .and_then(|e| e.checked_add(1))
            .ok_or(DraftError::Corrupt("length"))?;
        if end > self.b.len() {
            return Err(DraftError::Truncated);
        }
        let data = self.b[self.pos..self.pos + len].to_vec();
        if self.b[self.pos + len] != b'\n' {
            return Err(DraftError::Corrupt("card end"));
        }
        self.pos = end;
        Ok(data)
    }
}

fn decode(bytes: &[u8]) -> Result<Draft, DraftError> {
    if !bytes.starts_with(MAGIC.as_bytes()) {
        // A file shorter than the start of a draft that is a prefix of it was cut short.
        return Err(
            if MAGIC.as_bytes().starts_with(bytes) && !bytes.is_empty() {
                DraftError::Truncated
            } else {
                DraftError::Foreign
            },
        );
    }
    let mut r = Reader {
        b: bytes,
        pos: MAGIC.len(),
    };
    let book = unpct(r.field("book")?).ok_or(DraftError::Corrupt("book"))?;
    let contact = unpct(r.field("contact")?).ok_or(DraftError::Corrupt("contact"))?;
    let state_word = r.field("state")?;
    let state = DraftState::ALL
        .iter()
        .find(|(w, _)| *w == state_word)
        .map(|(_, s)| *s)
        .ok_or(DraftError::Corrupt("state"))?;
    let original = match r.field("original")? {
        "none" => None,
        n => {
            let len = n.parse().map_err(|_| DraftError::Corrupt("length"))?;
            Some(r.blob(len)?)
        }
    };
    let original_picture = parse_picture(r.field("picture")?)?;
    let len = r
        .field("edited")?
        .parse()
        .map_err(|_| DraftError::Corrupt("length"))?;
    let edited = r.blob(len)?;
    let body_end = r.pos;
    let check = r.field("check")?;
    if r.pos != bytes.len() {
        return Err(DraftError::Corrupt("trailing bytes"));
    }
    if check != format!("{:016x}", fnv(0xcbf29ce484222325, &[&bytes[..body_end]])) {
        return Err(DraftError::Corrupt("checksum"));
    }
    Ok(Draft {
        book_uid: book,
        contact_uid: contact,
        state,
        original,
        original_picture,
        edited,
    })
}

static TEMP: AtomicU64 = AtomicU64::new(0);

impl Drafts {
    pub fn new(dir: impl Into<PathBuf>) -> Drafts {
        Drafts { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file a card's draft lives in: 128 bits of hash, so the name says nothing about the card.
    pub fn path_for(&self, book_uid: &str, contact_uid: &str) -> PathBuf {
        let (b, c) = (book_uid.as_bytes(), contact_uid.as_bytes());
        let name = format!(
            "{:016x}{:016x}.draft",
            fnv(0xcbf29ce484222325, &[b, c]),
            fnv(0x84222325cbf29ce4, &[c, b])
        );
        self.dir.join(name)
    }

    fn ensure_dir(&self) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)?;
        let mode = fs::metadata(&self.dir)?.permissions().mode() & 0o777;
        if mode != 0o700 {
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// Writes the draft, replacing the card's earlier one.
    pub fn save(&self, d: &Draft) -> Result<PathBuf, DraftError> {
        self.ensure_dir()?;
        let path = self.path_for(&d.book_uid, &d.contact_uid);
        match self.read(&path) {
            Ok(existing)
                if existing.book_uid != d.book_uid || existing.contact_uid != d.contact_uid =>
            {
                return Err(DraftError::Collision);
            }
            // A file that is not a readable draft is kept under another name, not overwritten.
            Err(DraftError::Io(_)) | Ok(_) => {}
            Err(_) => {
                let n = TEMP.fetch_add(1, Ordering::Relaxed);
                fs::rename(
                    &path,
                    path.with_extension(format!("damaged-{}-{n}", std::process::id())),
                )?;
            }
        }
        let tmp = self.dir.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| -> io::Result<()> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&encode(d))?;
            f.sync_all()?;
            fs::rename(&tmp, &path)?;
            fs::File::open(&self.dir)?.sync_all()
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(path)
    }

    fn read(&self, path: &Path) -> Result<Draft, DraftError> {
        decode(&fs::read(path)?)
    }

    /// The card's draft, or None when it has none.
    pub fn load(&self, book_uid: &str, contact_uid: &str) -> Result<Option<Draft>, DraftError> {
        match self.read(&self.path_for(book_uid, contact_uid)) {
            Ok(d) if d.book_uid == book_uid && d.contact_uid == contact_uid => Ok(Some(d)),
            Ok(_) => Err(DraftError::Collision),
            Err(DraftError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Every draft in the folder, and a note for each file that is not one.
    pub fn list(&self) -> Listing {
        let mut out = Listing::default();
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return out;
        };
        let mut paths: Vec<PathBuf> = rd
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "draft"))
            .collect();
        paths.sort();
        for path in paths {
            match self.read(&path) {
                Ok(d) => out.drafts.push(d),
                Err(error) => out.problems.push(Problem { path, error }),
            }
        }
        out
    }

    /// Removes the card's draft. Returns false when there was none. A file that cannot be read as that card's draft
    /// stays where it is and the call returns the error.
    pub fn delete(&self, book_uid: &str, contact_uid: &str) -> Result<bool, DraftError> {
        match self.load(book_uid, contact_uid)? {
            Some(_) => {
                fs::remove_file(self.path_for(book_uid, contact_uid))?;
                fs::File::open(&self.dir).and_then(|d| d.sync_all())?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}
