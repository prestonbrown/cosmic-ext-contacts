//! The worker thread: reads and writes EDS for a UI that must never wait on D-Bus.
//!
//! The UI sends [`Request`]s and receives [`Reply`]s on an async channel. Writes all run, in order, before
//! the reads asked with them. Events and tasks are read on threads of their own, events first, so neither
//! waits for the other. Requests of one kind that pile up while a read runs are answered once, by the
//! newest. A failed connection is tried again on the next request.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;

use std::collections::HashMap;

use crate::client::{CalendarRead, Client, Error, Saved};
use crate::ical::Event;
use crate::lanes::{Lane, Lanes, Read};
use crate::log::{Log, LogSink, discard};
use crate::source::{Kind, Source};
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
    /// Move the event with this UID, a whole series included, to another calendar; see [`Client::move_event`].
    Move {
        from: Source,
        to: Source,
        uid: String,
    },
    /// Put a removed or changed event back as it was; see [`Client::restore_event`].
    Restore {
        source: Source,
        saved: Saved,
    },
}

pub enum Request {
    /// Write a change; answered by a `Reply::Written` with the same `id`.
    Write { id: u64, op: Box<Op> },
    /// Report changes other programs make to these calendars and to the list of sources. Replaces the
    /// previous list.
    Watch(Vec<Source>),
    /// List the calendars and task lists.
    Sources,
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
    /// One entry per requested task list answered here, in request order.
    Tasks(Vec<(String, Result<TaskRead, Error>)>),
    Written {
        id: u64,
        result: Result<(), Error>,
        /// For a removed or changed event: what was stored before, so [`Op::Restore`] can put it back.
        saved: Option<Saved>,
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
    let mut client: Option<Client> = None;
    // Reads have a connection of their own: EDS counts a calendar's opens per connection, and a write's
    // close must not end one a read is using.
    let mut reader: Option<Arc<Client>> = None;
    let lanes = Lanes::default();
    let mut watchers: HashMap<String, Watcher> = HashMap::new();
    let mut registry: Option<Watcher> = None;
    while let Ok(first) = rx.recv_blocking() {
        // Writes keep their order; of the rest, the newest of each kind wins.
        let mut writes: Vec<(u64, Op)> = Vec::new();
        let mut sources = false;
        let mut events: Option<Request> = None;
        let mut tasks: Option<Vec<Source>> = None;
        let mut watch: Option<Vec<Source>> = None;
        let mut next = Some(first);
        while let Some(r) = next.take().or_else(|| rx.try_recv().ok()) {
            match r {
                Request::Write { id, op } => writes.push((id, *op)),
                Request::Sources => sources = true,
                Request::Watch(list) => watch = Some(list),
                Request::Tasks(list) => tasks = Some(list),
                e @ Request::Events { .. } => events = Some(e),
            }
        }
        if client.is_none() || reader.is_none() {
            let connect = || Client::connect(config.bus_address.as_deref(), config.call_timeout);
            match connect().and_then(|c| Ok((c, connect()?))) {
                Ok((c, r)) => {
                    client = Some(c);
                    reader = Some(Arc::new(r));
                }
                Err(e) => {
                    log.line(&format!("no bus: {e}"));
                    for (id, _) in writes {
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
        for (id, op) in writes {
            let t = Instant::now();
            let (result, saved) = write(c, op);
            match &result {
                Ok(()) => log.line(&format!("write {id}: ok, {} ms", t.elapsed().as_millis())),
                Err(e) => log.line(&format!("write {id}: failed: {e}")),
            }
            lanes.wrote();
            let _ = tx.send_blocking(Reply::Written { id, result, saved });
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
                let read = events_read(reader, &log, seq, (from, to), zone, sources);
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

fn events_read(
    c: &Arc<Client>,
    log: &Log,
    seq: u64,
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    zone: Tz,
    sources: Vec<Source>,
) -> Read {
    let (c, log) = (c.clone(), log.clone());
    Box::new(move || {
        let t = Instant::now();
        let calendars = read_all(&c, &sources, zone, from, to);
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

/// The replies that answer a batch of requests with the error `e`: one for each kind asked.
fn error_replies(
    e: &Error,
    sources: bool,
    tasks: Option<&[Source]>,
    events: Option<&Request>,
) -> Vec<Reply> {
    let mut out = Vec::new();
    if sources {
        out.push(Reply::Sources(Err(e.clone())));
    }
    if let Some(list) = tasks {
        let lists = list
            .iter()
            .map(|s| (s.uid.clone(), Err(e.clone())))
            .collect();
        out.push(Reply::Tasks(lists));
    }
    if let Some(Request::Events {
        seq,
        from,
        to,
        sources,
        ..
    }) = events
    {
        let calendars = sources
            .iter()
            .map(|s| (s.uid.clone(), Err(e.clone())))
            .collect();
        out.push(Reply::Events(EventsReply {
            seq: *seq,
            from: *from,
            to: *to,
            calendars,
        }));
    }
    out
}

/// Runs one write; a removal or a change also returns what was stored, taken just before.
fn write(c: &Client, op: Op) -> (Result<(), Error>, Option<Saved>) {
    match op {
        Op::Color { source, color } => (c.set_color(&source, color.as_deref()), None),
        Op::Create { source, draft } => (c.create_event(&source, &draft).map(|_| ()), None),
        Op::Modify {
            source,
            occurrence,
            scope,
            draft,
        } => match c.modify_event_saving(&source, &occurrence, scope, &draft) {
            Ok(saved) => (Ok(()), saved),
            Err(e) => (Err(e), None),
        },
        Op::Remove {
            source,
            occurrence,
            scope,
        } => match c.remove_event_saving(&source, &occurrence, scope) {
            Ok(saved) => (Ok(()), Some(saved)),
            Err(e) => (Err(e), None),
        },
        Op::Answer {
            source,
            uid,
            me,
            answer,
        } => (c.answer_event(&source, &uid, &me, answer), None),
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
        } => (c.set_guests(&source, &uid, &me, &guests), None),
        Op::Move { from, to, uid } => (c.move_event(&from, &to, &uid), None),
        Op::Restore { source, saved } => (c.restore_event(&source, &saved), None),
    }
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
    sources: &[Source],
    zone: Tz,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<(String, Result<CalendarRead, Error>)> {
    std::thread::scope(|scope| {
        let jobs: Vec<_> = sources
            .iter()
            .filter(|s| s.kind == Kind::Calendar)
            .map(|s| {
                (
                    s.uid.clone(),
                    scope.spawn(move || c.read_calendar(s, zone, from, to)),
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
    use chrono::TimeZone;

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

    #[test]
    fn every_kind_asked_in_a_batch_gets_the_error_and_the_events_one_keeps_its_sequence() {
        let t = Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap();
        let events = Request::Events {
            seq: 9,
            from: t,
            to: t,
            zone: Tz::UTC,
            sources: vec![calendar("a"), calendar("b")],
        };
        let tasks = vec![calendar("l")];
        let e = Error("io".into());
        let replies = error_replies(&e, true, Some(&tasks), Some(&events));
        assert_eq!(replies.len(), 3);
        assert!(matches!(&replies[0], Reply::Sources(Err(x)) if x.0 == "io"));
        assert!(matches!(&replies[1], Reply::Tasks(l) if l.len() == 1 && l[0].0 == "l"));
        let Reply::Events(r) = &replies[2] else {
            panic!("events")
        };
        assert_eq!(r.seq, 9);
        let names: Vec<&str> = r.calendars.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(r.calendars.iter().all(|(_, x)| x.is_err()));
        assert!(error_replies(&e, false, None, None).is_empty());
    }
}
