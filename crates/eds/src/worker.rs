//! The worker thread: one connection, one task per book, everything with a time limit.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use async_executor::{LocalExecutor, Task};
use async_io::Timer;
use futures_lite::{StreamExt, future};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{Connection, Message, MessageStream};

use crate::bus::{DBUS, Failure, call, get_property, sanitize};
use crate::event::{Book, CardBatch, Event, Status, Unavailable};
use crate::log::Log;
use crate::mirror::Mirror;
use crate::source::{BookSource, RawSource, address_books};
use crate::steps::{RefreshWatch, is_put_refusal};
use crate::{Command, Config};

const SOURCES_PREFIX: &str = "org.gnome.evolution.dataserver.Sources";
const BOOKS_PREFIX: &str = "org.gnome.evolution.dataserver.AddressBook";
const SOURCES_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
const FACTORY_PATH: &str = "/org/gnome/evolution/dataserver/AddressBookFactory";
const FACTORY_IFACE: &str = "org.gnome.evolution.dataserver.AddressBookFactory";
const BOOK_IFACE: &str = "org.gnome.evolution.dataserver.AddressBook";
const VIEW_IFACE: &str = "org.gnome.evolution.dataserver.AddressBookView";
const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";
const MATCH_ALL: &str = "(contains \"x-evolution-any-field\" \"\")";
/// Source changes are applied this long after the first of a burst, so the burst becomes one listing.
const SETTLE: Duration = Duration::from_millis(150);
/// A book that stayed open this long starts its retry delay over.
const STABLE: Duration = Duration::from_secs(10);
/// The view flag that asks EDS to send the cards the book already holds.
const NOTIFY_INITIAL: u32 = 1;

/// The worker's state that outlives one connection: what the caller has been told.
#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) books: HashMap<String, BookEntry>,
    mirrors: HashMap<String, Mirror>,
    /// The current connection and the registry's name on it, for the write tasks that outlive a session.
    pub(crate) conn: Option<Connection>,
    pub(crate) sources_name: String,
    pub(crate) writers: HashMap<String, Sender<crate::writer::WriteReq>>,
}

/// Where an open book lives on the bus.
#[derive(Clone)]
pub(crate) struct Link {
    pub(crate) name: String,
    pub(crate) path: String,
    /// False for the book on this computer.
    pub(crate) remote: bool,
}

pub(crate) struct BookEntry {
    pub(crate) src: BookSource,
    /// Set while the book is open.
    pub(crate) link: Option<Link>,
    pub(crate) watch: RefreshWatch,
    pub(crate) online: bool,
    writable: bool,
    opened: bool,
    loaded: bool,
    failed: bool,
    emitted: Option<Book>,
}

impl BookEntry {
    fn new(src: BookSource) -> Self {
        BookEntry {
            src,
            link: None,
            watch: RefreshWatch::default(),
            writable: false,
            online: true,
            opened: false,
            loaded: false,
            failed: false,
            emitted: None,
        }
    }

    fn status(&self) -> Status {
        if self.src.needs_sign_in {
            Status::NeedsSignIn
        } else if self.failed || self.src.status == "ssl-failed" {
            Status::Error
        } else if !self.opened || !self.loaded {
            Status::Loading
        } else if !self.online {
            Status::Offline
        } else {
            Status::Ready
        }
    }

    fn book(&self) -> Book {
        Book {
            uid: self.src.uid.clone(),
            name: self.src.name.clone(),
            account: self.src.account.clone(),
            writable: self.writable,
            status: self.status(),
        }
    }
}

#[derive(Clone)]
struct Ctx {
    conn: Connection,
    cfg: Rc<Config>,
    log: Log,
    tx: Sender<Event>,
    shared: Rc<RefCell<Shared>>,
    factory: Rc<str>,
}

impl Ctx {
    fn emit(&self, event: Event) {
        let _ = self.tx.try_send(event);
    }

    /// Tells the caller about a book if it is new or differs from what it was last told.
    fn publish(&self, uid: &str) {
        let mut shared = self.shared.borrow_mut();
        let Some(entry) = shared.books.get_mut(uid) else {
            return;
        };
        let now = entry.book();
        match &entry.emitted {
            None => self.emit(Event::BookFound(now.clone())),
            Some(prev) if *prev != now => self.emit(Event::BookChanged(now.clone())),
            Some(_) => return,
        }
        entry.emitted = Some(now);
    }

    fn update(&self, uid: &str, f: impl FnOnce(&mut BookEntry)) {
        if let Some(e) = self.shared.borrow_mut().books.get_mut(uid) {
            f(e);
        }
        self.publish(uid);
    }

    async fn call<B>(
        &self,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        body: &B,
        limit: Duration,
    ) -> Result<Message, Failure>
    where
        B: serde::ser::Serialize + zbus::zvariant::DynamicType,
    {
        call(&self.conn, dest, path, iface, member, body, limit).await
    }

    async fn name_owner(&self, name: &str) -> Result<String, Failure> {
        let r = self
            .call(
                DBUS.0,
                DBUS.1,
                DBUS.2,
                "GetNameOwner",
                &(name,),
                self.cfg.call_timeout,
            )
            .await?;
        Ok(r.body().deserialize::<String>()?)
    }
}

enum BookCmd {
    Refresh,
    Retry,
    /// Close the book and end the task.
    Stop,
}

/// Runs until the handle is dropped.
pub(crate) async fn run(
    cfg: Config,
    tx: Sender<Event>,
    cmds: Receiver<Command>,
    ex: &LocalExecutor<'static>,
) {
    let cfg = Rc::new(cfg);
    let log = Log(cfg.log.clone());
    let shared = Rc::new(RefCell::new(Shared::default()));
    let mut delay = cfg.retry_min;
    let mut last_told: Option<Unavailable> = None;
    loop {
        let began = Instant::now();
        let end = session(&cfg, &log, &tx, &shared, &cmds, ex, &mut last_told).await;
        let reason = match end {
            Err(reason) => reason,
            Ok(()) => unreachable!("a session ends with a reason"),
        };
        if last_told != Some(reason) {
            let _ = tx.try_send(Event::Unavailable(reason));
            last_told = Some(reason);
        }
        delay = if began.elapsed() > STABLE {
            cfg.retry_min
        } else {
            delay
        };
        let wait = match reason {
            Unavailable::NotInstalled => cfg.poll_missing,
            _ => delay,
        };
        log.line(&format!(
            "unavailable reason={reason:?} retry_ms={}",
            wait.as_millis()
        ));
        // Only a retry request shortens the wait.
        let _ = future::or(
            async {
                Timer::after(wait).await;
            },
            async {
                while let Ok(c) = cmds.recv().await {
                    match c {
                        Command::Retry => return,
                        Command::Write(req) => {
                            crate::writer::dispatch(ex, &cfg, &log, &shared, req)
                        }
                        Command::Refresh => {}
                    }
                }
                future::pending::<()>().await
            },
        )
        .await;
        delay = (delay * 2).min(cfg.retry_max);
    }
}

fn pick_name(names: &[String], prefix: &str) -> Option<String> {
    names
        .iter()
        .filter_map(|n| {
            let version: u32 = n.strip_prefix(prefix)?.parse().ok()?;
            Some((version, n))
        })
        .max()
        .map(|(_, n)| n.clone())
}

async fn connect(cfg: &Config) -> Result<Connection, Failure> {
    let built = match &cfg.bus_address {
        Some(addr) => {
            zbus::connection::Builder::address(addr.as_str())?
                .build()
                .await
        }
        None => Connection::session().await,
    };
    Ok(built?)
}

pub(crate) async fn list_sources(
    conn: &Connection,
    sources_name: &str,
    limit: Duration,
) -> Result<Vec<RawSource>, Failure> {
    let reply = call(
        conn,
        sources_name,
        SOURCES_PATH,
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        &(),
        limit,
    )
    .await?;
    type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
    let objects: Objects = reply.body().deserialize()?;
    let mut out = Vec::new();
    for ifaces in objects.values() {
        let Some(props) = ifaces.get(SOURCE_IFACE) else {
            continue;
        };
        let text = |k: &str| {
            props
                .get(k)
                .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
        };
        let (Some(uid), Some(data)) = (text("UID"), text("Data")) else {
            continue;
        };
        out.push(RawSource {
            uid,
            data,
            status: text("ConnectionStatus").unwrap_or_default(),
        });
    }
    Ok(out)
}

struct BookTask {
    task: Task<()>,
    cmds: Sender<BookCmd>,
}

/// One connection's lifetime. Returns why it ended; it never ends well, because only the caller
/// dropping the handle stops the worker.
async fn session(
    cfg: &Rc<Config>,
    log: &Log,
    tx: &Sender<Event>,
    shared: &Rc<RefCell<Shared>>,
    cmds: &Receiver<Command>,
    ex: &LocalExecutor<'static>,
    last_told: &mut Option<Unavailable>,
) -> Result<(), Unavailable> {
    let started = Instant::now();
    let conn = match connect(cfg).await {
        Ok(c) => c,
        Err(f) => {
            log.line(&format!("no bus code={}", f.code()));
            return Err(Unavailable::NoBus);
        }
    };
    let mut ctx = Ctx {
        conn,
        cfg: cfg.clone(),
        log: log.clone(),
        tx: tx.clone(),
        shared: shared.clone(),
        factory: "".into(),
    };

    // Which versioned names exist, running or activatable.
    let mut names: Vec<String> = Vec::new();
    for member in ["ListNames", "ListActivatableNames"] {
        match ctx
            .call(DBUS.0, DBUS.1, DBUS.2, member, &(), cfg.call_timeout)
            .await
        {
            Ok(r) => names.extend(r.body().deserialize::<Vec<String>>().unwrap_or_default()),
            Err(f) => {
                log.line(&format!("{member} failed code={}", f.code()));
                return Err(Unavailable::NoBus);
            }
        }
    }
    let (Some(sources_name), Some(books_name)) = (
        pick_name(&names, SOURCES_PREFIX),
        pick_name(&names, BOOKS_PREFIX),
    ) else {
        return Err(Unavailable::NotInstalled);
    };
    ctx.factory = books_name.into();
    {
        let mut sh = shared.borrow_mut();
        sh.conn = Some(ctx.conn.clone());
        sh.sources_name = sources_name.clone();
        for e in sh.books.values_mut() {
            e.link = None;
        }
    }

    // The first call starts EDS if it is not running.
    let raws = match list_sources(&ctx.conn, &sources_name, cfg.call_timeout).await {
        Ok(r) => r,
        Err(f) => {
            log.line(&format!("source list failed code={}", f.code()));
            return Err(Unavailable::NotResponding);
        }
    };
    let owner = match ctx.name_owner(&sources_name).await {
        Ok(o) => o,
        Err(_) => return Err(Unavailable::ServiceLost),
    };
    let dbus = zbus::fdo::DBusProxy::new(&ctx.conn)
        .await
        .map_err(|_| Unavailable::NoBus)?;
    let mut owner_changes = dbus
        .receive_name_owner_changed_with_args(&[(0, sources_name.as_str())])
        .await
        .map_err(|_| Unavailable::ServiceLost)?;
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(owner.as_str())
        .and_then(|b| b.path_namespace(SOURCES_PATH))
        .map(|b| b.build())
        .map_err(|_| Unavailable::ServiceLost)?;
    let mut source_signals = MessageStream::for_match_rule(rule, &ctx.conn, None)
        .await
        .map_err(|_| Unavailable::ServiceLost)?;

    *last_told = None;
    ctx.emit(Event::Available);
    log.line(&format!(
        "connected sources={} setup_ms={}",
        raws.len(),
        started.elapsed().as_millis()
    ));

    let mut tasks: HashMap<String, BookTask> = HashMap::new();
    apply_sources(&ctx, ex, &mut tasks, &raws);
    let mut dirty: Option<Instant> = None;

    enum Tick {
        OwnerChanged,
        Signal(bool),
        Command(Option<Command>),
        Settled,
    }
    loop {
        let settle = async {
            match dirty {
                Some(since) => Timer::at(since + SETTLE).await,
                None => {
                    future::pending::<()>().await;
                    unreachable!()
                }
            };
            Tick::Settled
        };
        let tick = future::or(
            async {
                owner_changes.next().await;
                Tick::OwnerChanged
            },
            future::or(
                async { Tick::Command(cmds.recv().await.ok()) },
                future::or(settle, async {
                    Tick::Signal(source_signals.next().await.is_some())
                }),
            ),
        )
        .await;
        match tick {
            Tick::OwnerChanged | Tick::Signal(false) => return Err(Unavailable::ServiceLost),
            Tick::Signal(true) => {
                dirty.get_or_insert_with(Instant::now);
            }
            Tick::Settled => {
                dirty = None;
                match list_sources(&ctx.conn, &sources_name, cfg.call_timeout).await {
                    Ok(raws) => apply_sources(&ctx, ex, &mut tasks, &raws),
                    Err(f) => {
                        log.line(&format!("source list failed code={}", f.code()));
                        return Err(Unavailable::ServiceLost);
                    }
                }
            }
            Tick::Command(None) => future::pending::<()>().await,
            Tick::Command(Some(Command::Write(req))) => {
                crate::writer::dispatch(ex, cfg, log, shared, req);
            }
            Tick::Command(Some(c)) => {
                for t in tasks.values() {
                    let _ = t.cmds.try_send(match c {
                        Command::Refresh => BookCmd::Refresh,
                        _ => BookCmd::Retry,
                    });
                }
            }
        }
    }
}

/// Brings the books and their tasks in line with the registry's list.
fn apply_sources(
    ctx: &Ctx,
    ex: &LocalExecutor<'static>,
    tasks: &mut HashMap<String, BookTask>,
    raws: &[RawSource],
) {
    let wanted = address_books(raws);
    let wanted_uids: HashSet<&str> = wanted.iter().map(|b| b.uid.as_str()).collect();

    for src in &wanted {
        let uid = src.uid.clone();
        {
            let mut shared = ctx.shared.borrow_mut();
            match shared.books.get_mut(&uid) {
                Some(entry) => entry.src = src.clone(),
                None => {
                    shared
                        .books
                        .insert(uid.clone(), BookEntry::new(src.clone()));
                }
            }
        }
        ctx.publish(&uid);
        tasks.entry(uid.clone()).or_insert_with(|| {
            let (cmds, rx) = async_channel::unbounded();
            let task = ex.spawn(book_loop(ctx.clone(), uid, rx));
            BookTask { task, cmds }
        });
    }

    let gone: Vec<String> = ctx
        .shared
        .borrow()
        .books
        .keys()
        .filter(|u| !wanted_uids.contains(u.as_str()))
        .cloned()
        .collect();
    for uid in gone {
        if let Some(t) = tasks.remove(&uid) {
            // The task closes the book and ends by itself.
            let _ = t.cmds.try_send(BookCmd::Stop);
            t.task.detach();
        }
        let mut shared = ctx.shared.borrow_mut();
        if let Some(entry) = shared.books.remove(&uid)
            && entry.emitted.is_some()
        {
            ctx.emit(Event::BookGone { uid: uid.clone() });
        }
        shared.mirrors.remove(&uid);
        ctx.log
            .line(&format!("book removed books={}", shared.books.len()));
    }
}

enum Ended {
    Stopped,
    NameLost,
    Failed(String),
}

async fn book_loop(ctx: Ctx, uid: String, cmds: Receiver<BookCmd>) {
    let mut delay = ctx.cfg.retry_min;
    loop {
        let began = Instant::now();
        let ended = book_session(&ctx, &uid, &cmds).await;
        ctx.update(&uid, |e| e.link = None);
        match ended {
            Ended::Stopped => return,
            Ended::NameLost => {
                ctx.log.line("book service went away");
                delay = ctx.cfg.retry_min;
            }
            Ended::Failed(code) => {
                ctx.log.line(&format!(
                    "book failed code={code} retry_ms={}",
                    delay.as_millis()
                ));
                ctx.update(&uid, |e| {
                    e.failed = true;
                    e.opened = false;
                });
            }
        }
        if began.elapsed() > STABLE {
            delay = ctx.cfg.retry_min;
        }
        let waited = future::or(
            async {
                Timer::after(delay).await;
                None
            },
            async { Some(cmds.recv().await) },
        )
        .await;
        match waited {
            Some(Ok(BookCmd::Stop)) | Some(Err(_)) => return,
            _ => {}
        }
        delay = (delay * 2).min(ctx.cfg.retry_max);
    }
}

/// Opens the book and follows its view until something ends it.
async fn book_session(ctx: &Ctx, uid: &str, cmds: &Receiver<BookCmd>) -> Ended {
    match book_session_inner(ctx, uid, cmds).await {
        Ok(ended) => ended,
        Err(f) => Ended::Failed(f.code()),
    }
}

async fn book_session_inner(
    ctx: &Ctx,
    uid: &str,
    cmds: &Receiver<BookCmd>,
) -> Result<Ended, Failure> {
    let to = ctx.cfg.call_timeout;
    let began = Instant::now();
    let reply = ctx
        .call(
            &ctx.factory,
            FACTORY_PATH,
            FACTORY_IFACE,
            "OpenAddressBook",
            &(uid,),
            to,
        )
        .await?;
    let (path, name): (String, String) = reply.body().deserialize()?;
    ctx.call(&name, &path, BOOK_IFACE, "Open", &(), ctx.cfg.open_timeout)
        .await?;
    let writable: bool = get_property(&ctx.conn, &name, &path, BOOK_IFACE, "Writable", to).await?;
    let online: bool = get_property(&ctx.conn, &name, &path, BOOK_IFACE, "Online", to).await?;
    let remote = ctx
        .shared
        .borrow()
        .books
        .get(uid)
        .is_some_and(|e| e.src.backend != "local");
    let opened_ms = began.elapsed().as_millis();

    let owner = ctx.name_owner(&name).await?;
    let dbus = zbus::fdo::DBusProxy::new(&ctx.conn).await?;
    let mut owner_changes = dbus
        .receive_name_owner_changed_with_args(&[(0, name.as_str())])
        .await?;
    let props_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(owner.as_str())?
        .path(path.as_str())?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    let mut props = MessageStream::for_match_rule(props_rule, &ctx.conn, None).await?;
    let error_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(owner.as_str())?
        .path(path.as_str())?
        .interface(BOOK_IFACE)?
        .member("Error")?
        .build();
    let mut book_errors = MessageStream::for_match_rule(error_rule, &ctx.conn, None).await?;

    let reply = ctx
        .call(&name, &path, BOOK_IFACE, "GetView", &(MATCH_ALL,), to)
        .await?;
    let view_path: OwnedObjectPath = reply.body().deserialize()?;
    let view_path = view_path.as_str().to_string();
    let view_rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(owner.as_str())?
        .path(view_path.as_str())?
        .interface(VIEW_IFACE)?
        .build();
    let mut view = MessageStream::for_match_rule(view_rule, &ctx.conn, None).await?;
    ctx.call(
        &name,
        &view_path,
        VIEW_IFACE,
        "SetFlags",
        &(NOTIFY_INITIAL,),
        to,
    )
    .await?;

    ctx.shared
        .borrow_mut()
        .mirrors
        .entry(uid.to_string())
        .or_default()
        .begin_load();
    ctx.update(uid, |e| {
        e.writable = writable;
        e.online = online;
        e.link = Some(Link {
            name: name.clone(),
            path: path.clone(),
            remote,
        });
        e.opened = true;
        e.loaded = false;
        e.failed = false;
    });
    ctx.call(&name, &view_path, VIEW_IFACE, "Start", &(), to)
        .await?;
    ctx.log.line(&format!(
        "book opened ms={opened_ms} writable={writable} online={online}"
    ));

    let mut cards_seen = 0usize;
    enum Got {
        Owner,
        Cmd(Option<BookCmd>),
        Props(Option<zbus::Result<Message>>),
        BookError(Option<zbus::Result<Message>>),
        View(Option<zbus::Result<Message>>),
    }
    loop {
        let got = future::or(
            async {
                owner_changes.next().await;
                Got::Owner
            },
            future::or(
                async { Got::Cmd(cmds.recv().await.ok()) },
                future::or(
                    async { Got::Props(props.next().await) },
                    future::or(async { Got::BookError(book_errors.next().await) }, async {
                        Got::View(view.next().await)
                    }),
                ),
            ),
        )
        .await;
        match got {
            Got::Owner | Got::Props(None) | Got::View(None) => return Ok(Ended::NameLost),
            Got::Cmd(None) | Got::Cmd(Some(BookCmd::Stop)) => {
                // Best effort: the book is going away either way.
                let _ = ctx
                    .call(&name, &view_path, VIEW_IFACE, "Stop", &(), to)
                    .await;
                let _ = ctx.call(&name, &path, BOOK_IFACE, "Close", &(), to).await;
                return Ok(Ended::Stopped);
            }
            Got::Cmd(Some(BookCmd::Refresh)) => {
                let t = Instant::now();
                match ctx.call(&name, &path, BOOK_IFACE, "Refresh", &(), to).await {
                    Ok(_) => ctx
                        .log
                        .line(&format!("refresh ok ms={}", t.elapsed().as_millis())),
                    Err(f) => ctx.log.line(&format!("refresh failed code={}", f.code())),
                }
            }
            Got::Cmd(Some(BookCmd::Retry)) => {}
            Got::Props(Some(Ok(msg))) => {
                let body = msg.body();
                if let Ok((_, changed, _)) =
                    body.deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>()
                {
                    let flag = |k: &str| changed.get(k).and_then(|v| bool::try_from(v).ok());
                    let (online, writable) = (flag("Online"), flag("Writable"));
                    ctx.update(uid, |e| {
                        if let Some(o) = online {
                            e.online = o;
                        }
                        if let Some(w) = writable {
                            e.writable = w;
                        }
                    });
                }
            }
            Got::BookError(Some(Ok(m))) => {
                // A refused upload (400, 413, 415, 422) means the server was reached and said no to some card.
                let rejection = m
                    .body()
                    .deserialize::<String>()
                    .is_ok_and(|t| is_put_refusal(&t));
                ctx.log
                    .line(&format!("book error signal http_rejection={rejection}"));
                ctx.update(uid, |e| {
                    e.watch.errors += 1;
                    e.watch.rejections += u32::from(rejection);
                });
            }
            Got::BookError(_) => return Ok(Ended::NameLost),
            Got::Props(Some(Err(_))) | Got::View(Some(Err(_))) => return Ok(Ended::NameLost),
            Got::View(Some(Ok(msg))) => {
                if let Some(code) = handle_view_message(ctx, uid, &msg, &mut cards_seen, began)? {
                    return Ok(Ended::Failed(code));
                }
            }
        }
    }
}

/// Applies one view signal. Returns a code when the view reports a failure.
fn handle_view_message(
    ctx: &Ctx,
    uid: &str,
    msg: &Message,
    cards_seen: &mut usize,
    began: Instant,
) -> Result<Option<String>, Failure> {
    let header = msg.header();
    let Some(member) = header.member() else {
        return Ok(None);
    };
    let body = msg.body();
    match member.as_str() {
        "ObjectsAdded" | "ObjectsModified" => {
            let cards: Vec<String> = body.deserialize()?;
            *cards_seen += cards.len();
            let delta = ctx
                .shared
                .borrow_mut()
                .mirrors
                .entry(uid.to_string())
                .or_default()
                .upsert(cards);
            if delta.skipped > 0 {
                ctx.log
                    .line(&format!("cards without uid skipped={}", delta.skipped));
            }
            send_cards(ctx, uid, delta.added, delta.changed, Vec::new());
        }
        "ObjectsRemoved" => {
            let uids: Vec<String> = body.deserialize()?;
            let removed = ctx
                .shared
                .borrow_mut()
                .mirrors
                .entry(uid.to_string())
                .or_default()
                .remove(uids);
            send_cards(ctx, uid, Vec::new(), Vec::new(), removed);
        }
        "Progress" => {
            let (percent, message): (u32, String) = body.deserialize()?;
            ctx.log.line(&format!(
                "view progress percent={percent} message_len={}",
                message.len()
            ));
            if message.is_empty() {
                ctx.update(uid, |e| e.watch.progress_empty = true);
            }
        }
        "Complete" => {
            let (error, _): (String, String) = body.deserialize()?;
            if !error.is_empty() {
                return Ok(Some(sanitize(&error)));
            }
            let (stale, total) = {
                let mut shared = ctx.shared.borrow_mut();
                let m = shared.mirrors.entry(uid.to_string()).or_default();
                let was_loading = m.loading();
                (was_loading.then(|| m.finish_load()), m.len())
            };
            if let Some(stale) = stale {
                send_cards(ctx, uid, Vec::new(), Vec::new(), stale);
                ctx.emit(Event::FirstLoadFinished {
                    book: uid.to_string(),
                });
                ctx.update(uid, |e| e.loaded = true);
                ctx.log.line(&format!(
                    "first load finished cards={total} received={cards_seen} ms={}",
                    began.elapsed().as_millis()
                ));
            }
        }
        _ => {}
    }
    Ok(None)
}

/// Sends the lists as events of at most `batch_size` cards each, added first.
fn send_cards(
    ctx: &Ctx,
    book: &str,
    added: Vec<String>,
    changed: Vec<String>,
    removed: Vec<String>,
) {
    for event in card_events(book, added, changed, removed, ctx.cfg.batch_size) {
        ctx.emit(event);
    }
}

fn card_events(
    book: &str,
    added: Vec<String>,
    changed: Vec<String>,
    removed: Vec<String>,
    size: usize,
) -> Vec<Event> {
    let size = size.max(1);
    let batch = |added: &[String], changed: &[String], removed: &[String]| {
        Event::Cards(CardBatch {
            book: book.to_string(),
            added: added.to_vec(),
            changed: changed.to_vec(),
            removed: removed.to_vec(),
        })
    };
    let mut out = Vec::new();
    out.extend(added.chunks(size).map(|c| batch(c, &[], &[])));
    out.extend(changed.chunks(size).map(|c| batch(&[], c, &[])));
    out.extend(removed.chunks(size).map(|c| batch(&[], &[], c)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_highest_version_of_a_service_name_wins() {
        let n = names(&[
            "org.gnome.evolution.dataserver.Sources5",
            "org.gnome.evolution.dataserver.Sources12",
            "org.gnome.evolution.dataserver.Sources",
            "org.gnome.evolution.dataserver.SourcesX",
            "org.gnome.evolution.dataserver.Calendar8",
        ]);
        assert_eq!(
            pick_name(&n, SOURCES_PREFIX).as_deref(),
            Some("org.gnome.evolution.dataserver.Sources12")
        );
        assert_eq!(pick_name(&n, BOOKS_PREFIX), None);
    }

    fn strings(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cards_go_out_in_batches_of_one_kind_added_first() {
        let events = card_events(
            "b",
            strings(&["a1", "a2", "a3"]),
            strings(&["c1"]),
            strings(&["r1", "r2", "r3"]),
            2,
        );
        let batch = |added: &[&str], changed: &[&str], removed: &[&str]| {
            Event::Cards(CardBatch {
                book: "b".into(),
                added: strings(added),
                changed: strings(changed),
                removed: strings(removed),
            })
        };
        assert_eq!(
            events,
            vec![
                batch(&["a1", "a2"], &[], &[]),
                batch(&["a3"], &[], &[]),
                batch(&[], &["c1"], &[]),
                batch(&[], &[], &["r1", "r2"]),
                batch(&[], &[], &["r3"]),
            ]
        );
        assert!(card_events("b", vec![], vec![], vec![], 2).is_empty());
        // A size of zero still makes progress.
        assert_eq!(
            card_events("b", strings(&["a1", "a2"]), vec![], vec![], 0).len(),
            2
        );
    }

    #[test]
    fn a_book_with_a_failure_reports_error_before_loading() {
        let src = BookSource {
            uid: "u".into(),
            name: "n".into(),
            account: "".into(),
            status: "".into(),
            needs_sign_in: false,
            backend: "local".into(),
        };
        let mut e = BookEntry::new(src);
        assert_eq!(e.status(), Status::Loading);
        e.opened = true;
        e.loaded = true;
        assert_eq!(e.status(), Status::Ready);
        e.online = false;
        assert_eq!(e.status(), Status::Offline);
        e.failed = true;
        assert_eq!(e.status(), Status::Error);
        e.src.needs_sign_in = true;
        assert_eq!(e.status(), Status::NeedsSignIn);
    }
}
