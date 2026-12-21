//! Sharing cards as vCard: the text that goes to the clipboard or a file, and the whole-file write.
//!
//! The text is the card's own stored vCard. Only EDS-internal lines are removed; every other line keeps its
//! bytes and folding. Line endings are CRLF, as RFC 6350 says.

use contacts_core::Card;
use cosmic::iced::clipboard::mime::AsMimeTypes;
use std::borrow::Cow;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `X-EVOLUTION-*` lines that hold something a person typed. All other `X-EVOLUTION-*` lines are EDS bookkeeping.
const KEPT_EVOLUTION: [&str; 8] = [
    "X-EVOLUTION-SPOUSE",
    "X-EVOLUTION-ANNIVERSARY",
    "X-EVOLUTION-MANAGER",
    "X-EVOLUTION-ASSISTANT",
    "X-EVOLUTION-BLOG-URL",
    "X-EVOLUTION-VIDEO-URL",
    "X-EVOLUTION-CALURI",
    "X-EVOLUTION-FBURL",
];

fn is_internal(logical: &[u8]) -> bool {
    let Some(p) = contacts_core::Prop::parse(logical) else {
        return false;
    };
    let name = String::from_utf8_lossy(p.name).to_ascii_uppercase();
    name.starts_with("X-EVOLUTION-") && !KEPT_EVOLUTION.contains(&name.as_str())
}

/// The line without its `X-EVOLUTION-*` parameters (EDS adds `X-EVOLUTION-E164` to phone numbers). A parameter
/// split by a fold is left alone.
fn without_internal_params(line: &[u8]) -> Cow<'_, [u8]> {
    const TAG: &[u8] = b";X-EVOLUTION-";
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    let mut quoted = false;
    let mut last = 0;
    while i < line.len() {
        match line[i] {
            b'"' => quoted = !quoted,
            b':' if !quoted => break,
            b'\r' | b'\n' if !quoted => break,
            b';' if !quoted
                && line.len() >= i + TAG.len()
                && line[i..i + TAG.len()].eq_ignore_ascii_case(TAG) =>
            {
                let mut j = i + 1;
                let mut q = false;
                while j < line.len() {
                    match line[j] {
                        b'"' => q = !q,
                        b';' | b':' if !q => break,
                        b'\r' | b'\n' => break,
                        _ => {}
                    }
                    j += 1;
                }
                if matches!(line.get(j), Some(b';' | b':')) {
                    let o = out.get_or_insert_with(Vec::new);
                    o.extend_from_slice(&line[last..i]);
                    last = j;
                    i = j;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    match out {
        Some(mut o) => {
            o.extend_from_slice(&line[last..]);
            Cow::Owned(o)
        }
        None => Cow::Borrowed(line),
    }
}

/// Every line break (CRLF or bare LF, including those inside a fold) as CRLF.
fn crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {}
            b'\n' => out.extend_from_slice(b"\r\n"),
            _ => out.push(b),
        }
    }
    out
}

/// The vCard text of one card: its lines minus EDS-internal ones, ending in a line break.
pub fn card_text(card: &Card) -> Vec<u8> {
    let doc = card.document();
    let mut raw = Vec::with_capacity(doc.bytes().len());
    for i in 0..doc.len() {
        let (Some(line), Some(logical)) = (doc.line(i), doc.logical(i)) else {
            continue;
        };
        if !is_internal(&logical) {
            raw.extend_from_slice(&without_internal_params(line));
        }
    }
    let mut out = crlf(&raw);
    if !out.is_empty() && !out.ends_with(b"\r\n") {
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Several cards, one after another.
pub fn cards_text(cards: &[&Card]) -> Vec<u8> {
    cards.iter().flat_map(|c| card_text(c)).collect()
}

/// The clipboard offer: the same text as `text/vcard`, `text/x-vcard` and `text/plain`.
#[derive(Clone)]
pub struct VcardClip(pub Vec<u8>);

const CLIP_TYPES: [&str; 3] = ["text/vcard", "text/x-vcard", "text/plain"];

impl AsMimeTypes for VcardClip {
    fn available(&self) -> Cow<'static, [String]> {
        CLIP_TYPES.iter().map(|s| s.to_string()).collect()
    }

    fn as_bytes(&self, mime_type: &str) -> Option<Cow<'static, [u8]>> {
        CLIP_TYPES
            .contains(&mime_type)
            .then(|| Cow::Owned(self.0.clone()))
    }
}

/// The suggested file name: the card's name for one card, `Contacts.vcf` for several.
pub fn file_name(names: &[&str]) -> String {
    match names {
        [one] => {
            let clean: String = one
                .chars()
                .map(|c| if c == '/' || c.is_control() { '_' } else { c })
                .collect();
            let clean = clean.trim().trim_start_matches('.');
            if clean.is_empty() {
                "Contact.vcf".into()
            } else {
                format!("{clean}.vcf")
            }
        }
        _ => "Contacts.vcf".into(),
    }
}

/// Writes `bytes` to `path` in one step: a temporary file in the same folder, then a rename. A failure leaves
/// neither a partial file at `path` nor a temporary file.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?;
    let mut tmp: PathBuf = dir.to_path_buf();
    tmp.push(format!(
        ".{}.{}.part",
        name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANN: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ann-1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n\
        NOTE:A long note that is folded onto a second line because it\r\n  runs past the limit\r\n\
        X-EVOLUTION-WEBDAV-ETAG:\"abc\"\r\nX-EVOLUTION-FILE-AS:Placeholder\\, Ann\r\n\
        X-EVOLUTION-SPOUSE:Bob\r\nitem1.X-EVOLUTION-LIST:1\r\nREV:2026-12-01T10:00:00Z\r\nEND:VCARD\r\n";

    const ANN_OUT: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ann-1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n\
        NOTE:A long note that is folded onto a second line because it\r\n  runs past the limit\r\n\
        X-EVOLUTION-SPOUSE:Bob\r\nREV:2026-12-01T10:00:00Z\r\nEND:VCARD\r\n";

    #[test]
    fn strips_internal_lines_and_keeps_the_rest_byte_for_byte() {
        let c = Card::parse(ANN);
        assert_eq!(String::from_utf8(card_text(&c)).unwrap(), ANN_OUT);
    }

    #[test]
    fn strips_internal_parameters_but_not_others() {
        let c = Card::parse(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nTEL;TYPE=CELL;X-EVOLUTION-E164=5550000,\"+1\":+1 555 0000\r\n\
             TEL;X-EVOLUTION-UI-SLOT=2;TYPE=WORK:555 1111\r\nNOTE:a;X-EVOLUTION-X=1:b\r\nEND:VCARD\r\n",
        );
        assert_eq!(
            String::from_utf8(card_text(&c)).unwrap(),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nTEL;TYPE=CELL:+1 555 0000\r\n\
             TEL;TYPE=WORK:555 1111\r\nNOTE:a;X-EVOLUTION-X=1:b\r\nEND:VCARD\r\n"
        );
    }

    #[test]
    fn bare_line_feeds_become_crlf_including_inside_folds() {
        let c = Card::parse("BEGIN:VCARD\nVERSION:4.0\nFN:Cy\nNOTE:one\n two\nEND:VCARD");
        assert_eq!(
            String::from_utf8(card_text(&c)).unwrap(),
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Cy\r\nNOTE:one\r\n two\r\nEND:VCARD\r\n"
        );
    }

    #[test]
    fn two_cards_follow_each_other() {
        let a = Card::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nEND:VCARD\r\n");
        let b = Card::parse("BEGIN:VCARD\r\nVERSION:4.0\r\nFN:B\r\nEND:VCARD\r\n");
        assert_eq!(
            String::from_utf8(cards_text(&[&a, &b])).unwrap(),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:4.0\r\nFN:B\r\nEND:VCARD\r\n"
        );
    }

    #[test]
    fn photo_stays_embedded() {
        let c = Card::parse(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nPHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgo\r\n AAAA\r\nEND:VCARD\r\n",
        );
        let out = String::from_utf8(card_text(&c)).unwrap();
        assert!(out.contains("PHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgo\r\n AAAA\r\n"));
    }

    #[test]
    fn clipboard_offers_three_types_with_the_same_text() {
        let clip = VcardClip(b"X".to_vec());
        let types: Vec<String> = clip.available().to_vec();
        assert_eq!(types, ["text/vcard", "text/x-vcard", "text/plain"]);
        for t in &types {
            assert_eq!(clip.as_bytes(t).unwrap().as_ref(), b"X");
        }
        assert!(clip.as_bytes("image/png").is_none());
    }

    #[test]
    fn file_names() {
        assert_eq!(file_name(&["Ann Placeholder"]), "Ann Placeholder.vcf");
        assert_eq!(file_name(&["A/B"]), "A_B.vcf");
        assert_eq!(file_name(&["..hidden"]), "hidden.vcf");
        assert_eq!(file_name(&[""]), "Contact.vcf");
        assert_eq!(file_name(&["A", "B"]), "Contacts.vcf");
    }

    #[test]
    fn write_whole_replaces_the_file_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.vcf");
        std::fs::write(&p, "old").unwrap();
        write_whole(&p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        let names: Vec<_> = std::fs::read_dir(d.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn failed_write_leaves_the_old_file_and_no_temp() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.vcf");
        std::fs::write(&p, "old").unwrap();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let denied = write_whole(&p, b"new").is_err();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        // A root user ignores the mode; then nothing can be proven here and the test must say so.
        assert!(
            denied,
            "write into a read-only folder succeeded (running as root?)"
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_folder_is_an_error_and_creates_nothing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("nope").join("a.vcf");
        assert!(write_whole(&p, b"x").is_err());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }
}
