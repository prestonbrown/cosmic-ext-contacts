//! Every D-Bus call the crate makes goes through [`call`] or [`write_call`]. `call` has a time limit and
//! a read-only list of method names; nothing that writes is on it. The only writes are the three card
//! calls of [`write_call`], which always pass the fail-on-conflict flag: no caller can choose a flag, so
//! the flags that overwrite the server (0) or silently drop the edit (4) cannot be sent.

use std::time::Duration;

use async_io::Timer;
use futures_lite::future;
use zbus::zvariant::DynamicType;
use zbus::{Connection, Message};

/// The method names this crate may call. Reading, opening, closing and asking a book to resync.
pub(crate) const READ_ONLY_CALLS: &[&str] = &[
    // org.freedesktop.DBus
    "ListNames",
    "ListActivatableNames",
    "GetNameOwner",
    // Properties
    "Get",
    // The source registry
    "GetManagedObjects",
    // The address book factory, a book and a view
    "OpenAddressBook",
    "Open",
    "Close",
    "Refresh",
    "GetContact",
    "GetView",
    "SetFlags",
    "Start",
    "Stop",
];

pub(crate) const DBUS: (&str, &str, &str) = (
    "org.freedesktop.DBus",
    "/org/freedesktop/DBus",
    "org.freedesktop.DBus",
);

/// Why a call produced no answer. Carries a code, never EDS's own text, which can name a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
    Timeout,
    /// A D-Bus error name or a short word for a local failure.
    Code(String),
}

impl Failure {
    pub(crate) fn code(&self) -> String {
        match self {
            Failure::Timeout => "timeout".into(),
            Failure::Code(c) => c.clone(),
        }
    }
}

impl From<zbus::Error> for Failure {
    fn from(e: zbus::Error) -> Self {
        Failure::Code(error_code(&e))
    }
}

/// The error's type as a short code. D-Bus error names are fixed identifiers; their messages are dropped.
pub(crate) fn error_code(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, _, _) => sanitize(name.as_str()),
        zbus::Error::InputOutput(_) => "io".into(),
        zbus::Error::Address(_) => "address".into(),
        zbus::Error::NameTaken => "name-taken".into(),
        zbus::Error::Unsupported => "unsupported".into(),
        zbus::Error::FDO(f) => sanitize(&format!("fdo.{}", fdo_name(f))),
        zbus::Error::Variant(_) | zbus::Error::InvalidReply | zbus::Error::InterfaceNotFound => {
            "decode".into()
        }
        _ => "other".into(),
    }
}

fn fdo_name(f: &zbus::fdo::Error) -> String {
    format!("{f:?}")
        .split(['(', ' '])
        .next()
        .unwrap_or("")
        .to_string()
}

/// Keeps what an error name may legitimately contain, and at most 96 characters.
pub(crate) fn sanitize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(96)
        .collect()
}

pub(crate) async fn with_timeout<T>(
    limit: Duration,
    fut: impl std::future::Future<Output = T>,
) -> Result<T, Failure> {
    future::or(async { Ok(fut.await) }, async {
        Timer::after(limit).await;
        Err(Failure::Timeout)
    })
    .await
}

pub(crate) async fn call<B>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    member: &str,
    body: &B,
    limit: Duration,
) -> Result<Message, Failure>
where
    B: serde::ser::Serialize + DynamicType,
{
    assert!(
        READ_ONLY_CALLS.contains(&member),
        "{member} is not a read-only call"
    );
    let reply = with_timeout(
        limit,
        conn.call_method(Some(dest), path, Some(iface), member, body),
    )
    .await??;
    Ok(reply)
}

/// The flag that makes EDS refuse a write when the server's card is newer than the one we hold.
const FAIL_ON_CONFLICT: u32 = 1;

/// A card write. The cards go one at a time.
pub(crate) enum CardWrite<'a> {
    Create(&'a str),
    Modify(&'a str),
    /// By UID.
    Remove(&'a str),
}

pub(crate) async fn write_call(
    conn: &Connection,
    dest: &str,
    path: &str,
    write: CardWrite<'_>,
    limit: Duration,
) -> Result<(), Failure> {
    let (member, item) = match write {
        CardWrite::Create(c) => ("CreateContacts", c),
        CardWrite::Modify(c) => ("ModifyContacts", c),
        CardWrite::Remove(u) => ("RemoveContacts", u),
    };
    with_timeout(
        limit,
        conn.call_method(
            Some(dest),
            path,
            Some("org.gnome.evolution.dataserver.AddressBook"),
            member,
            &(vec![item], FAIL_ON_CONFLICT),
        ),
    )
    .await??;
    Ok(())
}

/// A property of an object, with the answer decoded as `T`.
pub(crate) async fn get_property<T>(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    limit: Duration,
) -> Result<T, Failure>
where
    T: TryFrom<zbus::zvariant::OwnedValue>,
{
    let reply = call(
        conn,
        dest,
        path,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(iface, name),
        limit,
    )
    .await?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize()?;
    T::try_from(value).map_err(|_| Failure::Code("decode".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_that_writes_is_on_the_list() {
        // The write calls are not reachable through `call`.
        for write in [
            "CreateContacts",
            "ModifyContacts",
            "RemoveContacts",
            "RemoveContactsByUid",
            "Remove",
            "Set",
            "SetAll",
            "Authenticate",
            "Write",
            "Delete",
            "CreateObjects",
        ] {
            assert!(!READ_ONLY_CALLS.contains(&write), "{write}");
        }
    }

    #[test]
    fn error_names_are_cut_to_safe_characters() {
        assert_eq!(
            sanitize("org.gtk.GDBus.UnmappedGError.Quark._e_2dbook.Code5"),
            "org.gtk.GDBus.UnmappedGError.Quark._e_2dbook.Code5"
        );
        assert_eq!(sanitize("a b/c:d\"e"), "abcde");
        assert_eq!(sanitize(&"x".repeat(500)).len(), 96);
    }

    #[test]
    fn a_slow_future_times_out() {
        let r = async_io::block_on(with_timeout(Duration::from_millis(30), async {
            Timer::after(Duration::from_secs(30)).await;
        }));
        assert_eq!(r, Err(Failure::Timeout));
        let r = async_io::block_on(with_timeout(Duration::from_secs(5), async { 7 }));
        assert_eq!(r, Ok(7));
    }
}
