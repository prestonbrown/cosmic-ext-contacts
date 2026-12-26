//! The worker thread: reads and writes EDS for a UI that must never wait on D-Bus.
//!
//! The UI sends [`Request`]s and receives [`Reply`]s on an async channel. Writes run in order, before
//! the reads asked with them; one of an event whose last change is still looked for waits for the end of that, and
//! fails when the change was taken back. Events and tasks are read on threads of their own, events first, so neither
//! waits for the other. Requests of one kind that pile up while a read runs are answered once, by the
//! newest. A failed connection is tried again on the next request.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use std::collections::HashMap;

use crate::check::Check;
use crate::client::{CalendarRead, Client, Error};
use crate::half::Halves;
use crate::ical::Event;
use crate::inbox::{Inbox, error_replies};
use crate::lanes::{Lane, Lanes, Read};
use crate::log::{Log, LogSink, discard};
use crate::lost::{Lost, Preview, lost};
use crate::pending::{Checks, Shown};
use crate::series::{Failed, Saved};
use crate::source::{Kind, Source};
use crate::steps::NOT_KEPT;
use crate::todo::TaskRead;
use crate::watch::Watcher;
use crate::write::{Draft, Scope};

#[derive(Clone)]
pub struct Config {
    /// The bus to use; None means the session bus named by the environment.
    pub bus_address: Option<String>,
    /// Receives one timestamped line per read: counts, timings and error codes only.
    pub log: LogSink,
    /// The limit for each D-Bus call.
    pub call_timeout: Duration,
    /// True to answer each calendar and task list on its own, as soon as it is read, in a reply that holds
    /// only it. Else one reply to a request holds them all, once the last is read.
    pub answer_each: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bus_address: None,
            log: discard(),
            call_timeout: Duration::from_secs(20),
            answer_each: false,
        }
    }
}

/// A change to write.
pub enum Op {
    /// Set a calendar's or task list's color; see [`Client::set_color`].
    Color {
        source: Source,
        color: Option<String>,
    },
    Create {
        source: Source,
        draft: Draft,
    },
    Modify {
        source: Source,
        occurrence: Box<Event>,
        scope: Scope,
        draft: Draft,
    },
    Remove {
        source: Source,
        occurrence: Box<Event>,
        scope: Scope,
    },
    /// Answer an invitation as the guest `me`; see [`Client::answer_event`].
    Answer {
        source: Source,
        uid: String,
        me: String,
        answer: crate::ical::Reply,
    },
    /// Add an event with guests; see [`Client::create_invited_event`].
    Invite {
        source: Source,
        draft: Draft,
        me: String,
        guests: Vec<String>,
    },
    /// Change who is invited; see [`Client::set_guests`].
    Guests {
        source: Source,
        uid: String,
        me: String,
        guests: Vec<String>,
    },
    /// Move the event of `occurrence`, a whole series included, to another calendar with the edit `draft`; see
    /// [`Client::move_event_saving`].
    Move {
        from: Source,
        to: Source,
        occurrence: Box<Event>,
        draft: Draft,
        /// Refuse with `guests` when any day of the event has some: a server would cancel or repeat invitations.
        without_guests: bool,
    },
    /// Put a removed or changed event back as it was; see [`Client::restore_event`].
    Restore {
        source: Source,
        saved: Saved,
    },
}

impl Op {
    /// The calendar the change is in; for a move, the one the event leaves.
    pub fn source(&self) -> &Source {
        match self {
            Op::Create { source, .. }
            | Op::Modify { source, .. }
            | Op::Remove { source, .. }
            | Op::Answer { source, .. }
            | Op::Invite { source, .. }
            | Op::Guests { source, .. }
            | Op::Color { source, .. }
            | Op::Restore { source, .. } => source,
            Op::Move { from, .. } => from,
        }
    }

    /// The UID of the event the change is of; None for a new event and for a color.
    pub fn uid(&self) -> Option<String> {
        match self {
            Op::Modify { occurrence, .. }
            | Op::Remove { occurrence, .. }
            | Op::Move { occurrence, .. } => Some(occurrence.uid.clone()),
            Op::Answer { uid, .. } | Op::Guests { uid, .. } => Some(uid.clone()),
            Op::Restore { saved, .. } => saved.uid(),
            Op::Create { .. } | Op::Invite { .. } | Op::Color { .. } => None,
        }
    }

    /// The occurrence the change is made from; None when the whole event goes, or none is named.
    pub fn day(&self) -> Option<&Event> {
        match self {
            Op::Remove {
                scope: Scope::All, ..
            } => None,
            Op::Modify { occurrence, .. } | Op::Remove { occurrence, .. } => Some(occurrence),
            _ => None,
        }
    }
}

pub enum Request {
    /// Write a change; answered by a `Reply::Written` with the same `id`.
    Write { id: u64, op: Box<Op> },
    /// Report changes other programs make to these calendars and to the list of sources. Replaces the
    /// previous list.
    Watch(Vec<Source>),
    /// List the calendars and task lists.
    Sources,
    /// What is stored of a series, and what an edit of it would remove; answered by a `Reply::Preview` with the
    /// same `id`.
    Preview {
        id: u64,
        source: Source,
        occurrence: Box<Event>,
        /// None for a deletion.
        draft: Option<Box<Draft>>,
    },
    /// Read every task of these task lists; answered by `Reply::Tasks`, see [`Config::answer_each`].
    Tasks(Vec<Source>),
    /// Read the events that overlap [from, to) from these calendars.
    Events {
        /// Echoed in the reply so the UI can drop answers for a range it has left.
        seq: u64,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        zone: Tz,
        sources: Vec<Source>,
    },
}

#[derive(Debug, Clone)]
pub struct EventsReply {
    pub seq: u64,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// One entry per requested source answered here, in request order.
    pub calendars: Vec<(String, Result<CalendarRead, Error>)>,
}

#[derive(Debug, Clone)]
pub enum Reply {
    Sources(Result<Vec<Source>, Error>),
    Events(EventsReply),
    Preview {
        id: u64,
        result: Result<Preview, Error>,
    },
    /// One entry per requested task list answered here, in request order.
    Tasks(Vec<(String, Result<TaskRead, Error>)>),
    /// How a write ended. A change that is not on the server after all is answered a second time, with the error.
    Written {
        id: u64,
        result: Result<(), Error>,
        /// For a removed, changed or moved event: what was stored before, so [`Op::Restore`] can put it back. With
        /// an error, the event is half written and nothing but [`Op::Restore`] has its old state.
        saved: Option<Box<Saved>>,
    },
    /// The events or tasks of this calendar or task list (source UID) changed.
    Changed(String),
    /// A source was added, removed or changed.
    SourcesChanged,
}

/// The running worker. Dropping it stops the thread.
pub struct Handle {
    requests: async_channel::Sender<Request>,
    replies: async_channel::Receiver<Reply>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// A copy of a [`Handle`]'s request side, for a thread that answers replies. It stops working when the
/// handle is dropped.
#[derive(Clone)]
pub struct Requester(async_channel::Sender<Request>);

impl Requester {
    pub fn send(&self, r: Request) {
        let _ = self.0.try_send(r);
    }
}

impl Handle {
    pub fn send(&self, r: Request) {
        let _ = self.requests.try_send(r);
    }

    pub fn requester(&self) -> Requester {
        Requester(self.requests.clone())
    }

    /// The replies, oldest first. Works from async code (`recv().await`) and blocking code.
    pub fn replies(&self) -> &async_channel::Receiver<Reply> {
        &self.replies
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.requests.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn start(config: Config) -> Handle {
    let (requests, rx) = async_channel::unbounded::<Request>();
    let (tx, replies) = async_channel::unbounded::<Reply>();
    let thread = std::thread::Builder::new()
        .name("eds-calendar".into())
        .spawn(move || run(config, rx, tx))
        .expect("the eds-calendar thread starts");
    Handle {
        requests,
        replies,
        thread: Some(thread),
    }
}

fn run(config: Config, rx: async_channel::Receiver<Request>, tx: async_channel::Sender<Reply>) {
    let log = Log(config.log.clone());
    crate::log::keep(&log);
    let mut client: Option<Client> = None;
    // Reads have a connection of their own: EDS counts a calendar's opens per connection, and a write's
    // close must not end one a read is using.
    let mut reader: Option<Arc<Client>> = None;
    let lanes = Lanes::default();
    let mut watchers: HashMap<String, Watcher> = HashMap::new();
    let mut registry: Option<Watcher> = None;
    let mut checks = Checks::default();
    let mut halves = Halves::default();
    let mut inbox = Inbox::default();
    loop {
        match &client {
            None => checks.clear(),
            Some(c) => {
                while let Some(end) = checks.look(c, inbox.writes.iter().map(|(_, op)| op)) {
                    inbox.fill(&rx);
                    if let Some(kept) = end.failed.as_ref().and_then(|f| f.kept.as_ref()) {
                        halves.keep(end.source(), kept);
                    }
                    let dropped = match end.taken_back {
                        true => inbox.drop_edits(|op| end.is_of(op)),
                        false => Vec::new(),
                    };
                    say(end.reply(), &tx, &lanes, &log);
                    refuse(dropped, &tx, &log);
                }
            }
        }
        inbox.fill(&rx);
        let free = inbox.writes.iter().any(|(_, op)| !checks.holds(op));
        if !free && !inbox.asks() {
            if inbox.closed && inbox.writes.is_empty() {
                break;
            }
            if checks.is_empty() {
                let Ok(r) = rx.recv_blocking() else { break };
                inbox.put(r);
                inbox.fill(&rx);
            } else {
                checks.tick();
                continue;
            }
        }
        let sources = std::mem::take(&mut inbox.sources);
        let (events, tasks) = (inbox.events.take(), inbox.tasks.take());
        let (watch, preview) = (inbox.watch.take(), inbox.preview.take());
        if client.is_none() || reader.is_none() {
            let connect = || Client::connect(config.bus_address.as_deref(), config.call_timeout);
            match connect().and_then(|c| Ok((c, connect()?))) {
                Ok((c, r)) => {
                    client = Some(c);
                    reader = Some(Arc::new(r));
                }
                Err(e) => {
                    log.line(&format!("no bus: {e}"));
                    for (id, _) in inbox.writes.drain(..) {
                        let _ = tx.send_blocking(Reply::Written {
                            id,
                            result: Err(e.clone()),
                            saved: None,
                        });
                    }
                    for reply in error_replies(&e, sources, tasks.as_deref(), events.as_ref()) {
                        let _ = tx.send_blocking(reply);
                    }
                    continue;
                }
            }
        }
        if registry.is_none() {
            registry = Some(Watcher::registry(
                config.bus_address.clone(),
                config.call_timeout,
                tx.clone(),
                log.clone(),
            ));
        }
        if let Some(list) = watch {
            sync_watchers(&mut watchers, &list, &config, &tx, &log);
        }
        let c = client.as_ref().expect("connected above");
        while let Some((id, op)) = inbox.next_write(|op| checks.holds(op)) {
            let t = Instant::now();
            let source = op.source().clone();
            let edited = op.uid().filter(|_| !matches!(op, Op::Restore { .. }));
            let (mut result, mut saved, check) = match halves.tidy(c, &op) {
                Ok(()) => write(c, op),
                Err(f) => {
                    let (result, saved) = failed(f);
                    (result, saved, None)
                }
            };
            let mut stands = result.is_ok();
            if let Some(end) = checks.first_look(c, id, check)
                && let Some(f) = end.failed
            {
                stands = !end.taken_back;
                (result, saved) = failed(f);
            }
            if let (Err(_), Some(half)) = (&result, &saved) {
                halves.keep(&source, half);
            }
            match &result {
                Ok(()) => log.line(&format!("write {id}: ok, {} ms", t.elapsed().as_millis())),
                Err(e) => {
                    let half = saved.as_ref().map_or("", |_| ", half written");
                    log.line(&format!("write {id}: failed: {e}{half}"));
                }
            }
            let mut dropped = Vec::new();
            if let Some(uid) = edited.filter(|_| !stands) {
                inbox.fill(&rx);
                let same =
                    |op: &Op| op.source().uid == source.uid && op.uid().as_ref() == Some(&uid);
                dropped = inbox.drop_edits(same);
            }
            lanes.wrote();
            let _ = tx.send_blocking(Reply::Written { id, result, saved });
            refuse(dropped, &tx, &log);
        }
        if let Some(Request::Preview {
            id,
            source,
            occurrence,
            draft,
        }) = preview
        {
            let result = c.snapshot_event(&source, &occurrence.uid).map(|saved| {
                let stored = saved.components.join("\r\n");
                let at = |scope| {
                    let draft = draft.as_deref();
                    draft.map_or_else(Lost::default, |d| lost(&stored, &occurrence, scope, d))
                };
                Preview {
                    following: at(Scope::Following),
                    all: at(Scope::All),
                    events: saved.events(),
                }
            });
            if let Err(e) = &result {
                log.line(&format!("preview {id}: failed: {e}"));
            }
            let _ = tx.send_blocking(Reply::Preview { id, result });
        }
        if sources {
            let t = Instant::now();
            let r = c.sources();
            match &r {
                Ok(list) => log.line(&format!(
                    "sources: {} listed in {} ms",
                    list.len(),
                    t.elapsed().as_millis()
                )),
                Err(e) => {
                    log.line(&format!("sources: failed: {e}"));
                    client = None;
                    reader = None;
                }
            }
            let _ = tx.send_blocking(Reply::Sources(r));
        }
        if client.is_none() {
            // The sources call failed above: the reads of this batch are answered with that error.
            let e = Error("sources".into());
            for reply in error_replies(&e, false, tasks.as_deref(), events.as_ref()) {
                let _ = tx.send_blocking(reply);
            }
            continue;
        }
        let Some(reader) = &reader else { continue };
        if let Some(Request::Events {
            seq,
            from,
            to,
            zone,
            sources,
        }) = events
        {
            for (lane, sources) in split(Kind::Calendar, sources, config.answer_each) {
                let read = events_read(
                    (reader, &checks.shown),
                    &log,
                    seq,
                    (from, to),
                    zone,
                    sources,
                );
                lanes.read(lane, read, &tx);
            }
        }
        if let Some(list) = tasks {
            for (lane, list) in split(Kind::TaskList, list, config.answer_each) {
                lanes.read(lane, tasks_read(reader, &log, list), &tx);
            }
        }
    }
    for w in watchers.values().chain(registry.as_ref()) {
        w.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The sources of one kind asked together, as the lanes that read them: one each when every source is answered
/// on its own. A request that names none is still answered.
fn split(kind: Kind, sources: Vec<Source>, each: bool) -> Vec<(Lane, Vec<Source>)> {
    let lane = |source: String| Lane { kind, source };
    let sources: Vec<Source> = sources.into_iter().filter(|s| s.kind == kind).collect();
    if !each || sources.is_empty() {
        return vec![(lane(String::new()), sources)];
    }
    sources
        .into_iter()
        .map(|s| (lane(s.uid.clone()), vec![s]))
        .collect()
}

/// Sends what was found out about a change that was answered already.
fn say(reply: Reply, tx: &async_channel::Sender<Reply>, lanes: &Lanes, log: &Log) {
    if let Reply::Written { id, result, .. } = &reply {
        let e = result.as_ref().map_or_else(|e| e.0.as_str(), |()| "ok");
        log.line(&format!("write {id}: not on the server: {e}"));
    }
    lanes.wrote();
    let _ = tx.send_blocking(reply);
}

/// Answers edits that are not written: the change they were made on failed.
fn refuse(ids: Vec<u64>, tx: &async_channel::Sender<Reply>, log: &Log) {
    for id in ids {
        log.line(&format!(
            "write {id}: not written, the one before it failed"
        ));
        let _ = tx.send_blocking(Reply::Written {
            id,
            result: Err(Error(NOT_KEPT.into())),
            saved: None,
        });
    }
}

fn events_read(
    (c, shown): (&Arc<Client>, &Shown),
    log: &Log,
    seq: u64,
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    zone: Tz,
    sources: Vec<Source>,
) -> Read {
    let (c, shown, log) = (c.clone(), shown.clone(), log.clone());
    Box::new(move || {
        let t = Instant::now();
        let calendars = read_all(&c, &shown, &sources, zone, (from, to));
        let failed = calendars.iter().filter(|(_, r)| r.is_err()).count();
        let count: usize = calendars
            .iter()
            .filter_map(|(_, r)| r.as_ref().ok())
            .map(|r| r.events.len())
            .sum();
        log.line(&format!(
            "events: {count} from {} calendars, {failed} failed, {} ms",
            calendars.len(),
            t.elapsed().as_millis()
        ));
        Reply::Events(EventsReply {
            seq,
            from,
            to,
            calendars,
        })
    })
}

fn tasks_read(c: &Arc<Client>, log: &Log, list: Vec<Source>) -> Read {
    let (c, log) = (c.clone(), log.clone());
    Box::new(move || {
        let t = Instant::now();
        let lists = read_all_tasks(&c, &list);
        let failed = lists.iter().filter(|(_, r)| r.is_err()).count();
        let count: usize = lists
            .iter()
            .filter_map(|(_, r)| r.as_ref().ok())
            .map(|r| r.todos.len())
            .sum();
        log.line(&format!(
            "tasks: {count} from {} lists, {failed} failed, {} ms",
            lists.len(),
            t.elapsed().as_millis()
        ));
        Reply::Tasks(lists)
    })
}

fn failed(f: Failed) -> (Result<(), Error>, Option<Box<Saved>>) {
    (Err(f.error), f.kept)
}

type Outcome = (Result<(), Error>, Option<Box<Saved>>, Option<Check>);

/// Runs one write; a removal or a change also returns what was stored, taken just before, and what is to be looked
/// at after it.
fn write(c: &Client, op: Op) -> Outcome {
    let (result, saved) = match op {
        Op::Color { source, color } => (c.set_color(&source, color.as_deref()), None),
        Op::Create { source, draft } => (c.create_event(&source, &draft).map(|_| ()), None),
        Op::Modify {
            source,
            occurrence,
            scope,
            draft,
        } => match c.begin_modify(&source, &occurrence, scope, &draft) {
            Ok((saved, check)) => return (Ok(()), saved.map(Box::new), check),
            Err(e) => failed(e),
        },
        Op::Remove {
            source,
            occurrence,
            scope,
        } => match c.begin_remove(&source, &occurrence, scope) {
            Ok((saved, check)) => return (Ok(()), Some(Box::new(saved)), check),
            Err(e) => failed(e),
        },
        Op::Answer {
            source,
            uid,
            me,
            answer,
        } => match c.begin_answer(&source, &uid, &me, answer) {
            Ok(check) => return (Ok(()), None, check),
            Err(e) => failed(e),
        },
        Op::Invite {
            source,
            draft,
            me,
            guests,
        } => (
            c.create_invited_event(&source, &draft, &me, &guests)
                .map(|_| ()),
            None,
        ),
        Op::Guests {
            source,
            uid,
            me,
            guests,
        } => match c.begin_guests(&source, &uid, &me, &guests) {
            Ok(check) => return (Ok(()), None, check),
            Err(e) => failed(e),
        },
        Op::Move {
            from,
            to,
            occurrence,
            draft,
            without_guests,
        } => match c.move_event_saving(&from, &to, &occurrence, &draft, without_guests) {
            Ok(saved) => (Ok(()), saved.map(Box::new)),
            Err(e) => failed(e),
        },
        Op::Restore { source, saved } => match c.restore_event_saving(&source, &saved) {
            Ok(()) => (Ok(()), None),
            Err(e) => failed(e),
        },
    };
    (result, saved, None)
}

/// Starts a watcher for each listed calendar that has none and stops the ones no longer listed.
fn sync_watchers(
    watchers: &mut HashMap<String, Watcher>,
    list: &[Source],
    config: &Config,
    tx: &async_channel::Sender<Reply>,
    log: &Log,
) {
    watchers.retain(|uid, w| {
        let keep = list.iter().any(|s| &s.uid == uid);
        if !keep {
            w.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        keep
    });
    for s in list {
        watchers.entry(s.uid.clone()).or_insert_with(|| {
            Watcher::calendar(
                config.bus_address.clone(),
                config.call_timeout,
                s.clone(),
                tx.clone(),
                log.clone(),
            )
        });
    }
}

/// Reads the calendars side by side; one that hangs costs the call limit, not the sum.
fn read_all(
    c: &Client,
    shown: &Shown,
    sources: &[Source],
    zone: Tz,
    range: (DateTime<Utc>, DateTime<Utc>),
) -> Vec<(String, Result<CalendarRead, Error>)> {
    std::thread::scope(|scope| {
        let jobs: Vec<_> = sources
            .iter()
            .filter(|s| s.kind == Kind::Calendar)
            .map(|s| {
                (
                    s.uid.clone(),
                    scope.spawn(move || c.read_calendar_with(s, zone, range, &shown.of(&s.uid))),
                )
            })
            .collect();
        jobs.into_iter()
            .map(|(uid, j)| {
                let r = j.join().unwrap_or_else(|_| Err(Error("panic".into())));
                (uid, r)
            })
            .collect()
    })
}

/// Reads the task lists side by side; one that cannot be read does not hold up the others.
pub fn read_all_tasks(c: &Client, sources: &[Source]) -> Vec<(String, Result<TaskRead, Error>)> {
    std::thread::scope(|scope| {
        let jobs: Vec<_> = sources
            .iter()
            .filter(|s| s.kind == Kind::TaskList)
            .map(|s| (s.uid.clone(), scope.spawn(move || c.read_tasks(s))))
            .collect();
        jobs.into_iter()
            .map(|(uid, j)| {
                let r = j.join().unwrap_or_else(|_| Err(Error("panic".into())));
                (uid, r)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calendar(uid: &str) -> Source {
        Source {
            uid: uid.into(),
            kind: Kind::Calendar,
            name: uid.into(),
            color: None,
            enabled: true,
            account: String::new(),
            account_uid: String::new(),
            provider: String::new(),
            status: String::new(),
            needs_sign_in: false,
            backend: "local".into(),
            order: 0,
        }
    }

    #[test]
    fn each_source_is_its_own_lane_only_when_answered_each() {
        let mut list = calendar("l");
        list.kind = Kind::TaskList;
        let asked = || vec![calendar("a"), list.clone(), calendar("b")];
        let lanes = |each| -> Vec<(String, usize)> {
            split(Kind::Calendar, asked(), each)
                .into_iter()
                .map(|(lane, s)| (lane.source, s.len()))
                .collect()
        };
        assert_eq!(lanes(true), [("a".into(), 1), ("b".into(), 1)]);
        assert_eq!(lanes(false), [(String::new(), 2)]);
        assert_eq!(split(Kind::TaskList, Vec::new(), true).len(), 1);
    }
}
