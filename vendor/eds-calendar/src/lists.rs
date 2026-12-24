//! Creating, renaming, recoloring and removing task lists through the source registry. A list is a
//! source: a key file the registry stores and tells the other programs about.

use std::collections::HashMap;

use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::client::{Client, Error, SOURCES_NAME, code};
use crate::source::{self, Source};

const SOURCES_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";

/// `data` with `key` in `[section]` set to `value`, or removed when `value` is None. The section is added
/// when missing; every other line stays as it is.
pub fn with_key(data: &str, section: &str, key: &str, value: Option<&str>) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut seen_section = false;
    let mut written = false;
    let flush = |out: &mut Vec<String>, written: &mut bool| {
        if !*written && let Some(v) = value {
            // Before the blank line that ends the section.
            let at = out
                .iter()
                .rposition(|l| !l.trim().is_empty())
                .map_or(out.len(), |i| i + 1);
            out.insert(at, format!("{key}={v}"));
        }
        *written = true;
    };
    for line in data.lines() {
        let t = line.trim();
        if let Some(name) = t.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if inside {
                flush(&mut out, &mut written);
            }
            inside = name == section;
            seen_section |= inside;
            written = false;
            out.push(line.to_string());
            continue;
        }
        if inside && t.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            if let Some(v) = value
                && !written
            {
                out.push(format!("{key}={v}"));
                written = true;
            }
            continue;
        }
        out.push(line.to_string());
    }
    if inside {
        flush(&mut out, &mut written);
    }
    if !seen_section && let Some(v) = value {
        if out.last().is_some_and(|l| !l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(format!("[{section}]"));
        out.push(format!("{key}={v}"));
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The key file of a new task list kept on this computer.
pub fn new_local_list(name: &str, color: Option<&str>) -> String {
    let mut data = format!(
        "[Data Source]\nDisplayName={}\nEnabled=true\nParent=local-stub\n\n[Task List]\nBackendName=local\n",
        one_line(name)
    );
    if let Some(c) = color {
        data = with_key(&data, "Task List", "Color", Some(c));
    }
    data
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Client {
    fn source_path(&self, uid: &str) -> Result<OwnedObjectPath, Error> {
        let om = zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(self.connection())
            .destination(SOURCES_NAME)
            .map_err(code)?
            .path(SOURCES_PATH)
            .map_err(code)?
            .interface("org.freedesktop.DBus.ObjectManager")
            .map_err(code)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .map_err(code)?;
        let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
            om.call("GetManagedObjects", &()).map_err(code)?;
        for (path, ifaces) in objects {
            let uid_of = ifaces
                .get(SOURCE_IFACE)
                .and_then(|p| p.get("UID"))
                .and_then(|v| String::try_from(v.try_clone().ok()?).ok());
            if uid_of.as_deref() == Some(uid) {
                return Ok(path);
            }
        }
        Err(Error("no-such-source".into()))
    }

    fn source_proxy(
        &self,
        path: OwnedObjectPath,
        iface: &'static str,
    ) -> Result<zbus::blocking::Proxy<'static>, Error> {
        zbus::blocking::proxy::Builder::new(self.connection())
            .destination(SOURCES_NAME)
            .map_err(code)?
            .path(path)
            .map_err(code)?
            .interface(iface)
            .map_err(code)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .map_err(code)
    }

    fn edit_source(&self, uid: &str, f: impl FnOnce(&str) -> String) -> Result<(), Error> {
        let path = self.source_path(uid)?;
        let src = self.source_proxy(path.clone(), SOURCE_IFACE)?;
        let data: String = src.get_property("Data").map_err(code)?;
        let new = f(&data);
        if new == data {
            return Ok(());
        }
        self.source_proxy(path, "org.gnome.evolution.dataserver.Source.Writable")?
            .call_method("Write", &(new,))
            .map_err(code)?;
        Ok(())
    }

    /// A new task list on this computer; returns its source UID.
    pub fn create_task_list(&self, name: &str, color: Option<&str>) -> Result<String, Error> {
        let color = color.and_then(source::parse_color);
        let uid = format!(
            "{:x}-{}",
            std::process::id(),
            crate::write::new_uid(chrono::Utc::now())
        );
        let uid = uid.replace('@', "-");
        let data = new_local_list(name, color.as_deref());
        let manager =
            zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(self.connection())
                .destination(SOURCES_NAME)
                .map_err(code)?
                .path(SOURCES_PATH)
                .map_err(code)?
                .interface("org.gnome.evolution.dataserver.SourceManager")
                .map_err(code)?
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build()
                .map_err(code)?;
        let sources: HashMap<String, String> = HashMap::from([(uid.clone(), data)]);
        manager
            .call_method("CreateSources", &(sources,))
            .map_err(code)?;
        Ok(uid)
    }

    /// Sets a task list's display name.
    pub fn rename_task_list(&self, source: &Source, name: &str) -> Result<(), Error> {
        self.edit_source(&source.uid, |d| {
            with_key(d, "Data Source", "DisplayName", Some(&one_line(name)))
        })
    }

    /// Sets a calendar's or task list's color (`#rrggbb`), or clears it, where every program that uses EDS
    /// reads it. Fails when the registry does not let the source be written. The color stays on this
    /// computer: an account's server is not told, and a later color from the server does not replace it.
    pub fn set_color(&self, source: &Source, color: Option<&str>) -> Result<(), Error> {
        let color = color.and_then(source::parse_color);
        self.edit_source(&source.uid, |d| {
            with_key(d, source.kind.section(), "Color", color.as_deref())
        })
    }

    /// [`Client::set_color`] under the name the task list manager uses.
    pub fn set_task_list_color(&self, source: &Source, color: Option<&str>) -> Result<(), Error> {
        self.set_color(source, color)
    }

    /// Removes a task list and its tasks. Fails with an error code when the registry does not allow it.
    pub fn remove_task_list(&self, source: &Source) -> Result<(), Error> {
        let path = self.source_path(&source.uid)?;
        self.source_proxy(path, "org.gnome.evolution.dataserver.Source.Removable")?
            .call_method("Remove", &())
            .map_err(code)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "[Data Source]\nDisplayName=Chores\nEnabled=true\nParent=acct\n\n[Task List]\nBackendName=local\nColor=#f6d32d\nOrder=5\n";

    #[test]
    fn a_key_is_replaced_in_place() {
        let d = with_key(DATA, "Task List", "Color", Some("#112233"));
        assert_eq!(
            d,
            "[Data Source]\nDisplayName=Chores\nEnabled=true\nParent=acct\n\n[Task List]\nBackendName=local\nColor=#112233\nOrder=5\n"
        );
    }

    #[test]
    fn a_missing_key_is_added_to_its_section_before_the_blank_line() {
        let d = with_key(DATA, "Data Source", "Order", Some("3"));
        assert_eq!(
            d,
            "[Data Source]\nDisplayName=Chores\nEnabled=true\nParent=acct\nOrder=3\n\n[Task List]\nBackendName=local\nColor=#f6d32d\nOrder=5\n"
        );
    }

    #[test]
    fn a_key_is_removed_and_the_same_key_in_another_section_stays() {
        let d = with_key(DATA, "Task List", "Order", None);
        assert!(!d.contains("Order=5") && d.contains("Color=#f6d32d"));
        let d = with_key("[A]\nx=1\n[B]\nx=2\n", "B", "x", None);
        assert_eq!(d, "[A]\nx=1\n[B]\n");
    }

    #[test]
    fn a_missing_section_is_added() {
        let d = with_key(
            "[Data Source]\nDisplayName=A\n",
            "Task List",
            "Color",
            Some("#000000"),
        );
        assert_eq!(
            d,
            "[Data Source]\nDisplayName=A\n\n[Task List]\nColor=#000000\n"
        );
    }

    #[test]
    fn a_new_local_list_names_the_local_parent_and_backend() {
        let d = new_local_list("  Home   chores ", Some("#aabbcc"));
        assert_eq!(
            d,
            "[Data Source]\nDisplayName=Home chores\nEnabled=true\nParent=local-stub\n\n[Task List]\nBackendName=local\nColor=#aabbcc\n"
        );
    }
}
