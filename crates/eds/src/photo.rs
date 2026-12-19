//! Reading a contact's photo from EDS's own folders. A card holds image data or a `file://` link into
//! them; a web link is never fetched.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// `O_NONBLOCK` on Linux: opening a FIFO must not wait for a writer.
const O_NONBLOCK: i32 = 0o4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoError {
    /// A web link, `data:` URI or relative path: not a local file.
    NotLocal,
    /// Outside EDS's data and cache folders, or the path cannot be resolved.
    Outside,
    /// Not a regular file.
    NotRegular,
    TooLarge,
    Io,
}

/// The folders a photo may be read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhotoRoots(Vec<PathBuf>);

impl PhotoRoots {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        PhotoRoots(roots)
    }

    /// EDS's folders for the current user: `evolution` under the XDG data and cache homes.
    pub fn from_env() -> Self {
        Self::from_dirs(
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
    }

    pub fn from_dirs(
        data_home: Option<PathBuf>,
        cache_home: Option<PathBuf>,
        home: Option<PathBuf>,
    ) -> Self {
        let pick = |xdg: Option<PathBuf>, fallback: &str| {
            xdg.filter(|p| p.is_absolute())
                .or_else(|| home.as_ref().map(|h| h.join(fallback)))
        };
        let mut roots = Vec::new();
        if let Some(d) = pick(data_home, ".local/share") {
            roots.push(d.join("evolution"));
        }
        if let Some(c) = pick(cache_home, ".cache") {
            roots.push(c.join("evolution"));
        }
        PhotoRoots(roots)
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.0
    }
}

/// The path a photo location names: a `file://` URI or an absolute path.
fn local_path(location: &str) -> Result<PathBuf, PhotoError> {
    let raw = if let Some(rest) = location.strip_prefix("file://") {
        // Only an empty host or "localhost" names this machine.
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if !rest.starts_with('/') {
            return Err(PhotoError::NotLocal);
        }
        percent_decode(rest)?
    } else if location.starts_with('/') {
        location.as_bytes().to_vec()
    } else {
        return Err(PhotoError::NotLocal);
    };
    if raw.contains(&0) {
        return Err(PhotoError::Outside);
    }
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(raw)))
}

fn percent_decode(s: &str) -> Result<Vec<u8>, PhotoError> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).ok_or(PhotoError::Outside)?;
            let hex = std::str::from_utf8(hex).map_err(|_| PhotoError::Outside)?;
            out.push(u8::from_str_radix(hex, 16).map_err(|_| PhotoError::Outside)?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// Reads the photo at `location` from the current user's EDS folders.
pub fn read_photo(location: &str, limit: usize) -> Result<Vec<u8>, PhotoError> {
    read_photo_in(&PhotoRoots::from_env(), location, limit)
}

/// Reads the photo at `location` (a `file://` URI or absolute path). The file must be a regular file
/// inside one of `roots` after symbolic links are resolved, and at most `limit` bytes.
pub fn read_photo_in(
    roots: &PhotoRoots,
    location: &str,
    limit: usize,
) -> Result<Vec<u8>, PhotoError> {
    let path = local_path(location)?;
    let real = path.canonicalize().map_err(|_| PhotoError::Outside)?;
    let inside = roots
        .paths()
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|r| real.starts_with(&r) && real != r);
    if !inside {
        return Err(PhotoError::Outside);
    }
    read_regular(&real, limit)
}

fn read_regular(path: &Path, limit: usize) -> Result<Vec<u8>, PhotoError> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
        .map_err(|_| PhotoError::Io)?;
    let meta = file.metadata().map_err(|_| PhotoError::Io)?;
    if !meta.is_file() {
        return Err(PhotoError::NotRegular);
    }
    if meta.len() > limit as u64 {
        return Err(PhotoError::TooLarge);
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| PhotoError::Io)?;
    if data.len() > limit {
        return Err(PhotoError::TooLarge);
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("eds-photo-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("data/evolution/addressbook/b1/photos")).unwrap();
            fs::create_dir_all(p.join("cache/evolution")).unwrap();
            fs::create_dir_all(p.join("elsewhere")).unwrap();
            Scratch(p)
        }
        fn roots(&self) -> PhotoRoots {
            PhotoRoots::new(vec![
                self.0.join("data/evolution"),
                self.0.join("cache/evolution"),
            ])
        }
        fn photo(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let p = self
                .0
                .join("data/evolution/addressbook/b1/photos")
                .join(name);
            fs::write(&p, bytes).unwrap();
            p
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_a_file_uri_and_a_plain_path_inside_the_data_folder() {
        let s = Scratch::new("ok");
        let p = s.photo("a b.jpg", &[1, 2, 3]);
        let uri = format!("file://{}", p.to_str().unwrap().replace(' ', "%20"));
        assert_eq!(read_photo_in(&s.roots(), &uri, 100), Ok(vec![1, 2, 3]));
        assert_eq!(
            read_photo_in(&s.roots(), p.to_str().unwrap(), 100),
            Ok(vec![1, 2, 3])
        );
    }

    #[test]
    fn reads_from_the_cache_folder_too() {
        let s = Scratch::new("cache");
        let p = s.0.join("cache/evolution/x.png");
        fs::write(&p, [9]).unwrap();
        assert_eq!(
            read_photo_in(&s.roots(), p.to_str().unwrap(), 10),
            Ok(vec![9])
        );
    }

    #[test]
    fn web_links_and_data_uris_are_never_local() {
        let s = Scratch::new("web");
        for l in [
            "http://example.test/a.png",
            "https://example.test/a.png",
            "data:image/png;base64,AAAA",
            "photos/a.png",
            "file://remote.test/etc/x",
        ] {
            assert_eq!(
                read_photo_in(&s.roots(), l, 100),
                Err(PhotoError::NotLocal),
                "{l}"
            );
        }
    }

    #[test]
    fn a_web_link_is_not_fetched() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let link = format!("http://{}/photo.png", server.local_addr().unwrap());
        let s = Scratch::new("nofetch");
        assert_eq!(
            read_photo_in(&s.roots(), &link, 100),
            Err(PhotoError::NotLocal)
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            server.accept().is_err(),
            "something connected to the photo's server"
        );
    }

    #[test]
    fn files_outside_the_folders_are_refused() {
        let s = Scratch::new("outside");
        let p = s.0.join("elsewhere/secret.txt");
        fs::write(&p, "x").unwrap();
        assert_eq!(
            read_photo_in(&s.roots(), p.to_str().unwrap(), 100),
            Err(PhotoError::Outside)
        );
        assert_eq!(
            read_photo_in(&s.roots(), "/etc/hostname", 100),
            Err(PhotoError::Outside)
        );
    }

    #[test]
    fn dot_dot_and_symlinks_cannot_leave_the_folders() {
        let s = Scratch::new("escape");
        let secret = s.0.join("elsewhere/secret.txt");
        fs::write(&secret, "x").unwrap();
        let dotdot = format!(
            "{}/data/evolution/../../elsewhere/secret.txt",
            s.0.display()
        );
        assert_eq!(
            read_photo_in(&s.roots(), &dotdot, 100),
            Err(PhotoError::Outside)
        );
        let link = s.0.join("data/evolution/addressbook/b1/photos/link.jpg");
        symlink(&secret, &link).unwrap();
        assert_eq!(
            read_photo_in(&s.roots(), link.to_str().unwrap(), 100),
            Err(PhotoError::Outside)
        );
        // A link that stays inside is fine.
        let inside = s.photo("real.jpg", &[5]);
        let ok = s.0.join("data/evolution/addressbook/b1/photos/ok.jpg");
        symlink(&inside, &ok).unwrap();
        assert_eq!(
            read_photo_in(&s.roots(), ok.to_str().unwrap(), 100),
            Ok(vec![5])
        );
    }

    #[test]
    fn the_folder_itself_and_other_non_files_are_refused() {
        let s = Scratch::new("kinds");
        let dir = s.0.join("data/evolution/addressbook");
        assert_eq!(
            read_photo_in(&s.roots(), dir.to_str().unwrap(), 100),
            Err(PhotoError::NotRegular)
        );
        assert_eq!(
            read_photo_in(
                &s.roots(),
                s.0.join("data/evolution").to_str().unwrap(),
                100
            ),
            Err(PhotoError::Outside)
        );
    }

    #[test]
    fn a_fifo_does_not_block() {
        let s = Scratch::new("fifo");
        let p = s.0.join("data/evolution/pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&p)
            .status()
            .unwrap();
        assert!(made.success());
        // A read that blocks on the pipe must fail the test, not hang it.
        let (tx, rx) = std::sync::mpsc::channel();
        let (roots, path) = (s.roots(), p.to_str().unwrap().to_string());
        std::thread::spawn(move || {
            let _ = tx.send(read_photo_in(&roots, &path, 100));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the read returned within 5 s");
        assert_eq!(got, Err(PhotoError::NotRegular));
    }

    #[test]
    fn the_size_limit_is_exact() {
        let s = Scratch::new("size");
        let p = s.photo("big.jpg", &[7; 10]);
        assert_eq!(
            read_photo_in(&s.roots(), p.to_str().unwrap(), 10).map(|d| d.len()),
            Ok(10)
        );
        assert_eq!(
            read_photo_in(&s.roots(), p.to_str().unwrap(), 9),
            Err(PhotoError::TooLarge)
        );
    }

    #[test]
    fn a_missing_file_or_a_nul_byte_is_refused() {
        let s = Scratch::new("missing");
        let gone = s.0.join("data/evolution/none.jpg");
        assert_eq!(
            read_photo_in(&s.roots(), gone.to_str().unwrap(), 10),
            Err(PhotoError::Outside)
        );
        assert_eq!(
            read_photo_in(&s.roots(), "file:///a%00b", 10),
            Err(PhotoError::Outside)
        );
    }

    #[test]
    fn roots_follow_the_xdg_folders_and_fall_back_to_home() {
        let r = PhotoRoots::from_dirs(Some("/d".into()), Some("/c".into()), Some("/h".into()));
        assert_eq!(
            r.paths(),
            [PathBuf::from("/d/evolution"), PathBuf::from("/c/evolution")]
        );
        let r = PhotoRoots::from_dirs(None, Some("relative".into()), Some("/h".into()));
        assert_eq!(
            r.paths(),
            [
                PathBuf::from("/h/.local/share/evolution"),
                PathBuf::from("/h/.cache/evolution")
            ]
        );
    }
}
