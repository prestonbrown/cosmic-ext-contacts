//! What the worker thread tells its caller.

/// One address book as the app shows it in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    /// The EDS source UID. Stable across restarts of EDS.
    pub uid: String,
    pub name: String,
    /// The account the book belongs to, such as an email address; empty for books on this computer.
    pub account: String,
    /// The account's source UID, or the book's own when it has no account above it.
    pub account_uid: String,
    pub writable: bool,
    pub status: Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Not opened yet, or its first load has not finished.
    Loading,
    Ready,
    /// The account's credentials are missing or were refused. Cached cards still arrive.
    NeedsSignIn,
    /// Opened, but EDS cannot reach the server.
    Offline,
    /// The book could not be opened or its view could not be started. It is retried.
    Error,
}

/// Why no address book data is flowing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// No session bus to connect to.
    NoBus,
    /// EDS is neither running nor installed as a bus service.
    NotInstalled,
    /// EDS is installed but did not answer in time.
    NotResponding,
    /// EDS went away while in use. The worker reconnects by itself.
    ServiceLost,
}

/// Cards of one book, as vCard text. A batch holds one kind of change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CardBatch {
    pub book: String,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    /// UIDs.
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Data is not flowing. Cards already delivered stay valid.
    Unavailable(Unavailable),
    /// EDS answers. Sent first on every connection, including the first.
    Available,
    BookFound(Book),
    BookChanged(Book),
    /// The book was removed or disabled. No event for it follows.
    BookGone {
        uid: String,
    },
    Cards(CardBatch),
    /// Every card the book held when its view started has been delivered. Sent again after a reconnect.
    FirstLoadFinished {
        book: String,
    },
}
