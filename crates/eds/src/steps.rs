//! The save and delete steps as pure state machines.
//!
//! A job is given the results of calls and answers with the next call to make or the final outcome.
//! It does no I/O, so every row of the design's tables is a unit test. The worker (`writer.rs`) makes the
//! calls. Whether an edit "is there" is decided by a comparison the caller supplies.

use std::sync::Arc;

/// `(intended, stored)`: true when every change in `intended` is present in `stored`.
pub type Matcher = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

/// How a save ended. Every variant except `Saved` means the draft stays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The server (or the local book) has the edit.
    Saved { card: String },
    /// EDS holds the edit and has not sent it yet, usually because the book is offline.
    WaitingToSync { card: String },
    /// A clean refresh finished and the server still does not have the edit. For a new card
    /// `local_copy_removed` tells whether EDS's own copy was removed so that it stops blocking the book's
    /// sync; the caller keeps the draft either way.
    RefusedByServer {
        card: String,
        local_copy_removed: bool,
    },
    /// The card changed on the server and the edit is not in it. `newer` is the server's card.
    ReplacedByNewer { newer: String },
    /// The card is gone.
    DeletedElsewhere,
    /// Nothing was written. `reason` is a short code.
    NotSaved { reason: String },
    /// The card changed after editing began, so nothing was written. `newer` is the card to merge with.
    Changed { newer: String },
    /// The calls were made but the card could not be read back. Verify again later.
    Unknown { reason: String },
    /// EDS's copy was removed and creating the card again did not leave it anywhere: the card is in neither
    /// EDS nor (as far as can be told) on the server, and the draft is the only copy. `reason` is a short code.
    DraftOnly { reason: String },
    /// The worker stopped first. The edit may or may not have been written; verify at the next start.
    Interrupted,
}

/// How a delete ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    /// The card was not there to begin with.
    AlreadyGone,
    /// The card changed since the user saw it; nothing was removed. `newer` is the card now.
    Changed {
        newer: String,
    },
    /// The book is offline, so a delete would be queued. Deletes are never queued.
    Offline,
    Failed {
        reason: String,
    },
    Interrupted,
}

/// What the worker found out about a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refreshed {
    /// The design's clean refresh (see [`is_clean`]).
    pub clean: bool,
    pub online: bool,
    /// Not clean only because the server refused uploads (see [`is_put_refusal`]): the book is online and
    /// connected, and every error signal was such a refusal. It does not say which card.
    pub rejected: bool,
}

impl Refreshed {
    /// True when the refresh reached the server and the server's answer about unsent cards is final.
    pub fn settled(&self) -> bool {
        self.clean || self.rejected
    }
}

/// What the worker saw during one `Refresh` call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RefreshWatch {
    /// A view sent `Progress` with an empty message.
    pub progress_empty: bool,
    /// How many `Error` signals the book sent.
    pub errors: u32,
    /// How many of them were a refused upload ([`is_put_refusal`]).
    pub rejections: u32,
}

/// The design's clean refresh: `Refresh` returned, a view sent an empty `Progress`, the book sent no
/// `Error`, `Online` is true and the source is `connected`.
pub fn is_clean(returned: bool, watch: RefreshWatch, online: bool, connection: &str) -> bool {
    returned && watch.progress_empty && watch.errors == 0 && online && connection == "connected"
}

impl RefreshWatch {
    /// Counts one `Error` signal and whether its text is a refused upload.
    pub fn record_error(&mut self, text: Option<&str>) {
        self.errors += 1;
        self.rejections += u32::from(text.is_some_and(is_put_refusal));
    }
}

/// The text of an `Error` signal that says an upload got 400, 413, 415, 422 or 412: "Failed to put data: HTTP
/// error code 400". Any other text, in any language, is not one. These start the ask-alone path for a queued
/// card; only the four refusal statuses of [`is_refusal_code`] make an answer "refused".
pub fn is_put_refusal(text: &str) -> bool {
    if !text.contains("Failed to put data") {
        return false;
    }
    let Some((_, tail)) = text.split_once("HTTP error code ") else {
        return false;
    };
    let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
    // 412 is also what a server says when it already has the card. It only starts the ask-alone path.
    digits
        .parse()
        .ok()
        .is_some_and(|n| is_refusal_status(n) || n == 412)
}

fn is_refusal_status(status: u16) -> bool {
    matches!(status, 400 | 413 | 415 | 422)
}

/// True when the D-Bus error name of a create call carries a refusal status: the call's own answer, whatever
/// the language. The name ends in `soup_2dsession_2derror_2dquark.Code400`.
pub fn is_refusal_code(code: &str) -> bool {
    code.split_once("soup_2dsession_2derror_2dquark.Code")
        .and_then(|(_, n)| n.parse().ok())
        .is_some_and(is_refusal_status)
}

/// True when the D-Bus error name of a write call says EDS refused it as not permitted (the book is read-only
/// for this account): `E_CLIENT_ERROR_PERMISSION_DENIED`, code 8 of the client error domain.
pub fn is_permission_denied(code: &str) -> bool {
    code.split_once("e_2dclient_2derror_2dquark.Code")
        .is_some_and(|(_, n)| n == "8")
}

/// True for errors that mean the book or EDS is going away or coming back, where waiting can help.
pub fn is_transient(code: &str) -> bool {
    code == "io"
        || code == "timeout"
        || [
            "ServiceUnknown",
            "NoReply",
            "Disconnected",
            "UnknownObject",
            "UnknownMethod",
            "UnknownInterface",
            "NameHasNoOwner",
        ]
        .iter()
        .any(|t| code.contains(t))
}

/// True when the D-Bus error name of a write call says the book's server could not be reached: a network error of
/// `GIOErrorEnum`, a failed name lookup, or a gateway's 502, 503 or 504.
pub fn is_unreachable(code: &str) -> bool {
    let number = |domain: &str| {
        let (_, n) = code.split_once(domain)?;
        n.parse::<u16>().ok()
    };
    // Timed out, host not found, cut off half way, unreachable, refused, the proxy errors, closed, not connected.
    number("g_2dio_2derror_2dquark.Code").is_some_and(|n| matches!(n, 24 | 28 | 34 | 37..=45))
        || number("g_2dresolver_2derror_2dquark.Code").is_some()
        || number("soup_2dsession_2derror_2dquark.Code").is_some_and(|n| matches!(n, 502..=504))
}

/// The refresh was not clean only because the server refused uploads.
pub fn is_rejected(returned: bool, watch: RefreshWatch, online: bool, connection: &str) -> bool {
    returned
        && watch.progress_empty
        && watch.errors > 0
        && watch.errors == watch.rejections
        && online
        && connection == "connected"
}

/// The next step of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action<O> {
    /// Read the card again.
    Read,
    Create(String),
    Modify(String),
    /// Remove a card by UID.
    Remove(String),
    Refresh,
    /// Read the book's `Online` property.
    Online,
    Done(O),
}

/// The result of the last action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `Ok(None)`: no such card.
    Card(Result<Option<String>, String>),
    /// The reply to a write call; `Err` holds a short code.
    Replied(Result<(), String>),
    Refreshed(Refreshed),
    Online(bool),
}

/// Every property line of a card, unfolded, with its parameters sorted, and the lines ordered by property
/// name. Lines of one property keep their order: it is the order of phone numbers or addresses. EDS
/// reorders parameters between the view and a direct read, so two texts of one card can differ. What EDS
/// computes itself is left out, because the view and a direct read disagree on it: the `X-EVOLUTION-FILE-AS`
/// line and the `X-EVOLUTION-E164` parameter of phone numbers.
fn canonical(card: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in card.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(more) = raw.strip_prefix([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push_str(more);
            }
        } else if !raw.is_empty() {
            lines.push(raw.to_string());
        }
    }
    lines.retain(|l| !property_name(l).eq_ignore_ascii_case("X-EVOLUTION-FILE-AS"));
    for l in &mut lines {
        if let Some((head, value)) = l.split_once(':') {
            let mut parts = head.split(';');
            let name = parts.next().unwrap_or("").to_ascii_uppercase();
            let mut params: Vec<&str> = parts
                .filter(|p| !p.to_ascii_uppercase().starts_with("X-EVOLUTION-E164="))
                .collect();
            params.sort_unstable();
            let mut out = name;
            for p in params {
                out.push(';');
                out.push_str(p);
            }
            out.push(':');
            out.push_str(value);
            *l = out;
        }
    }
    lines.sort_by(|a, b| property_name(a).cmp(property_name(b)));
    lines
}

fn property_name(line: &str) -> &str {
    line.split([';', ':']).next().unwrap_or("")
}

/// True when the two texts are one card, apart from the order of lines and parameters.
pub fn same_card(a: &str, b: &str) -> bool {
    canonical(a) == canonical(b)
}

/// The value of the `X-EVOLUTION-WEBDAV-ETAG` line, which EDS puts on cards of CardDAV books. Folded
/// continuation lines are joined.
pub fn etag_of(card: &str) -> Option<String> {
    let mut lines = card
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .peekable();
    while let Some(line) = lines.next() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.rsplit('.').next().unwrap_or("");
        let name = name.split(';').next().unwrap_or("");
        if !name.eq_ignore_ascii_case("X-EVOLUTION-WEBDAV-ETAG") {
            continue;
        }
        let mut value = value.to_string();
        while let Some(more) = lines.peek().and_then(|l| l.strip_prefix([' ', '\t'])) {
            value.push_str(more);
            lines.next();
        }
        return Some(value.trim().to_string());
    }
    None
}

/// The card without its `X-EVOLUTION-WEBDAV-ETAG` line and that line's folded continuation lines.
pub fn without_etag(card: &str) -> String {
    let mut out = String::with_capacity(card.len());
    let mut skipping = false;
    for raw in card.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        if skipping && line.starts_with([' ', '\t']) {
            continue;
        }
        skipping = false;
        let is_etag = line.split_once(':').is_some_and(|(name, _)| {
            let name = name.rsplit('.').next().unwrap_or("");
            name.split(';')
                .next()
                .unwrap_or("")
                .eq_ignore_ascii_case("X-EVOLUTION-WEBDAV-ETAG")
        });
        if is_etag {
            skipping = true;
        } else {
            out.push_str(raw);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    ReadFirst,
    Writing,
    ReadBack,
    Settling(String),
    ReadSettled,
    /// Removing EDS's queued copy of a new card; holds that copy.
    RemovingQueued(String),
    /// Creating the card again while online; holds the queued copy that was removed.
    Recreating(String),
    RecreateRefresh(String),
    RecreateRead(String),
    CutOffRefresh,
    CutOffRead,
    ProbeRefresh,
    ProbeRead,
}

/// What a card read back says about the edit.
enum Verdict {
    Missing,
    /// The ETag changed and the edit is there.
    Saved,
    /// The ETag changed and the edit is not there.
    Replaced,
    /// The ETag did not change and the edit is there.
    SameWithEdit,
    /// The ETag did not change and the edit is not there.
    SameWithout,
}

/// Saving one card: a new one (`original` is None) or a changed one.
pub struct SaveJob {
    original: Option<String>,
    edited: String,
    uid: String,
    remote: bool,
    matcher: Matcher,
    sent_etag: Option<String>,
    error: Option<String>,
    /// What the last refresh found.
    refreshed: Refreshed,
    phase: Phase,
}

impl SaveJob {
    /// The first action. `remote` is true for books on a server. A save of an existing card begins with
    /// a read so that a change since editing began is found before anything is written.
    pub fn start(
        original: Option<String>,
        edited: String,
        uid: String,
        remote: bool,
        matcher: Matcher,
    ) -> (SaveJob, Action<SaveOutcome>) {
        // A new card never carries an ETag: a server that hashes content would hand the same one back.
        let edited = if original.is_none() {
            without_etag(&edited)
        } else {
            edited
        };
        let sent_etag = etag_of(&edited);
        let existing = original.is_some();
        let job = SaveJob {
            original,
            edited: edited.clone(),
            uid,
            remote,
            matcher,
            sent_etag,
            error: None,
            refreshed: Refreshed {
                clean: false,
                online: false,
                rejected: false,
            },
            phase: if existing {
                Phase::ReadFirst
            } else {
                Phase::Writing
            },
        };
        let first = if existing {
            Action::Read
        } else {
            Action::Create(edited)
        };
        (job, first)
    }

    /// Reads back a save made earlier and decides again; nothing is written. Used for a card that was
    /// waiting to sync.
    pub fn verify(
        original: Option<String>,
        edited: String,
        uid: String,
        remote: bool,
        matcher: Matcher,
    ) -> (SaveJob, Action<SaveOutcome>) {
        let (mut job, _) = SaveJob::start(original, edited, uid, remote, matcher);
        job.phase = Phase::ReadBack;
        (job, Action::Read)
    }

    fn is_original(&self, card: &str) -> bool {
        self.original.as_deref().is_some_and(|o| same_card(o, card))
    }

    fn is_new(&self) -> bool {
        self.original.is_none()
    }

    /// True when the card carries a different ETag than the one sent. A server book's card without any ETag
    /// is not proof of the server.
    fn etag_changed(&self, card: &str) -> bool {
        let etag = etag_of(card);
        if self.remote && etag.is_none() {
            return false;
        }
        etag != self.sent_etag
    }

    fn verdict(&self, found: Option<&str>) -> Verdict {
        let Some(card) = found else {
            return Verdict::Missing;
        };
        let changed = self.etag_changed(card);
        let present = (self.matcher)(&self.edited, card);
        match (changed, present) {
            (true, true) => Verdict::Saved,
            (true, false) => Verdict::Replaced,
            (false, true) => Verdict::SameWithEdit,
            (false, false) => Verdict::SameWithout,
        }
    }

    fn unknown(&self) -> SaveOutcome {
        SaveOutcome::Unknown {
            reason: self
                .error
                .clone()
                .unwrap_or_else(|| "not-confirmed".to_string()),
        }
    }

    /// The card after it was removed from EDS's queue and created again online.
    fn after_recreate(&mut self, found: Result<Option<String>, String>) -> Action<SaveOutcome> {
        use Action::*;
        match found {
            Ok(Some(now)) => Done(self.found_after_cut_off(now)),
            // A call cut off by a transient error may still arrive; only an answered status leaves the draft
            // as the only copy.
            Ok(None) if self.error.as_deref().is_some_and(is_transient) => Done(self.unknown()),
            Ok(None) => Done(SaveOutcome::DraftOnly {
                reason: self
                    .error
                    .clone()
                    .unwrap_or_else(|| "not-created".to_string()),
            }),
            Err(reason) => Done(SaveOutcome::Unknown { reason }),
        }
    }

    /// A new card found after a create whose reply is not trusted: the same verdict as a read-back.
    fn found_after_cut_off(&self, now: String) -> SaveOutcome {
        match self.verdict(Some(&now)) {
            Verdict::Saved => SaveOutcome::Saved { card: now },
            Verdict::Replaced => SaveOutcome::ReplacedByNewer { newer: now },
            Verdict::SameWithEdit => SaveOutcome::WaitingToSync { card: now },
            Verdict::Missing | Verdict::SameWithout => self.unknown(),
        }
    }

    fn not_saved(&self) -> SaveOutcome {
        SaveOutcome::NotSaved {
            reason: self
                .error
                .clone()
                .unwrap_or_else(|| "not-written".to_string()),
        }
    }

    pub fn step(&mut self, input: Input) -> Action<SaveOutcome> {
        use Action::*;
        match (self.phase.clone(), input) {
            (Phase::ReadFirst, Input::Card(Err(reason))) => Done(SaveOutcome::NotSaved { reason }),
            (Phase::ReadFirst, Input::Card(Ok(None))) => Done(SaveOutcome::DeletedElsewhere),
            (Phase::ReadFirst, Input::Card(Ok(Some(now)))) => {
                if !self.is_original(&now) {
                    Done(SaveOutcome::Changed { newer: now })
                } else if same_card(&now, &self.edited) {
                    Done(SaveOutcome::Saved { card: now })
                } else {
                    self.phase = Phase::Writing;
                    Modify(self.edited.clone())
                }
            }
            (Phase::Writing, Input::Replied(r)) => {
                self.error = r.err();
                self.phase = Phase::ReadBack;
                Read
            }
            (Phase::ReadBack, Input::Card(Err(reason))) => Done(SaveOutcome::Unknown { reason }),
            (Phase::ReadBack, Input::Card(Ok(found))) => self.read_back(found),
            (Phase::Settling(card), Input::Refreshed(r)) => {
                self.refreshed = r;
                if r.settled() {
                    self.phase = Phase::ReadSettled;
                    Read
                } else {
                    Done(SaveOutcome::WaitingToSync { card })
                }
            }
            (Phase::ReadSettled, Input::Card(Err(reason))) => Done(SaveOutcome::Unknown { reason }),
            (Phase::ReadSettled, Input::Card(Ok(found))) => self.after_clean_refresh(found),
            (Phase::RemovingQueued(card), Input::Replied(Err(_))) => {
                Done(SaveOutcome::WaitingToSync { card })
            }
            (Phase::RemovingQueued(card), Input::Replied(Ok(()))) => {
                self.phase = Phase::Recreating(card);
                Create(self.edited.clone())
            }
            (Phase::Recreating(card), Input::Replied(Ok(()))) => {
                self.error = None;
                self.phase = Phase::RecreateRead(card);
                Read
            }
            (Phase::Recreating(card), Input::Replied(Err(code))) => {
                if is_refusal_code(&code) {
                    Done(SaveOutcome::RefusedByServer {
                        card,
                        local_copy_removed: true,
                    })
                } else {
                    self.error = Some(code);
                    self.phase = Phase::RecreateRefresh(card);
                    Refresh
                }
            }
            (Phase::RecreateRefresh(card), Input::Refreshed(_)) => {
                self.phase = Phase::RecreateRead(card);
                Read
            }
            (Phase::RecreateRead(_), Input::Card(found)) => self.after_recreate(found),
            (Phase::CutOffRefresh, Input::Refreshed(r)) => {
                self.refreshed = r;
                self.phase = Phase::CutOffRead;
                Read
            }
            (Phase::CutOffRead, Input::Card(Ok(Some(now)))) => Done(self.found_after_cut_off(now)),
            // Even after a clean refresh: the request may still be on its way to the server.
            (Phase::CutOffRead, Input::Card(Ok(None))) => Done(self.unknown()),
            (Phase::CutOffRead, Input::Card(Err(reason))) => Done(SaveOutcome::Unknown { reason }),
            (Phase::ProbeRefresh, Input::Refreshed(r)) => {
                if r.clean {
                    self.phase = Phase::ProbeRead;
                    Read
                } else if self.error.as_deref().is_some_and(is_transient) {
                    Done(self.unknown())
                } else {
                    Done(self.not_saved())
                }
            }
            (Phase::ProbeRead, Input::Card(Ok(Some(now)))) => {
                if self.etag_changed(&now) && (self.matcher)(&self.edited, &now) {
                    Done(SaveOutcome::Saved { card: now })
                } else if !self.is_original(&now) {
                    Done(SaveOutcome::Changed { newer: now })
                } else {
                    Done(self.not_saved())
                }
            }
            (Phase::ProbeRead, Input::Card(Ok(None))) => Done(SaveOutcome::DeletedElsewhere),
            (Phase::ProbeRead, Input::Card(Err(_))) => Done(self.not_saved()),
            (phase, input) => unreachable!("input {input:?} in phase {phase:?}"),
        }
    }

    fn read_back(&mut self, found: Option<String>) -> Action<SaveOutcome> {
        use Action::*;
        match self.verdict(found.as_deref()) {
            // The call was cut off: the upload may still have happened.
            Verdict::Missing
                if self.is_new()
                    && self.remote
                    && self.error.as_deref().is_some_and(is_transient) =>
            {
                self.phase = Phase::CutOffRefresh;
                Refresh
            }
            Verdict::Missing if self.is_new() => Done(self.not_saved()),
            Verdict::Missing => Done(SaveOutcome::DeletedElsewhere),
            Verdict::Saved => Done(SaveOutcome::Saved {
                card: found.unwrap_or_default(),
            }),
            Verdict::Replaced => Done(SaveOutcome::ReplacedByNewer {
                newer: found.unwrap_or_default(),
            }),
            Verdict::SameWithEdit if !self.remote => Done(SaveOutcome::Saved {
                card: found.unwrap_or_default(),
            }),
            Verdict::SameWithEdit => {
                self.phase = Phase::Settling(found.unwrap_or_default());
                Refresh
            }
            // A refused call leaves the server's newer card unseen until a refresh brings it.
            Verdict::SameWithout if self.remote && self.error.is_some() => {
                self.phase = Phase::ProbeRefresh;
                Refresh
            }
            Verdict::SameWithout => Done(self.not_saved()),
        }
    }

    fn after_clean_refresh(&mut self, found: Option<String>) -> Action<SaveOutcome> {
        use Action::*;
        match self.verdict(found.as_deref()) {
            Verdict::Missing if self.is_new() => Done(self.not_saved()),
            Verdict::Missing => Done(SaveOutcome::DeletedElsewhere),
            Verdict::Saved => Done(SaveOutcome::Saved {
                card: found.unwrap_or_default(),
            }),
            Verdict::Replaced => Done(SaveOutcome::ReplacedByNewer {
                newer: found.unwrap_or_default(),
            }),
            // Only a queued card that has no ETag is asked about alone. The refusal in the refresh does not say
            // which card it is about, so the card is removed and created again, and the answer is its own.
            Verdict::SameWithEdit
                if self.is_new() && self.refreshed.rejected && !self.refreshed.clean =>
            {
                // Same ETag as the one sent (none) means the card has no ETag line, so it was never uploaded.
                let card = found.unwrap_or_default();
                self.phase = Phase::RemovingQueued(card);
                Remove(self.uid.clone())
            }
            Verdict::SameWithEdit if self.is_new() => Done(SaveOutcome::WaitingToSync {
                card: found.unwrap_or_default(),
            }),
            Verdict::SameWithEdit if self.refreshed.clean => Done(SaveOutcome::RefusedByServer {
                card: found.unwrap_or_default(),
                local_copy_removed: false,
            }),
            Verdict::SameWithEdit => Done(SaveOutcome::WaitingToSync {
                card: found.unwrap_or_default(),
            }),
            Verdict::SameWithout => Done(self.not_saved()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DeletePhase {
    PreRefresh,
    ReadFirst,
    Removing,
    ReadAfter,
    CheckOnline,
}

/// Deleting one card the user has seen. Never queued: a remote book is refreshed first and must be
/// online; the card must still be the one the user saw.
pub struct DeleteJob {
    seen: String,
    uid: String,
    remote: bool,
    error: Option<String>,
    phase: DeletePhase,
}

impl DeleteJob {
    pub fn start(seen: String, uid: String, remote: bool) -> (DeleteJob, Action<DeleteOutcome>) {
        let job = DeleteJob {
            seen,
            uid,
            remote,
            error: None,
            phase: if remote {
                DeletePhase::PreRefresh
            } else {
                DeletePhase::ReadFirst
            },
        };
        let first = if remote {
            Action::Refresh
        } else {
            Action::Read
        };
        (job, first)
    }

    /// True when `now` is the card the user saw. CardDAV cards are compared by ETag.
    fn unchanged(&self, now: &str) -> bool {
        match (etag_of(&self.seen), etag_of(now)) {
            (Some(a), Some(b)) if self.remote => a == b,
            _ => same_card(&self.seen, now),
        }
    }

    pub fn step(&mut self, input: Input) -> Action<DeleteOutcome> {
        use Action::*;
        let failed = |reason: String| Done(DeleteOutcome::Failed { reason });
        match (self.phase.clone(), input) {
            (DeletePhase::PreRefresh, Input::Refreshed(r)) => {
                if r.clean {
                    self.phase = DeletePhase::ReadFirst;
                    Read
                } else if !r.online {
                    Done(DeleteOutcome::Offline)
                } else {
                    failed("not-synced".into())
                }
            }
            (DeletePhase::ReadFirst, Input::Card(Err(reason))) => failed(reason),
            (DeletePhase::ReadFirst, Input::Card(Ok(None))) => Done(DeleteOutcome::AlreadyGone),
            (DeletePhase::ReadFirst, Input::Card(Ok(Some(now)))) => {
                if self.unchanged(&now) {
                    self.phase = DeletePhase::Removing;
                    Remove(self.uid.clone())
                } else {
                    Done(DeleteOutcome::Changed { newer: now })
                }
            }
            (DeletePhase::Removing, Input::Replied(r)) => {
                self.error = r.err();
                self.phase = DeletePhase::ReadAfter;
                Read
            }
            // A book that went offline in between only queued the removal.
            (DeletePhase::ReadAfter, Input::Card(Ok(None))) if self.remote => {
                self.phase = DeletePhase::CheckOnline;
                Online
            }
            (DeletePhase::ReadAfter, Input::Card(Ok(None))) => Done(DeleteOutcome::Deleted),
            (DeletePhase::CheckOnline, Input::Online(true)) => Done(DeleteOutcome::Deleted),
            (DeletePhase::CheckOnline, Input::Online(false)) => failed("went-offline".into()),
            (DeletePhase::ReadAfter, Input::Card(Ok(Some(_)))) => failed(
                self.error
                    .clone()
                    .unwrap_or_else(|| "still-there".to_string()),
            ),
            (DeletePhase::ReadAfter, Input::Card(Err(reason))) => failed(reason),
            (phase, input) => unreachable!("input {input:?} in phase {phase:?}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_cannot_be_reached_is_told_from_one_that_refuses() {
        let gio =
            |n: u16| format!("org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark.Code{n}");
        let soup = |n: u16| {
            format!(
                "org.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code{n}"
            )
        };
        // Connection refused, network unreachable, timed out.
        assert!([39, 38, 24].iter().all(|n| is_unreachable(&gio(*n))));
        // No space, permission denied, canceled.
        assert!(![12, 14, 19].iter().any(|n| is_unreachable(&gio(*n))));
        assert!(is_unreachable(&soup(503)));
        assert!(!is_unreachable(&soup(400)) && !is_unreachable(&soup(403)));
        assert!(!is_unreachable("timeout"));
    }

    const ETAG: &str = "X-EVOLUTION-WEBDAV-ETAG:";

    fn card(etag: Option<&str>, phone: &str) -> String {
        let mut c = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Sample\r\n");
        c.push_str(&format!("TEL:{phone}\r\n"));
        if let Some(e) = etag {
            c.push_str(&format!("{ETAG}{e}\r\n"));
        }
        c.push_str("END:VCARD\r\n");
        c
    }

    /// Strict and simple: the stored card holds every line of the intended one, apart from the ETag.
    fn strict() -> Matcher {
        Arc::new(|intended: &str, stored: &str| {
            intended
                .lines()
                .filter(|l| !l.starts_with(ETAG))
                .all(|l| stored.lines().any(|s| s == l))
        })
    }

    fn modify(remote: bool) -> (SaveJob, Action<SaveOutcome>) {
        SaveJob::start(
            Some(card(Some("v1"), "111")),
            card(Some("v1"), "222"),
            "u1".into(),
            remote,
            strict(),
        )
    }

    /// Drives a modify to the read-back with the given reply and read.
    fn to_read_back(job: &mut SaveJob, reply: Result<(), String>) {
        assert_eq!(
            job.step(Input::Card(Ok(Some(card(Some("v1"), "111"))))),
            Action::Modify(card(Some("v1"), "222"))
        );
        assert_eq!(job.step(Input::Replied(reply)), Action::Read);
    }

    fn clean() -> Input {
        Input::Refreshed(Refreshed {
            clean: true,
            online: true,
            rejected: false,
        })
    }

    fn unclean() -> Input {
        Input::Refreshed(Refreshed {
            clean: false,
            online: false,
            rejected: false,
        })
    }

    fn found(c: String) -> Input {
        Input::Card(Ok(Some(c)))
    }

    fn done(a: Action<SaveOutcome>) -> SaveOutcome {
        match a {
            Action::Done(o) => o,
            other => panic!("not finished: {other:?}"),
        }
    }

    #[test]
    fn a_save_starts_with_a_read_and_a_create_with_the_create() {
        let (_, a) = modify(true);
        assert_eq!(a, Action::Read);
        let (_, a) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        assert_eq!(a, Action::Create(card(None, "222")));
    }

    #[test]
    fn etag_differs_and_edit_is_there_is_saved() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let now = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn the_reply_is_not_trusted_an_error_with_the_edit_there_is_saved() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("timeout".into()));
        let now = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn the_reply_is_not_trusted_ok_without_the_edit_is_not_saved() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        assert_eq!(
            done(j.step(found(card(Some("v1"), "111")))),
            SaveOutcome::NotSaved {
                reason: "not-written".into()
            }
        );
    }

    #[test]
    fn same_etag_with_the_edit_waits_to_sync_when_the_refresh_is_not_clean() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let mine = card(Some("v1"), "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(
            done(j.step(unclean())),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    #[test]
    fn same_etag_with_the_edit_after_a_clean_refresh_is_refused_by_the_server() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let mine = card(Some("v1"), "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        assert_eq!(
            done(j.step(found(mine.clone()))),
            SaveOutcome::RefusedByServer {
                card: mine,
                local_copy_removed: false
            }
        );
    }

    #[test]
    fn the_edit_reaching_the_server_during_the_refresh_is_saved() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        assert_eq!(j.step(found(card(Some("v1"), "222"))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        let sent = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(sent.clone()))),
            SaveOutcome::Saved { card: sent }
        );
    }

    #[test]
    fn a_queued_edit_that_lost_is_replaced_by_the_newer_version() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let theirs = card(Some("v9"), "999");
        assert_eq!(
            done(j.step(found(theirs.clone()))),
            SaveOutcome::ReplacedByNewer { newer: theirs }
        );
    }

    #[test]
    fn a_queued_edit_that_lost_after_a_refresh_is_replaced_by_the_newer_version() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        assert_eq!(j.step(found(card(Some("v1"), "222"))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        let theirs = card(Some("v9"), "999");
        assert_eq!(
            done(j.step(found(theirs.clone()))),
            SaveOutcome::ReplacedByNewer { newer: theirs }
        );
    }

    #[test]
    fn a_missing_card_after_the_save_is_deleted_elsewhere() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::DeletedElsewhere
        );
    }

    #[test]
    fn a_card_missing_before_the_save_is_deleted_elsewhere_and_nothing_is_sent() {
        let (mut j, _) = modify(true);
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::DeletedElsewhere
        );
    }

    #[test]
    fn a_card_that_changed_since_editing_began_goes_back_for_a_merge() {
        let (mut j, _) = modify(true);
        let newer = card(Some("v2"), "333");
        assert_eq!(
            done(j.step(found(newer.clone()))),
            SaveOutcome::Changed { newer }
        );
    }

    #[test]
    fn a_refused_call_with_a_newer_server_card_is_a_change_not_a_failure() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("out-of-sync".into()));
        assert_eq!(j.step(found(card(Some("v1"), "111"))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        let newer = card(Some("v2"), "333");
        assert_eq!(
            done(j.step(found(newer.clone()))),
            SaveOutcome::Changed { newer }
        );
    }

    #[test]
    fn a_call_that_failed_but_reached_the_server_is_saved_once_a_refresh_shows_it() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("no-reply".into()));
        assert_eq!(j.step(found(card(Some("v1"), "111"))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        let now = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn permission_denied_is_the_client_error_code_eds_sends_for_a_read_only_book() {
        assert!(is_permission_denied(
            "org.gtk.GDBus.UnmappedGError.Quark._e_2dclient_2derror_2dquark.Code8"
        ));
        for other in [
            "org.gtk.GDBus.UnmappedGError.Quark._e_2dclient_2derror_2dquark.Code80",
            "org.gtk.GDBus.UnmappedGError.Quark._e_2dclient_2derror_2dquark.Code19",
            "org.gtk.GDBus.UnmappedGError.Quark._soup_2dsession_2derror_2dquark.Code8",
            "permission-denied",
            "",
        ] {
            assert!(!is_permission_denied(other), "{other}");
        }
    }

    #[test]
    fn a_refused_call_with_nothing_newer_is_not_saved_with_the_reason() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("permission-denied".into()));
        assert_eq!(j.step(found(card(Some("v1"), "111"))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        assert_eq!(
            done(j.step(found(card(Some("v1"), "111")))),
            SaveOutcome::NotSaved {
                reason: "permission-denied".into()
            }
        );
    }

    #[test]
    fn a_local_book_is_saved_when_the_edit_reads_back() {
        let (mut j, _) = SaveJob::start(
            Some(card(None, "111")),
            card(None, "222"),
            "u1".into(),
            false,
            strict(),
        );
        assert_eq!(
            j.step(found(card(None, "111"))),
            Action::Modify(card(None, "222"))
        );
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        let now = card(None, "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn a_local_book_without_the_edit_is_not_saved_and_is_not_refreshed() {
        let (mut j, _) = SaveJob::start(
            Some(card(None, "111")),
            card(None, "222"),
            "u1".into(),
            false,
            strict(),
        );
        j.step(found(card(None, "111")));
        j.step(Input::Replied(Err("io".into())));
        assert_eq!(
            done(j.step(found(card(None, "111")))),
            SaveOutcome::NotSaved {
                reason: "io".into()
            }
        );
    }

    #[test]
    fn a_new_card_with_an_etag_is_saved() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        let now = card(Some("e1"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn a_new_card_without_an_etag_waits_to_sync_while_offline() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(
            done(j.step(unclean())),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    const REFUSED_400: &str =
        "org.gnome.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code400";
    const REFUSED_503: &str =
        "org.gnome.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code503";

    fn rejected() -> Input {
        Input::Refreshed(Refreshed {
            clean: false,
            online: true,
            rejected: true,
        })
    }

    /// A new card that was queued offline, then a refresh in which the server refused uploads.
    /// Returns the job at its `Remove` action.
    fn queued_and_refused() -> (SaveJob, String) {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(j.step(rejected()), Action::Read);
        assert_eq!(j.step(found(mine.clone())), Action::Remove("u1".into()));
        (j, mine)
    }

    #[test]
    fn a_queued_new_card_is_removed_and_created_again_and_the_creates_refusal_is_its_own() {
        let (mut j, mine) = queued_and_refused();
        assert_eq!(
            j.step(Input::Replied(Ok(()))),
            Action::Create(card(None, "222"))
        );
        assert_eq!(
            done(j.step(Input::Replied(Err(REFUSED_400.into())))),
            SaveOutcome::RefusedByServer {
                card: mine,
                local_copy_removed: true
            }
        );
    }

    #[test]
    fn a_queued_card_the_server_accepts_when_asked_alone_is_saved_though_another_was_refused() {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        let now = card(Some("e1"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    /// Drives a queued, refused new card through remove and a create that failed with `code`, up to the read.
    fn recreated_after(code: &str) -> SaveJob {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(j.step(Input::Replied(Err(code.into()))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        j
    }

    #[test]
    fn a_recreated_card_the_server_stored_with_a_field_missing_is_replaced_not_saved() {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        let dropped = card(Some("e1"), "999");
        assert_eq!(
            done(j.step(found(dropped.clone()))),
            SaveOutcome::ReplacedByNewer { newer: dropped }
        );
    }

    #[test]
    fn a_cut_off_card_the_server_stored_with_a_field_missing_is_replaced_not_saved() {
        let mut j = {
            let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
            j.step(Input::Replied(Err("NoReply".into())));
            j.step(Input::Card(Ok(None)));
            j.step(unclean());
            j
        };
        let dropped = card(Some("e1"), "999");
        assert_eq!(
            done(j.step(found(dropped.clone()))),
            SaveOutcome::ReplacedByNewer { newer: dropped }
        );
    }

    #[test]
    fn a_read_that_fails_after_the_recreate_is_unknown_not_draft_only() {
        let mut j = recreated_after(REFUSED_503);
        assert_eq!(
            done(j.step(Input::Card(Err("gone".into())))),
            SaveOutcome::Unknown {
                reason: "gone".into()
            }
        );
    }

    #[test]
    fn a_recreate_cut_off_with_the_card_missing_afterwards_is_unknown() {
        let mut j = recreated_after("org.freedesktop.DBus.Error.NoReply");
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::Unknown {
                reason: "org.freedesktop.DBus.Error.NoReply".into()
            }
        );
    }

    #[test]
    fn a_refresh_that_refused_with_412_asks_the_card_alone() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        j.step(found(mine.clone()));
        assert!(is_put_refusal("Failed to put data: HTTP error code 412"));
        j.step(rejected());
        assert_eq!(j.step(found(mine)), Action::Remove("u1".into()));
        j.step(Input::Replied(Ok(())));
        // The create is answered 412 too; the refresh brings the server's card in and the matcher decides.
        let code412 = "x._e_2dsoup_2dsession_2derror_2dquark.Code412";
        assert_eq!(j.step(Input::Replied(Err(code412.into()))), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        let theirs = card(Some("e9"), "222");
        assert_eq!(
            done(j.step(found(theirs.clone()))),
            SaveOutcome::Saved { card: theirs }
        );
    }

    #[test]
    fn a_remove_that_fails_leaves_the_card_waiting() {
        let (mut j, mine) = queued_and_refused();
        assert_eq!(
            done(j.step(Input::Replied(Err("busy".into())))),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    #[test]
    fn a_create_after_the_remove_that_gets_a_temporary_status_is_not_called_refused() {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(
            j.step(Input::Replied(Err(REFUSED_503.into()))),
            Action::Refresh
        );
        assert_eq!(j.step(unclean()), Action::Read);
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::DraftOnly {
                reason: REFUSED_503.into()
            }
        );
    }

    #[test]
    fn a_create_after_the_remove_that_was_cut_off_but_reached_the_server_is_saved() {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(
            j.step(Input::Replied(Err("NoReply".into()))),
            Action::Refresh
        );
        assert_eq!(j.step(clean()), Action::Read);
        let now = card(Some("e1"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn a_create_after_the_remove_that_is_in_neither_place_says_the_draft_is_the_only_copy() {
        let (mut j, _) = queued_and_refused();
        j.step(Input::Replied(Ok(())));
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::DraftOnly {
                reason: "not-created".into()
            }
        );
    }

    #[test]
    fn a_clean_refresh_that_leaves_a_new_card_queued_removes_nothing() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(j.step(clean()), Action::Read);
        assert_eq!(
            done(j.step(found(mine.clone()))),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    #[test]
    fn a_refresh_with_other_errors_leaves_a_new_card_waiting() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        j.step(found(mine.clone()));
        let other_errors = Input::Refreshed(Refreshed {
            clean: false,
            online: true,
            rejected: false,
        });
        assert_eq!(
            done(j.step(other_errors)),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    #[test]
    fn a_refusal_in_the_refresh_does_not_make_a_changed_card_refused() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let mine = card(Some("v1"), "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        assert_eq!(j.step(rejected()), Action::Read);
        assert_eq!(
            done(j.step(found(mine.clone()))),
            SaveOutcome::WaitingToSync { card: mine }
        );
    }

    #[test]
    fn saving_a_card_without_a_change_reads_it_and_writes_nothing() {
        let c = card(Some("v1"), "111");
        let (mut j, first) =
            SaveJob::start(Some(c.clone()), c.clone(), "u1".into(), true, strict());
        assert_eq!(first, Action::Read);
        assert_eq!(
            done(j.step(found(c.clone()))),
            SaveOutcome::Saved { card: c }
        );
    }

    #[test]
    fn a_new_card_cut_off_before_it_arrived_is_unknown_even_after_a_clean_refresh() {
        let start = || {
            let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
            j.step(Input::Replied(Err("NoReply".into())));
            j
        };
        let mut j = start();
        assert_eq!(j.step(Input::Card(Ok(None))), Action::Refresh);
        assert_eq!(j.step(unclean()), Action::Read);
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::Unknown {
                reason: "NoReply".into()
            }
        );
        let mut j = start();
        j.step(Input::Card(Ok(None)));
        j.step(clean());
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::Unknown {
                reason: "NoReply".into()
            }
        );
        let mut j = start();
        j.step(Input::Card(Ok(None)));
        j.step(unclean());
        let now = card(Some("e1"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn a_changed_card_cut_off_with_an_unclean_probe_is_unknown() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("NoReply".into()));
        assert_eq!(j.step(found(card(Some("v1"), "111"))), Action::Refresh);
        assert_eq!(
            done(j.step(unclean())),
            SaveOutcome::Unknown {
                reason: "NoReply".into()
            }
        );
    }

    #[test]
    fn the_probe_after_a_failed_call_needs_a_clean_refresh_not_just_a_refusal() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("out-of-sync".into()));
        assert_eq!(j.step(found(card(Some("v1"), "111"))), Action::Refresh);
        assert_eq!(
            done(j.step(rejected())),
            SaveOutcome::NotSaved {
                reason: "out-of-sync".into()
            }
        );
    }

    #[test]
    fn a_card_without_an_etag_is_not_saved_on_a_server_book() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Ok(()));
        let mine = card(None, "222");
        assert_eq!(j.step(found(mine)), Action::Refresh);
    }

    #[test]
    fn an_error_signal_counts_as_a_rejection_only_when_it_is_a_refused_upload() {
        let mut w = RefreshWatch::default();
        w.record_error(Some("Failed to put data: HTTP error code 400"));
        w.record_error(Some("Failed to put data: HTTP error code 503"));
        w.record_error(Some("Could not connect to the server"));
        w.record_error(None);
        assert_eq!((w.errors, w.rejections), (4, 1));
    }

    #[test]
    fn a_delete_does_not_go_ahead_after_a_refresh_that_was_only_rejected() {
        let (mut j, _) = delete(true);
        assert_eq!(
            j.step(rejected()),
            Action::Done(DeleteOutcome::Failed {
                reason: "not-synced".into()
            })
        );
    }

    #[test]
    fn errors_of_a_book_or_service_that_comes_back_are_transient() {
        for code in [
            "io",
            "timeout",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.UnknownObject",
        ] {
            assert!(is_transient(code), "{code}");
        }
        for code in ["permission-denied", "out-of-sync", "decode", "busy"] {
            assert!(!is_transient(code), "{code}");
        }
    }

    #[test]
    fn only_refused_uploads_count_as_refusals() {
        for status in [400, 413, 415, 422] {
            assert!(is_put_refusal(&format!(
                "Failed to put data: HTTP error code {status}"
            )));
        }
        // 412 only starts the ask-alone path; it is not a refusal (see `is_refusal_code`).
        assert!(is_put_refusal("Failed to put data: HTTP error code 412"));
        for status in [408, 429, 500, 503, 507, 401] {
            assert!(!is_put_refusal(&format!(
                "Failed to put data: HTTP error code {status}"
            )));
        }
        assert!(!is_put_refusal(
            "Failed to get properties: HTTP error code 400"
        ));
        assert!(!is_put_refusal("Fehler beim Senden: 400"));
        assert!(!is_put_refusal("Failed to put data: HTTP error code"));
    }

    #[test]
    fn the_status_of_a_create_is_read_from_its_error_name() {
        let name = |n: u16| {
            format!(
                "org.gnome.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code{n}"
            )
        };
        for n in [400, 413, 415, 422] {
            assert!(is_refusal_code(&name(n)), "{n}");
        }
        for n in [408, 412, 429, 500, 503] {
            assert!(!is_refusal_code(&name(n)), "{n}");
        }
        assert!(!is_refusal_code("NoReply"));
        assert!(!is_refusal_code(
            "org.x._e_2dbook_2dclient_2derror_2dquark.Code400"
        ));
    }

    #[test]
    fn a_new_order_of_numbers_is_a_change() {
        let a = "BEGIN:VCARD\r\nTEL:1\r\nTEL:2\r\nFN:A\r\nEND:VCARD";
        let b = "BEGIN:VCARD\r\nFN:A\r\nTEL:2\r\nTEL:1\r\nEND:VCARD";
        let c = "BEGIN:VCARD\r\nFN:A\r\nTEL:1\r\nTEL:2\r\nEND:VCARD";
        assert!(!same_card(a, b));
        assert!(same_card(a, c));
    }

    #[test]
    fn a_new_card_that_does_not_exist_after_the_call_is_not_saved() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Err("permission-denied".into())));
        assert_eq!(
            done(j.step(Input::Card(Ok(None)))),
            SaveOutcome::NotSaved {
                reason: "permission-denied".into()
            }
        );
    }

    #[test]
    fn a_read_back_that_fails_is_unknown_not_a_guess() {
        let (mut j, _) = modify(true);
        to_read_back(&mut j, Err("no-reply".into()));
        assert_eq!(
            done(j.step(Input::Card(Err("gone".into())))),
            SaveOutcome::Unknown {
                reason: "gone".into()
            }
        );
    }

    #[test]
    fn verifying_a_waiting_card_reads_back_without_writing() {
        let (mut j, first) = SaveJob::verify(
            Some(card(Some("v1"), "111")),
            card(Some("v1"), "222"),
            "u1".into(),
            true,
            strict(),
        );
        assert_eq!(first, Action::Read);
        let now = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::Saved { card: now }
        );
    }

    #[test]
    fn the_comparison_decides_whether_the_edit_is_there() {
        let (mut j, _) = SaveJob::start(
            Some(card(Some("v1"), "111")),
            card(Some("v1"), "222"),
            "u1".into(),
            true,
            Arc::new(|_, _| false),
        );
        j.step(found(card(Some("v1"), "111")));
        j.step(Input::Replied(Ok(())));
        let now = card(Some("v2"), "222");
        assert_eq!(
            done(j.step(found(now.clone()))),
            SaveOutcome::ReplacedByNewer { newer: now }
        );
    }

    #[test]
    fn cards_equal_up_to_the_order_of_parameters_and_lines_are_one_card() {
        let a = "BEGIN:VCARD\r\nTEL;X-E=1,\"+1\";TYPE=CELL:+1 555\r\nFN:A\r\nEND:VCARD";
        let b = "BEGIN:VCARD\r\nFN:A\r\nTEL;TYPE=CELL;X-E=1,\"+1\":+1 555\r\nEND:VCARD\r\n";
        assert!(same_card(a, b));
        assert!(!same_card(a, &b.replace("+1 555", "+1 556")));
        assert!(!same_card(a, &b.replace("TYPE=CELL", "TYPE=HOME")));
        assert!(same_card("A:1\r\nB:x\r\n y\r\n", "B:xy\r\nA:1"));
        let direct = "FN:A\r\nTEL;TYPE=CELL;X-EVOLUTION-E164=5550001,\"+1\":+1 555 0001\r\n";
        let view = "FN:A\r\nTEL;TYPE=CELL:+1 555 0001\r\nX-EVOLUTION-FILE-AS:A\r\n";
        assert!(same_card(direct, view));
        assert!(!same_card(direct, &view.replace("0001", "0002")));
    }

    #[test]
    fn a_new_card_is_sent_without_its_etag_so_an_equal_one_back_still_counts_as_saved() {
        let text = "BEGIN:VCARD\r\nUID:u1\r\nX-EVOLUTION-WEBDAV-ETAG:abcd\r\n efgh\r\nFN:A\r\nEND:VCARD\r\n";
        let bare = "BEGIN:VCARD\r\nUID:u1\r\nFN:A\r\nEND:VCARD\r\n";
        assert_eq!(without_etag(text), bare);
        assert_eq!(without_etag(bare), bare);
        let (mut j, first) = SaveJob::start(None, text.into(), "u1".into(), true, strict());
        assert_eq!(first, Action::Create(bare.into()));
        j.step(Input::Replied(Ok(())));
        // The server computed the same ETag the text carried.
        let back = text.to_string();
        assert_eq!(
            done(j.step(found(back.clone()))),
            SaveOutcome::Saved { card: back }
        );
    }

    #[test]
    fn a_folded_etag_is_joined() {
        let c = "BEGIN:VCARD\r\nX-EVOLUTION-WEBDAV-ETAG:abcd\r\n efgh\r\nFN:X\r\nEND:VCARD";
        assert_eq!(etag_of(c).as_deref(), Some("abcdefgh"));
    }

    #[test]
    fn the_etag_is_read_from_its_line_only() {
        assert_eq!(etag_of(&card(Some("abc"), "1")).as_deref(), Some("abc"));
        assert_eq!(etag_of(&card(None, "1")), None);
        assert_eq!(
            etag_of("BEGIN:VCARD\nNOTE:X-EVOLUTION-WEBDAV-ETAG:zzz\nEND:VCARD\n"),
            None
        );
        assert_eq!(
            etag_of("BEGIN:VCARD\nx-evolution-webdav-etag;X=1:q\nEND:VCARD\n").as_deref(),
            Some("q")
        );
    }

    #[test]
    fn a_clean_refresh_needs_every_condition() {
        let good = RefreshWatch {
            progress_empty: true,
            errors: 0,
            rejections: 0,
        };
        assert!(is_clean(true, good, true, "connected"));
        assert!(!is_clean(false, good, true, "connected"));
        assert!(!is_clean(
            true,
            RefreshWatch {
                progress_empty: false,
                ..good
            },
            true,
            "connected"
        ));
        assert!(!is_clean(
            true,
            RefreshWatch { errors: 1, ..good },
            true,
            "connected"
        ));
        assert!(!is_clean(true, good, false, "connected"));
        assert!(!is_clean(true, good, true, "disconnected"));
        assert!(!is_clean(true, good, true, ""));
    }

    #[test]
    fn a_refresh_is_rejected_only_when_every_error_was_the_servers_answer() {
        let w = RefreshWatch {
            progress_empty: true,
            errors: 2,
            rejections: 2,
        };
        assert!(is_rejected(true, w, true, "connected"));
        assert!(!is_clean(true, w, true, "connected"));
        // One error that was not an HTTP answer, such as a refused connection.
        assert!(!is_rejected(
            true,
            RefreshWatch { rejections: 1, ..w },
            true,
            "connected"
        ));
        assert!(!is_rejected(
            true,
            RefreshWatch {
                errors: 0,
                rejections: 0,
                ..w
            },
            true,
            "connected"
        ));
        assert!(!is_rejected(true, w, false, "connected"));
        assert!(!is_rejected(true, w, true, "awaiting-credentials"));
        assert!(!is_rejected(
            true,
            RefreshWatch {
                progress_empty: false,
                ..w
            },
            true,
            "connected"
        ));
        assert!(!is_rejected(false, w, true, "connected"));
    }

    #[test]
    fn a_new_card_the_server_answers_with_an_error_is_refused_and_its_local_copy_removed() {
        let (mut j, _) = SaveJob::start(None, card(None, "222"), "u1".into(), true, strict());
        j.step(Input::Replied(Ok(())));
        let mine = card(None, "222");
        assert_eq!(j.step(found(mine.clone())), Action::Refresh);
        let rejected = Input::Refreshed(Refreshed {
            clean: false,
            online: true,
            rejected: true,
        });
        assert_eq!(j.step(rejected), Action::Read);
        assert_eq!(j.step(found(mine)), Action::Remove("u1".into()));
    }

    fn delete(remote: bool) -> (DeleteJob, Action<DeleteOutcome>) {
        DeleteJob::start(card(Some("v1"), "111"), "u1".into(), remote)
    }

    #[test]
    fn a_delete_on_a_server_book_refreshes_first_and_never_queues_offline() {
        let (mut j, first) = delete(true);
        assert_eq!(first, Action::Refresh);
        assert_eq!(j.step(unclean()), Action::Done(DeleteOutcome::Offline));
    }

    #[test]
    fn an_online_book_that_cannot_sync_does_not_delete() {
        let (mut j, _) = delete(true);
        assert_eq!(
            j.step(Input::Refreshed(Refreshed {
                clean: false,
                online: true,
                rejected: false
            })),
            Action::Done(DeleteOutcome::Failed {
                reason: "not-synced".into()
            })
        );
    }

    #[test]
    fn the_card_the_user_saw_is_removed_and_must_be_gone_afterwards() {
        let (mut j, _) = delete(true);
        assert_eq!(j.step(clean()), Action::Read);
        assert_eq!(
            j.step(found(card(Some("v1"), "111"))),
            Action::Remove("u1".into())
        );
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        assert_eq!(j.step(Input::Card(Ok(None))), Action::Online);
        assert_eq!(
            j.step(Input::Online(true)),
            Action::Done(DeleteOutcome::Deleted)
        );
    }

    #[test]
    fn a_card_whose_etag_changed_is_not_deleted() {
        let (mut j, _) = delete(true);
        j.step(clean());
        let newer = card(Some("v2"), "111");
        assert_eq!(
            j.step(found(newer.clone())),
            Action::Done(DeleteOutcome::Changed { newer })
        );
    }

    #[test]
    fn a_removal_made_while_the_book_went_offline_is_not_reported_deleted() {
        let (mut j, _) = delete(true);
        j.step(clean());
        j.step(found(card(Some("v1"), "111")));
        assert_eq!(j.step(Input::Replied(Ok(()))), Action::Read);
        assert_eq!(j.step(Input::Card(Ok(None))), Action::Online);
        assert_eq!(
            j.step(Input::Online(false)),
            Action::Done(DeleteOutcome::Failed {
                reason: "went-offline".into()
            })
        );
    }

    #[test]
    fn a_refused_remove_reports_why() {
        let (mut j, _) = delete(true);
        j.step(clean());
        j.step(found(card(Some("v1"), "111")));
        j.step(Input::Replied(Err("out-of-sync".into())));
        assert_eq!(
            j.step(found(card(Some("v1"), "111"))),
            Action::Done(DeleteOutcome::Failed {
                reason: "out-of-sync".into()
            })
        );
    }

    #[test]
    fn a_card_already_gone_is_not_an_error() {
        let (mut j, _) = delete(true);
        j.step(clean());
        assert_eq!(
            j.step(Input::Card(Ok(None))),
            Action::Done(DeleteOutcome::AlreadyGone)
        );
    }

    #[test]
    fn a_local_delete_skips_the_refresh_and_compares_text() {
        let (mut j, first) = DeleteJob::start(card(None, "111"), "u1".into(), false);
        assert_eq!(first, Action::Read);
        let newer = card(None, "222");
        assert_eq!(
            j.step(found(newer.clone())),
            Action::Done(DeleteOutcome::Changed { newer })
        );
        let (mut j, _) = DeleteJob::start(card(None, "111"), "u1".into(), false);
        assert_eq!(
            j.step(found(card(None, "111"))),
            Action::Remove("u1".into())
        );
    }
}
