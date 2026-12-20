#![allow(dead_code)]
pub mod cards;
pub mod edit;
use std::path::PathBuf;

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// The bytes of the fixture whose file name starts with `prefix`.
pub fn load(prefix: &str) -> Vec<u8> {
    let mut found = std::fs::read_dir(fixture_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix));
    let path = found
        .next()
        .unwrap_or_else(|| panic!("no fixture {prefix}"));
    assert!(found.next().is_none(), "two fixtures start with {prefix}");
    std::fs::read(path).unwrap()
}

pub fn card(prefix: &str) -> contacts_core::Card {
    contacts_core::Card::from_bytes(&load(prefix))
}

pub fn all_fixtures() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(fixture_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "vcf"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read(&p).unwrap(),
            )
        })
        .collect();
    v.sort();
    v
}
