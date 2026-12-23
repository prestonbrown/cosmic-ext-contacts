//! EDS sources: the registry's key files, which of them are address books, and the account each belongs to.

use std::collections::HashMap;

/// Backends that are not a local copy of the user's data: a directory search hits the network per call.
const SKIPPED_BACKENDS: &[&str] = &["ldap"];

/// One source as the registry lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSource {
    pub uid: String,
    /// The source's key file.
    pub data: String,
    /// "connected", "awaiting-credentials", ... or empty.
    pub status: String,
}

/// An address book source with what the sidebar needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSource {
    pub uid: String,
    pub name: String,
    pub account: String,
    /// The UID of the source at the top of the book's parents that is no built-in template: the account's,
    /// or the book's own.
    pub account_uid: String,
    pub status: String,
    /// True when the book or one of its parents waits for a new sign-in.
    pub needs_sign_in: bool,
    /// The backend that serves the book: "local", "carddav", "google" and so on.
    pub backend: String,
}

/// A value from a key file section.
pub fn key_value<'a>(data: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in data.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            inside = name == section;
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim());
        }
    }
    None
}

fn has_section(data: &str, section: &str) -> bool {
    data.lines()
        .any(|l| l.trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')) == Some(section))
}

fn is_enabled(data: &str) -> bool {
    key_value(data, "Data Source", "Enabled").is_none_or(|v| !v.eq_ignore_ascii_case("false"))
}

/// True for an enabled address book that is a local copy of the user's contacts.
pub fn is_address_book(data: &str) -> bool {
    if !has_section(data, "Address Book") || !is_enabled(data) {
        return false;
    }
    let backend = key_value(data, "Address Book", "BackendName").unwrap_or("");
    !SKIPPED_BACKENDS.contains(&backend)
}

/// The enabled address books among `sources`, sorted by UID.
pub fn address_books(sources: &[RawSource]) -> Vec<BookSource> {
    let by_uid: HashMap<&str, &RawSource> = sources.iter().map(|s| (s.uid.as_str(), s)).collect();
    let parent_of = |s: &RawSource| {
        key_value(&s.data, "Data Source", "Parent")
            .and_then(|p| by_uid.get(p).copied())
            .filter(|p| p.uid != s.uid)
    };
    let mut out = Vec::new();
    for s in sources.iter().filter(|s| is_address_book(&s.data)) {
        let mut needs_sign_in = s.status == "awaiting-credentials";
        // The account is the highest parent that is not one of EDS's built-in templates
        // ("local-stub", "google-stub").
        let mut account_source: Option<&RawSource> = None;
        let mut top = s;
        for _ in 0..8 {
            let Some(parent) = parent_of(top) else { break };
            needs_sign_in |= parent.status == "awaiting-credentials";
            if !parent.uid.ends_with("-stub") {
                account_source = Some(parent);
            }
            top = parent;
        }
        let account = account_source
            .and_then(|a| key_value(&a.data, "Data Source", "DisplayName"))
            .unwrap_or("")
            .to_string();
        out.push(BookSource {
            uid: s.uid.clone(),
            name: key_value(&s.data, "Data Source", "DisplayName")
                .filter(|n| !n.is_empty())
                .unwrap_or(&s.uid)
                .to_string(),
            account,
            account_uid: account_source.map_or(&s.uid, |a| &a.uid).clone(),
            status: s.status.clone(),
            needs_sign_in,
            backend: key_value(&s.data, "Address Book", "BackendName")
                .unwrap_or("")
                .to_string(),
        });
    }
    out.sort_by(|a, b| a.uid.cmp(&b.uid));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(uid: &str, data: &str, status: &str) -> RawSource {
        RawSource {
            uid: uid.into(),
            data: data.into(),
            status: status.into(),
        }
    }

    const BOOK: &str = "[Data Source]\nDisplayName=Personal\nEnabled=true\nParent=acct\n\n[Address Book]\nBackendName=carddav\n";

    #[test]
    fn sources_are_told_apart_by_their_section() {
        assert!(is_address_book(BOOK));
        assert!(!is_address_book(
            "[Data Source]\nEnabled=true\n\n[Calendar]\nBackendName=caldav\n"
        ));
        assert!(!is_address_book(
            "[Data Source]\nEnabled=true\n\n[Task List]\nBackendName=caldav\n"
        ));
        assert!(!is_address_book(
            "[Data Source]\nEnabled=true\n\n[Authentication]\nMethod=OAuth2\n"
        ));
    }

    #[test]
    fn disabled_and_directory_books_are_left_out() {
        assert!(!is_address_book(
            &BOOK.replace("Enabled=true", "Enabled=false")
        ));
        assert!(!is_address_book(&BOOK.replace("carddav", "ldap")));
        // A missing Enabled line means enabled.
        assert!(is_address_book(
            "[Data Source]\nDisplayName=x\n\n[Address Book]\nBackendName=local\n"
        ));
    }

    #[test]
    fn the_account_is_the_top_of_the_parent_chain() {
        let sources = [
            raw("book", BOOK, ""),
            raw(
                "acct",
                "[Data Source]\nDisplayName=ana@example.test\nParent=google-stub\n",
                "",
            ),
            raw("google-stub", "[Data Source]\nDisplayName=Google\n", ""),
        ];
        let books = address_books(&sources);
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].name, "Personal");
        assert_eq!(books[0].account, "ana@example.test");
        assert_eq!(books[0].account_uid, "acct");
    }

    #[test]
    fn a_book_directly_under_a_stub_has_no_account() {
        let sources = [
            raw(
                "system-address-book",
                &BOOK.replace("acct", "local-stub"),
                "",
            ),
            raw(
                "local-stub",
                "[Data Source]\nDisplayName=On This Computer\n",
                "",
            ),
        ];
        let books = address_books(&sources);
        assert_eq!(books[0].account, "");
        assert_eq!(books[0].account_uid, "system-address-book");
    }

    #[test]
    fn a_parent_waiting_for_sign_in_marks_its_books() {
        let sources = [
            raw("book", BOOK, "connected"),
            raw(
                "acct",
                "[Data Source]\nDisplayName=A\n",
                "awaiting-credentials",
            ),
            raw(
                "other",
                &BOOK.replace("acct", "elsewhere"),
                "awaiting-credentials",
            ),
            raw("calm", &BOOK.replace("acct", "elsewhere"), "connected"),
        ];
        let books = address_books(&sources);
        let flag = |uid: &str| books.iter().find(|b| b.uid == uid).unwrap().needs_sign_in;
        assert!(flag("book"));
        assert!(flag("other"));
        assert!(!flag("calm"));
    }

    #[test]
    fn a_parent_loop_ends() {
        let a = "[Data Source]\nDisplayName=A\nParent=b\n\n[Address Book]\nBackendName=local\n";
        let b = "[Data Source]\nDisplayName=B\nParent=a\n";
        let books = address_books(&[raw("a", a, ""), raw("b", b, "")]);
        assert_eq!(books.len(), 1);
    }

    #[test]
    fn a_book_without_a_name_is_listed_by_uid() {
        let sources = [raw(
            "u1",
            "[Data Source]\nDisplayName=\n\n[Address Book]\nBackendName=local\n",
            "",
        )];
        assert_eq!(address_books(&sources)[0].name, "u1");
    }
}
