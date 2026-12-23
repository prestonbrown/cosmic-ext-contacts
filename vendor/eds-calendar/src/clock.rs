//! Whether the person reads times of day on a 24-hour or a 12-hour clock.
//!
//! The COSMIC time applet's `military_time` decides; without it, the region of the locale does (CLDR).

use std::path::{Path, PathBuf};

/// Where cosmic-config keeps the time applet's choice, under the config folder.
const APPLET_KEY: &str = "cosmic/com.system76.CosmicAppletTime/v1/military_time";

/// Regions that write the time of day with AM and PM.
const TWELVE_HOUR: &[&str] = &[
    "AU", "BD", "CA", "CO", "EG", "IN", "MX", "MY", "NZ", "PH", "PK", "SA", "US",
];

/// True for a 24-hour clock. `config_home` is `$XDG_CONFIG_HOME`; `locale` is a name such as
/// `en_US.UTF-8`, used when the applet's file is missing or holds neither `true` nor `false`.
pub fn is_24h(config_home: &Path, locale: &str) -> bool {
    let chosen = std::fs::read_to_string(config_home.join(APPLET_KEY)).ok();
    match chosen.as_deref().map(str::trim) {
        Some("true") => true,
        Some("false") => false,
        _ => !region_of(locale).is_some_and(|r| TWELVE_HOUR.contains(&r.as_str())),
    }
}

/// [`is_24h`] for this process's config folder and locale. It reads a file, so keep the answer.
pub fn from_env() -> bool {
    let absolute = |k: &str| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let config_home = absolute("XDG_CONFIG_HOME")
        .or_else(|| absolute("HOME").map(|h| h.join(".config")))
        .unwrap_or_default();
    is_24h(&config_home, &locale_from_env())
}

/// The locale in force for times: the first non-empty of `LC_ALL`, `LC_TIME`, `LANG`.
pub fn locale_from_env() -> String {
    ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// The region of a locale name, upper-cased; None for `C`, `POSIX` and names without one.
fn region_of(locale: &str) -> Option<String> {
    let name = locale.split(['.', '@']).next()?;
    let (_, region) = name.split_once('_')?;
    (region.len() == 2 && region.chars().all(|c| c.is_ascii_alphabetic()))
        .then(|| region.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config folder whose applet file holds `text`, or no file. Removed on drop.
    struct Config(PathBuf);

    impl Config {
        fn new(name: &str, text: Option<&str>) -> Config {
            let dir = std::env::temp_dir().join(format!("clock-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            if let Some(text) = text {
                let file = dir.join("cosmic/com.system76.CosmicAppletTime/v1/military_time");
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            Config(dir)
        }
    }

    impl Drop for Config {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_applet_choice_beats_the_locale() {
        let on = Config::new("true", Some("true"));
        assert!(is_24h(&on.0, "en_US.UTF-8"));
        let off = Config::new("false", Some("false"));
        assert!(!is_24h(&off.0, "de_DE.UTF-8"));
        let newline = Config::new("newline", Some("false\n"));
        assert!(!is_24h(&newline.0, "de_DE.UTF-8"));
    }

    #[test]
    fn without_the_file_the_region_decides() {
        let none = Config::new("missing", None);
        assert!(!is_24h(&none.0, "en_US.UTF-8"));
        assert!(!is_24h(&none.0, "en_AU@euro"));
        assert!(is_24h(&none.0, "de_DE.UTF-8"));
        assert!(is_24h(&none.0, "en_GB"));
        assert!(is_24h(&none.0, "C"));
        assert!(is_24h(&none.0, ""));
    }

    #[test]
    fn a_file_that_holds_something_else_is_ignored() {
        let junk = Config::new("junk", Some("maybe{"));
        assert!(!is_24h(&junk.0, "en_US.UTF-8"));
        assert!(is_24h(&junk.0, "de_DE.UTF-8"));
    }
}
