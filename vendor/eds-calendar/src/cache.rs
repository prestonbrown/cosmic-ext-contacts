//! Where an app keeps a copy of what it last showed, and how such a file is written: whole or not at all,
//! readable by the user alone. What the file holds is the app's own.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a copy is worth showing.
pub const MAX_AGE_SECS: i64 = 14 * 24 * 60 * 60;

/// `$XDG_CACHE_HOME/<app id>`, or the same under `~/.cache`.
pub fn dir(app_id: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join(app_id))
}

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Whether something read at `then` is still worth showing at `now`, both seconds since 1970.
pub fn fresh(then: i64, now: i64) -> bool {
    now.saturating_sub(then) <= MAX_AGE_SECS
}

/// Writes `dir/name` whole or not at all, the folder 0700 and the file 0600.
pub fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let new = dir.join(format!("{name}.new"));
    // A file left by a run that was killed may have another mode.
    let _ = fs::remove_file(&new);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(new, dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_written_for_the_user_alone_and_replaces_what_was_there() {
        let base = std::env::temp_dir().join(format!("eds-cache-test-{}", std::process::id()));
        let dir = base.join("app");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        // Left by a killed run, open to all.
        fs::write(dir.join("shown.new"), b"half").unwrap();
        fs::write(dir.join("shown"), b"old").unwrap();
        fs::set_permissions(dir.join("shown"), fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&dir, "shown", b"new").unwrap();
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(fs::read(dir.join("shown")).unwrap(), b"new");
        assert_eq!(mode(dir.clone()), 0o700);
        assert_eq!(mode(dir.join("shown")), 0o600);
        assert!(!dir.join("shown.new").exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_copy_is_worth_showing_for_14_days() {
        assert!(fresh(1000, 1000 + 1_209_600));
        assert!(!fresh(1000, 1000 + 1_209_601));
    }
}
