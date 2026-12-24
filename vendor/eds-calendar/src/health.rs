//! Whether each online account works: signed out, out of reach, or failing in another way.
//!
//! EDS answers reads from its saved copy while an account is broken, so a read cannot tell. [`watch`]
//! follows what can: GNOME Online Accounts' `AttentionNeeded`, the registry's `ConnectionStatus` and
//! `CredentialsRequired` signal, the `Error` signal of open calendars and address books, and
//! NetworkManager's state. It only reads account properties; it never asks for a token or a password,
//! and it logs counts, never account names or the text of an error.
//!
//! An error EDS announces stays until the source connects, the account stops needing attention, the
//! network comes back, [`Watch::forget`] is called, or two of the source's fetches have passed without a
//! word of it: a lasting one is announced again on each fetch. What a source of an Online Accounts account
//! announced before the watcher started counts only while the source still tries to connect.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_channel::{Receiver, Sender};
use zbus::MatchRule;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator, Proxy, connection};
use zbus::message::Type;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::client::{Client, Error, SOURCES_NAME, code};
use crate::log::Log;
use crate::source::{self, RawSource, key_value};
use crate::watch::{Ticker, is_tick, next_pause, pause, wake};
use crate::worker::Config;

const GOA_NAME: &str = "org.gnome.OnlineAccounts";
const GOA_PATH: &str = "/org/gnome/OnlineAccounts";
const GOA_ACCOUNT: &str = "org.gnome.OnlineAccounts.Account";
const CAL_IFACE: &str = "org.gnome.evolution.dataserver.Calendar";
const BOOK_IFACE: &str = "org.gnome.evolution.dataserver.AddressBook";
const SOURCE_IFACE: &str = "org.gnome.evolution.dataserver.Source";
const SOURCES_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
const NM_NAME: &str = "org.freedesktop.NetworkManager";
const AWAITING: &str = "awaiting-credentials";
/// How often the watcher looks at what only time changes.
const TICK: Duration = Duration::from_secs(10);
/// How long a source has to wait for credentials before it counts: it does so at every connection, while EDS
/// looks them up.
const SETTLE: Duration = Duration::from_secs(10);
/// How long EDS has to try a source again after its failure was forgotten.
const RETRY_GRACE: Duration = Duration::from_secs(60);
/// The key file sections that make a source hold something a person looks at.
const CONTENT: [&str; 4] = ["Calendar", "Task List", "Address Book", "Memo List"];

/// How an account is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Fine,
    /// Signed out: only signing in again in Online Accounts helps.
    NeedsSignIn,
    /// No network, or the server does not answer. It passes on its own.
    Unreachable,
    /// Something else failed, in EDS's words. They can name the account: show them, never log them.
    Error(String),
}

/// One account that has calendars, task lists or address books.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The account's EDS source UID, the same as [`crate::Source::account_uid`].
    pub uid: String,
    /// The account's display name.
    pub name: String,
    /// The provider as Online Accounts names it ("Google"); empty for an account it does not hold.
    pub provider: String,
    pub state: State,
}

/// The part of an Online Accounts account that is read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Goa {
    id: String,
    provider: String,
    attention: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    /// Waiting for a password nobody has given.
    Asked,
    Rejected,
    /// There is no token in the keyring: only signing in puts one there.
    NoToken,
    Unreachable,
    Message(String),
}

#[derive(Debug, Clone)]
struct Told {
    what: Failure,
    at: Instant,
    /// It counts from here on.
    from: Instant,
    /// Said before the watcher listened, so perhaps long ago.
    old: bool,
}

impl Told {
    fn now(what: Failure, now: Instant) -> Told {
        Told {
            what,
            at: now,
            from: now,
            old: false,
        }
    }
}

/// What is known so far, and the accounts it adds up to.
#[derive(Debug)]
struct Book {
    sources: Vec<RawSource>,
    goa: Vec<Goa>,
    online: bool,
    /// The last failure each source announced.
    failures: HashMap<String, Told>,
}

impl Default for Book {
    fn default() -> Self {
        Book {
            sources: Vec::new(),
            goa: Vec::new(),
            online: true,
            failures: HashMap::new(),
        }
    }
}

fn parent<'a>(by_uid: &HashMap<&str, &'a RawSource>, s: &RawSource) -> Option<&'a RawSource> {
    key_value(&s.data, "Data Source", "Parent")
        .and_then(|p| by_uid.get(p).copied())
        .filter(|p| p.uid != s.uid && !p.uid.ends_with("-stub"))
}

/// The source and its parents up to the account, the source first.
fn chain<'a>(by_uid: &HashMap<&str, &'a RawSource>, s: &'a RawSource) -> Vec<&'a RawSource> {
    let mut out = vec![s];
    while out.len() < 8 {
        match parent(by_uid, out[out.len() - 1]) {
            Some(p) => out.push(p),
            None => break,
        }
    }
    out
}

fn goa_id(s: &RawSource) -> Option<&str> {
    key_value(&s.data, "GNOME Online Accounts", "AccountId")
}

/// Whether an error's text says the server was not reached. EDS translates its messages, so the text only
/// helps in English; see [`is_network_error`].
fn is_network(message: &str) -> bool {
    let m = message.to_lowercase();
    [
        "could not resolve",
        "couldn't resolve",
        "error resolving",
        "name or service not known",
        "temporary failure in name resolution",
        "network is unreachable",
        "network unreachable",
        "no route to host",
        "connection refused",
        "connection reset",
        "could not connect",
        "timed out",
    ]
    .iter()
    .any(|p| m.contains(p))
}

/// Whether an error's D-Bus name says the server was not reached. GLib names its own errors by domain and code.
/// `refused_is_auth`: EDS's own OAuth2 code reports a refresh token that no longer works as a refused connection.
fn is_network_error(name: &str, refused_is_auth: bool) -> bool {
    let Some(rest) = name.strip_prefix("org.gtk.GDBus.UnmappedGError.Quark._") else {
        return false;
    };
    let Some((domain, code)) = rest.split_once(".Code") else {
        return false;
    };
    match domain {
        "g_2dresolver_2derror_2dquark" => true,
        "g_2dio_2derror_2dquark" => match code.parse::<u32>() {
            Ok(39) => !refused_is_auth,
            // Timed out; host not found; host or network unreachable; proxy failed; connection closed; not connected.
            Ok(24 | 28 | 37 | 38 | 40 | 44 | 45) => true,
            _ => false,
        },
        _ => false,
    }
}

/// Whether an error says that no token is stored. EDS translates its messages, so this only helps in English.
fn is_no_token(message: &str) -> bool {
    message
        .to_lowercase()
        .contains("no credentials found in the keyring")
}

/// Whether a request for credentials only means that the server forbids what was asked of it, such as a change
/// to a list that is read-only there. EDS makes "authentication required" of a 403 on a connection without a
/// password, and the source then waits for one until something connects it again. It translates the message
/// around the number. A 403 to the connecting itself keeps its own error name, and does need a password.
fn is_forbidden_request(name: &str, message: &str) -> bool {
    name == "org.gtk.GDBus.UnmappedGError.Quark._e_2dclient_2derror_2dquark.Code5"
        && message
            .split(|c: char| !c.is_ascii_digit())
            .any(|n| n == "403")
}

fn has_content(s: &RawSource) -> bool {
    CONTENT
        .iter()
        .any(|c| s.data.lines().any(|l| l.trim() == format!("[{c}]")))
}

/// The longest an announced error is believed without being announced again.
fn believed_for(s: &RawSource) -> Duration {
    // EDS's default is an hour.
    let minutes = key_value(&s.data, "Refresh", "IntervalMinutes")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|m| *m > 0)
        .unwrap_or(60)
        .min(24 * 60);
    Duration::from_secs(60 * (2 * minutes + 5))
}

impl Book {
    fn set_sources(&mut self, sources: Vec<RawSource>, now: Instant) {
        let old = std::mem::replace(&mut self.sources, sources);
        self.failures
            .retain(|uid, _| self.sources.iter().any(|s| s.uid == *uid));
        let changed: Vec<(String, String)> = self
            .sources
            .iter()
            .filter(|s| {
                let was = old.iter().find(|o| o.uid == s.uid);
                was.is_none_or(|o| o.status != s.status)
            })
            .map(|s| (s.uid.clone(), s.status.clone()))
            .collect();
        for (uid, status) in changed {
            self.status_changed(&uid, &status, now);
        }
    }

    fn set_status(&mut self, uid: &str, status: &str, now: Instant) {
        let Some(s) = self.sources.iter_mut().find(|s| s.uid == uid) else {
            return;
        };
        if s.status != status {
            s.status = status.to_string();
            self.status_changed(uid, status, now);
        }
    }

    fn status_changed(&mut self, uid: &str, status: &str, now: Instant) {
        match status {
            "connected" => {
                self.failures.remove(uid);
                self.token_works(uid);
                self.outweighs_the_past(uid);
            }
            AWAITING => self.asked(uid, now, false),
            // Still the same attempt.
            "connecting" => {}
            _ => self.not_asked(uid),
        }
    }

    /// A source that connects shows that its account has a token again, also for the parts of the account
    /// that never connect themselves.
    fn token_works(&mut self, uid: &str) {
        let by_uid: HashMap<&str, &RawSource> =
            self.sources.iter().map(|s| (s.uid.as_str(), s)).collect();
        let Some(s) = by_uid.get(uid) else { return };
        let above: Vec<&str> = chain(&by_uid, s).iter().map(|p| p.uid.as_str()).collect();
        self.failures
            .retain(|uid, told| told.what != Failure::NoToken || !above.contains(&uid.as_str()));
    }

    /// The sources of the account `uid` belongs to, and whether Online Accounts holds that account.
    fn account_of(&self, uid: &str) -> (Vec<&RawSource>, bool) {
        let by_uid: HashMap<&str, &RawSource> =
            self.sources.iter().map(|s| (s.uid.as_str(), s)).collect();
        let top = |s| chain(&by_uid, s).pop().expect("a chain has its source");
        let Some(account) = by_uid.get(uid).copied().map(top) else {
            return (Vec::new(), false);
        };
        let members = self
            .sources
            .iter()
            .filter(|s| top(s).uid == account.uid)
            .collect();
        (members, goa_id(account).is_some())
    }

    /// A part of an Online Accounts account that connects shows that the account signs in: what was said
    /// of the others before anyone listened is over, and so is a refusal. A part that is still refused says
    /// so again at its next fetch.
    fn outweighs_the_past(&mut self, uid: &str) {
        let (members, held) = self.account_of(uid);
        if !held {
            return;
        }
        let theirs: Vec<String> = members.iter().map(|s| s.uid.clone()).collect();
        self.failures.retain(|uid, told| {
            let refused = matches!(told.what, Failure::Rejected | Failure::NoToken);
            !(theirs.contains(uid) && (told.old || refused))
        });
    }

    /// Takes what the source at `uid` last said before the watcher listened, if it may still be true: not
    /// when Online Accounts is satisfied enough for another part of the account to be connected.
    fn replayed(&mut self, uid: &str, reason: &str, name: &str, message: &str, now: Instant) {
        let (members, held) = self.account_of(uid);
        if !self.replays(uid) || (held && members.iter().any(|s| s.status == "connected")) {
            return;
        }
        self.credentials_required(uid, reason, name, message, now);
        if let Some(told) = self.failures.get_mut(uid) {
            told.old = true;
        }
    }

    /// The source waits for credentials. `replace`: also when a failure is known already.
    fn asked(&mut self, uid: &str, now: Instant, replace: bool) {
        let keep = match self.failures.get(uid).map(|t| &t.what) {
            None => false,
            Some(Failure::Asked | Failure::Rejected | Failure::NoToken) => true,
            Some(_) => !replace,
        };
        if !keep {
            self.failures.insert(
                uid.to_string(),
                Told {
                    what: Failure::Asked,
                    at: now,
                    from: now + SETTLE,
                    old: false,
                },
            );
        }
    }

    /// The source does not wait for credentials, or needs none.
    fn not_asked(&mut self, uid: &str) {
        if self
            .failures
            .get(uid)
            .is_some_and(|t| t.what == Failure::Asked)
        {
            self.failures.remove(uid);
        }
    }

    /// Forgets the failures of the sources `which` picks. A source that still waits for credentials keeps
    /// its failure, unheard until EDS has had time to try again: its status alone does not say what is wrong.
    fn start_over(&mut self, now: Instant, which: impl Fn(&str) -> bool) {
        let waiting: Vec<&str> = self
            .sources
            .iter()
            .filter(|s| matches!(s.status.as_str(), AWAITING | "connecting"))
            .map(|s| s.uid.as_str())
            .collect();
        self.failures.retain(|uid, told| {
            if !which(uid) {
                return true;
            }
            told.from = now + RETRY_GRACE;
            waiting.contains(&uid.as_str())
        });
    }

    fn set_goa(&mut self, goa: Vec<Goa>) {
        let signed_in: Vec<&str> = goa
            .iter()
            .filter(|a| !a.attention && self.goa.iter().any(|o| o.id == a.id && o.attention))
            .map(|a| a.id.as_str())
            .collect();
        if !signed_in.is_empty() {
            let by_uid = self.sources.iter().map(|s| (s.uid.as_str(), s)).collect();
            let theirs: Vec<String> = self
                .sources
                .iter()
                .filter(|s| {
                    chain(&by_uid, s)
                        .iter()
                        .any(|p| goa_id(p).is_some_and(|id| signed_in.contains(&id)))
                })
                .map(|s| s.uid.clone())
                .collect();
            // All of it was said while signed out. What is still wrong is announced again.
            self.failures
                .retain(|uid, _| !theirs.iter().any(|t| t == uid));
        }
        self.goa = goa;
    }

    fn set_online(&mut self, online: bool, now: Instant) {
        if online && !self.online {
            self.start_over(now, |_| true);
        }
        self.online = online;
    }

    /// Whether what the source at `uid` announced before anyone listened may still be true. A source that
    /// is connected is well. One of an Online Accounts account that has given up connecting keeps what it
    /// last said long after the fault is gone, and Online Accounts itself says when a sign-in is needed.
    fn replays(&self, uid: &str) -> bool {
        let by_uid: HashMap<&str, &RawSource> =
            self.sources.iter().map(|s| (s.uid.as_str(), s)).collect();
        by_uid.get(uid).is_some_and(|s| match s.status.as_str() {
            "" | "connected" => false,
            "disconnected" => !chain(&by_uid, s).iter().any(|p| goa_id(p).is_some()),
            _ => true,
        })
    }

    fn credentials_required(
        &mut self,
        uid: &str,
        reason: &str,
        name: &str,
        message: &str,
        now: Instant,
    ) {
        let method = self
            .sources
            .iter()
            .find(|s| s.uid == uid)
            .and_then(|s| key_value(&s.data, "Authentication", "Method"));
        let oauth2 = !matches!(method, None | Some("" | "none" | "plain/password"));
        let what = match reason {
            "required" if is_forbidden_request(name, message) => return self.not_asked(uid),
            // EDS looks credentials up itself first and says this when it found none.
            "required" => return self.asked(uid, now, true),
            "" => return,
            // EDS also says "rejected" when the server refused the connection.
            _ if is_no_token(message) => Failure::NoToken,
            _ if is_network_error(name, oauth2) || is_network(message) => Failure::Unreachable,
            "rejected" => Failure::Rejected,
            _ if message.is_empty() => return,
            _ => Failure::Message(message.to_string()),
        };
        self.failures.insert(uid.to_string(), Told::now(what, now));
    }

    fn error(&mut self, uid: &str, message: &str, now: Instant) {
        // Why the source does not connect says more than what failed because of it.
        let known = self.failures.get(uid).is_some_and(|t| {
            matches!(
                t.what,
                Failure::Asked | Failure::Rejected | Failure::NoToken
            )
        });
        if message.is_empty() || known {
            return;
        }
        let what = if is_no_token(message) {
            Failure::NoToken
        } else if is_network(message) {
            Failure::Unreachable
        } else {
            Failure::Message(message.to_string())
        };
        self.failures.insert(uid.to_string(), Told::now(what, now));
    }

    fn forget(&mut self, now: Instant) {
        self.start_over(now, |_| true);
    }

    /// Drops the errors that were not announced again when they should have been.
    fn expire(&mut self, now: Instant) {
        let sources = &self.sources;
        self.failures.retain(|uid, told| {
            let Some(s) = sources.iter().find(|s| s.uid == *uid) else {
                return false;
            };
            !matches!(
                told.what,
                Failure::NoToken | Failure::Unreachable | Failure::Message(_)
            ) || s.status == AWAITING
                || now.duration_since(told.at) < believed_for(s)
        });
    }

    fn state(&self, members: &[&RawSource], held: bool, goa: Option<&Goa>, now: Instant) -> State {
        if goa.is_some_and(|a| a.attention) {
            return State::NeedsSignIn;
        }
        if !self.online {
            return State::Unreachable;
        }
        let told: Vec<(&RawSource, &Failure)> = members
            .iter()
            .filter_map(|s| Some((*s, self.failures.get(&s.uid)?)))
            .filter(|(_, t)| t.from <= now)
            .map(|(s, t)| (s, &t.what))
            .collect();
        let failures: Vec<&Failure> = told.iter().map(|(_, f)| *f).collect();
        // Nobody types a password for an account Online Accounts holds: it says so itself when one is needed.
        if failures.iter().any(|f| {
            matches!(f, Failure::Rejected | Failure::NoToken) || (**f == Failure::Asked && !held)
        }) {
            return State::NeedsSignIn;
        }
        let message = failures.iter().find_map(|f| match f {
            Failure::Message(m) => Some(m),
            _ => None,
        });
        match message {
            Some(m) => State::Error(match failing_part(members, &told, m) {
                Some(part) => format!("{part}: {m}"),
                None => m.clone(),
            }),
            None if failures.contains(&&Failure::Unreachable) => State::Unreachable,
            None => State::Fine,
        }
    }

    /// Every account with something enabled in it, ordered by name.
    fn accounts(&self, now: Instant) -> Vec<Account> {
        let by_uid: HashMap<&str, &RawSource> =
            self.sources.iter().map(|s| (s.uid.as_str(), s)).collect();
        let enabled = |s: &RawSource| key_value(&s.data, "Data Source", "Enabled") != Some("false");
        let mut members: BTreeMap<&str, Vec<&RawSource>> = BTreeMap::new();
        let mut content: Vec<&str> = Vec::new();
        for s in &self.sources {
            let chain = chain(&by_uid, s);
            let top = chain[chain.len() - 1];
            if top.uid.ends_with("-stub") || !chain.iter().all(|p| enabled(p)) {
                continue;
            }
            members.entry(top.uid.as_str()).or_default().push(s);
            if (chain.len() > 1 || source::is_remote(&s.data)) && has_content(s) {
                content.push(top.uid.as_str());
            }
        }
        let mut out: Vec<Account> = members
            .iter()
            .filter(|(uid, _)| content.contains(uid))
            .map(|(uid, members)| {
                let top = by_uid[uid];
                let goa = goa_id(top).and_then(|id| self.goa.iter().find(|a| a.id == id));
                Account {
                    uid: uid.to_string(),
                    name: key_value(&top.data, "Data Source", "DisplayName")
                        .unwrap_or("")
                        .to_string(),
                    provider: goa.map(|a| a.provider.clone()).unwrap_or_default(),
                    state: self.state(members, goa_id(top).is_some(), goa, now),
                }
            })
            .collect();
        out.sort_by(|a, b| (&a.name, &a.uid).cmp(&(&b.name, &b.uid)));
        out
    }
}

/// The names of the calendars, lists and address books that said `message`, when the account has others
/// that did not.
fn failing_part(
    members: &[&RawSource],
    told: &[(&RawSource, &Failure)],
    message: &str,
) -> Option<String> {
    let name = |s: &RawSource| key_value(&s.data, "Data Source", "DisplayName").map(str::to_string);
    let failing: Vec<&RawSource> = told
        .iter()
        .filter(|(s, f)| matches!(f, Failure::Message(m) if m == message) && has_content(s))
        .map(|(s, _)| *s)
        .collect();
    if failing.len() >= members.iter().filter(|s| has_content(s)).count() {
        return None;
    }
    let names: Vec<String> = failing.iter().filter_map(|s| name(s)).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// What to call `account` in a sentence: its provider ("Google"), with the account's own name when another
/// account in `all` has the same one.
pub fn label(account: &Account, all: &[Account]) -> String {
    let twin = |o: &Account| o.uid != account.uid && o.provider == account.provider;
    if account.provider.is_empty() {
        account.name.clone()
    } else if all.iter().any(twin) {
        format!("{} ({})", account.provider, account.name)
    } else {
        account.provider.clone()
    }
}

/// A running watcher. Dropping it ends it.
pub struct Watch {
    reports: Receiver<Vec<Account>>,
    stop: Arc<AtomicBool>,
    forget: Arc<AtomicBool>,
    waker: Waker,
}

/// The connection the watcher listens on, while it has one.
type Waker = Arc<Mutex<Option<Connection>>>;

fn wake_up(waker: &Waker) {
    if let Some(conn) = waker.lock().ok().and_then(|c| c.clone()) {
        let _ = wake(&conn);
    }
}

impl Watch {
    /// Every account and its state: once at the start, then whenever anything about them changes.
    pub fn reports(&self) -> &Receiver<Vec<Account>> {
        &self.reports
    }

    /// Drops the errors EDS has announced, for a user who asks for everything to be read again.
    pub fn forget(&self) {
        self.forget.store(true, Ordering::Relaxed);
        wake_up(&self.waker);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        wake_up(&self.waker);
    }
}

/// Follows the accounts on the bus of `config`. When an account starts working again, its calendars and
/// task lists are asked to fetch from the server.
pub fn watch(config: &Config) -> Watch {
    let (tx, reports) = async_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let forget = Arc::new(AtomicBool::new(false));
    let waker = Waker::default();
    let (config, flag, forgotten) = (config.clone(), stop.clone(), forget.clone());
    let wakes = waker.clone();
    std::thread::Builder::new()
        .name("eds-health".into())
        .spawn(move || {
            let log = Log(config.log.clone());
            let mut book = Book::default();
            let mut sent: Option<Vec<Account>> = None;
            let mut wait = Duration::ZERO;
            while !flag.load(Ordering::Relaxed) {
                let started = Instant::now();
                let r = follow(
                    &config, &mut book, &mut sent, &tx, &flag, &forgotten, &wakes,
                );
                if let Ok(mut w) = wakes.lock() {
                    *w = None;
                }
                if let Err(e) = r {
                    log.line(&format!("account watch failed: {e}"));
                }
                wait = next_pause(wait, started.elapsed());
                pause(&flag, wait);
            }
        })
        .expect("the account watcher starts");
    Watch {
        reports,
        stop,
        forget,
        waker,
    }
}

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

fn managed(conn: &Connection, name: &str, path: &str) -> Result<Objects, Error> {
    let om = Proxy::new(conn, name, path, "org.freedesktop.DBus.ObjectManager").map_err(code)?;
    om.call("GetManagedObjects", &()).map_err(code)
}

fn text(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
}

/// The registry's sources, and the UID behind each object path.
fn read_sources(conn: &Connection) -> Result<(Vec<RawSource>, HashMap<String, String>), Error> {
    let objects = managed(conn, SOURCES_NAME, SOURCES_PATH)?;
    let mut sources = Vec::new();
    let mut paths = HashMap::new();
    for (path, ifaces) in &objects {
        let Some(props) = ifaces.get(SOURCE_IFACE) else {
            continue;
        };
        let (Some(uid), Some(data)) = (text(props, "UID"), text(props, "Data")) else {
            continue;
        };
        paths.insert(path.to_string(), uid.clone());
        let status = text(props, "ConnectionStatus").unwrap_or_default();
        sources.push(RawSource { uid, data, status });
    }
    sources.sort_by(|a, b| a.uid.cmp(&b.uid));
    Ok((sources, paths))
}

/// The accounts of Online Accounts; None when it does not answer.
fn read_goa(conn: &Connection) -> Option<Vec<Goa>> {
    let objects = managed(conn, GOA_NAME, GOA_PATH).ok()?;
    let accounts = objects
        .values()
        .filter_map(|ifaces| {
            let props = ifaces.get(GOA_ACCOUNT)?;
            Some(Goa {
                id: text(props, "Id")?,
                provider: text(props, "ProviderName").unwrap_or_default(),
                attention: props
                    .get("AttentionNeeded")
                    .and_then(|v| bool::try_from(v).ok())
                    .unwrap_or(false),
            })
        })
        .collect();
    Some(accounts)
}

/// Why the source at `path` last asked for credentials: the reason, the error's D-Bus name and its text.
fn last_request(conn: &Connection, path: &str) -> Option<(String, String, String)> {
    let reply = conn
        .call_method(
            Some(SOURCES_NAME),
            path,
            Some(SOURCE_IFACE),
            "GetLastCredentialsRequiredArguments",
            &(),
        )
        .ok()?;
    let (reason, _, _, name, message): (String, String, String, String, String) =
        reply.body().deserialize().ok()?;
    Some((reason, name, message))
}

/// NetworkManager's state, followed on a thread of its own. Dropping it ends the thread.
struct Network {
    online: Arc<AtomicBool>,
    system: Option<Connection>,
}

impl Network {
    /// Wakes `listener` when the network comes or goes. Without NetworkManager there is always a network.
    fn follow(listener: &Connection, timeout: Duration) -> Network {
        let online = Arc::new(AtomicBool::new(true));
        let system = connection::Builder::system()
            .and_then(|b| b.method_timeout(timeout).build())
            .ok()
            .filter(|c| Network::start(c, listener.clone(), online.clone()).is_ok());
        Network { online, system }
    }

    fn start(
        system: &Connection,
        listener: Connection,
        online: Arc<AtomicBool>,
    ) -> zbus::Result<()> {
        let messages = MessageIterator::from(system.clone());
        let dbus = DBusProxy::new(system)?;
        let signal = || MatchRule::builder().msg_type(Type::Signal);
        dbus.add_match_rule(
            signal()
                .sender(NM_NAME)?
                .interface(NM_NAME)?
                .member("StateChanged")?
                .build(),
        )?;
        dbus.add_match_rule(owner_rule(NM_NAME)?)?;
        // Asleep, disconnected, disconnecting, connecting.
        let is_online = |state: u32| !(10..=40).contains(&state);
        let state = system
            .call_method(
                Some(NM_NAME),
                "/org/freedesktop/NetworkManager",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(NM_NAME, "State"),
            )
            .ok()
            .and_then(|r| r.body().deserialize::<OwnedValue>().ok())
            .and_then(|v| u32::try_from(v).ok());
        online.store(state.is_none_or(is_online), Ordering::Relaxed);
        std::thread::Builder::new()
            .name("eds-health-net".into())
            .spawn(move || {
                for msg in messages {
                    let Ok(msg) = msg else { return };
                    let header = msg.header();
                    if header.message_type() != Type::Signal {
                        continue;
                    }
                    let now = match header.member().map(|m| m.as_str()) {
                        Some("StateChanged") => msg.body().deserialize::<u32>().map(is_online),
                        // Gone: nothing says there is no network.
                        Some("NameOwnerChanged") if new_owner(&msg).is_none() => Ok(true),
                        _ => continue,
                    };
                    let Ok(now) = now else { continue };
                    if online.swap(now, Ordering::Relaxed) != now && wake(&listener).is_err() {
                        return;
                    }
                }
            })?;
        Ok(())
    }

    fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        if let Some(c) = self.system.take() {
            let _ = c.close();
        }
    }
}

fn owner_rule(name: &'static str) -> zbus::Result<MatchRule<'static>> {
    Ok(MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, name)?
        .build())
}

/// The owner a `NameOwnerChanged` announces; None when the name was given up.
fn new_owner(msg: &zbus::Message) -> Option<String> {
    let (_, _, new): (String, String, String) = msg.body().deserialize().ok()?;
    (!new.is_empty()).then_some(new)
}

/// The connection status in a `PropertiesChanged`, when that is all it announces.
fn only_status(msg: &zbus::Message) -> Option<String> {
    let (_, changed, gone): (String, HashMap<String, OwnedValue>, Vec<String>) =
        msg.body().deserialize().ok()?;
    (changed.len() == 1 && gone.is_empty())
        .then(|| text(&changed, "ConnectionStatus"))
        .flatten()
}

/// The UID of the source behind an open calendar or address book: the name of its cache folder.
fn uid_of_backend(conn: &Connection, sender: &str, path: &str, iface: &str) -> Option<String> {
    let proxy: Proxy<'_> = zbus::blocking::proxy::Builder::new(conn)
        .destination(sender.to_string())
        .ok()?
        .path(path.to_string())
        .ok()?
        .interface(iface.to_string())
        .ok()?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .ok()?;
    let dir: String = proxy.get_property("CacheDir").ok()?;
    Some(Path::new(&dir).file_name()?.to_str()?.to_string())
}

fn refresh(config: &Config, sources: Vec<source::Source>) {
    let config = config.clone();
    std::thread::spawn(move || {
        let Ok(client) = Client::connect(config.bus_address.as_deref(), config.call_timeout) else {
            return;
        };
        let log = Log(config.log.clone());
        let failed = sources
            .iter()
            .filter(|s| client.refresh(s).is_err())
            .count();
        log.line(&format!(
            "account works again: {} lists refreshed, {failed} failed",
            sources.len() - failed
        ));
    });
}

fn follow(
    config: &Config,
    book: &mut Book,
    sent: &mut Option<Vec<Account>>,
    tx: &Sender<Vec<Account>>,
    stop: &AtomicBool,
    forget: &AtomicBool,
    waker: &Waker,
) -> Result<(), Error> {
    let log = Log(config.log.clone());
    // Signals and calls have a connection each: a full queue of signals would hold up the answer to a call.
    let listener = Client::connect(config.bus_address.as_deref(), config.call_timeout)?;
    let listener = listener.connection();
    let client = Client::connect(config.bus_address.as_deref(), config.call_timeout)?;
    let conn = client.connection();
    let messages = MessageIterator::from(listener.clone());
    let dbus = DBusProxy::new(listener).map_err(code)?;
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    for rule in [
        signal().sender(SOURCES_NAME).map_err(code)?.build(),
        signal().sender(GOA_NAME).map_err(code)?.build(),
        signal()
            .interface(CAL_IFACE)
            .map_err(code)?
            .member("Error")
            .map_err(code)?
            .build(),
        signal()
            .interface(BOOK_IFACE)
            .map_err(code)?
            .member("Error")
            .map_err(code)?
            .build(),
        owner_rule(GOA_NAME).map_err(code)?,
        owner_rule(SOURCES_NAME).map_err(code)?,
    ] {
        dbus.add_match_rule(rule)
            .map_err(|_| Error("match".into()))?;
    }
    if let Ok(mut w) = waker.lock() {
        *w = Some(listener.clone());
    }
    let _ticker = Ticker::every(listener, TICK);
    let network = Network::follow(listener, config.call_timeout);
    let (sources, mut paths) = read_sources(conn)?;
    book.set_sources(sources, Instant::now());
    // What EDS announced before this watcher was listening.
    for (path, uid) in &paths {
        if book.replays(uid)
            && let Some((reason, name, message)) = last_request(conn, path)
        {
            book.replayed(uid, &reason, &name, &message, Instant::now());
        }
    }
    if let Some(goa) = read_goa(conn) {
        book.set_goa(goa);
    }
    book.set_online(network.online(), Instant::now());
    let mut report = |book: &Book| {
        let now = book.accounts(Instant::now());
        if sent.as_ref() == Some(&now) {
            return;
        }
        let back: Vec<&str> = now
            .iter()
            .filter(|a| a.state == State::Fine)
            .filter(|a| {
                sent.iter()
                    .flatten()
                    .any(|o| o.uid == a.uid && o.state != State::Fine)
            })
            .map(|a| a.uid.as_str())
            .collect();
        if !back.is_empty() {
            let lists = source::list(&book.sources)
                .into_iter()
                .filter(|s| s.enabled && back.contains(&s.account_uid.as_str()))
                .collect();
            refresh(config, lists);
        }
        let broken = now.iter().filter(|a| a.state != State::Fine).count();
        log.line(&format!("accounts: {}, {broken} not working", now.len()));
        *sent = Some(now.clone());
        let _ = tx.send_blocking(now);
    };
    report(book);
    // A burst of changes is read once: the wake-up asked for at the first comes back after the rest.
    let (mut read_sources_due, mut read_goa_due) = (false, false);
    for msg in messages {
        let Ok(msg) = msg else { break };
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if is_tick(&msg) {
            if std::mem::take(&mut read_sources_due) {
                let (sources, now) = read_sources(conn)?;
                paths = now;
                book.set_sources(sources, Instant::now());
            }
            if std::mem::take(&mut read_goa_due)
                && let Some(goa) = read_goa(conn)
            {
                book.set_goa(goa);
            }
            let now = Instant::now();
            book.set_online(network.online(), now);
            if forget.swap(false, Ordering::Relaxed) {
                book.forget(now);
            }
            book.expire(now);
            report(book);
            continue;
        }
        let header = msg.header();
        if header.message_type() != Type::Signal {
            continue;
        }
        let interface = header.interface().map(|i| i.as_str()).unwrap_or("");
        let member = header.member().map(|m| m.as_str()).unwrap_or("");
        let path = header.path().map(|p| p.as_str()).unwrap_or("");
        let now = Instant::now();
        let due = match (interface, member) {
            (CAL_IFACE | BOOK_IFACE, "Error") => {
                let Some(sender) = header.sender() else {
                    continue;
                };
                let Ok(message) = msg.body().deserialize::<String>() else {
                    continue;
                };
                if let Some(uid) = uid_of_backend(conn, sender.as_str(), path, interface) {
                    book.error(&uid, &message, now);
                }
                report(book);
                continue;
            }
            (SOURCE_IFACE, "CredentialsRequired") => {
                let body: Result<(String, String, String, String, String), _> =
                    msg.body().deserialize();
                if let (Ok((reason, _, _, name, message)), Some(uid)) = (body, paths.get(path)) {
                    book.credentials_required(uid, &reason, &name, &message, now);
                }
                report(book);
                continue;
            }
            // A service that went is not started again from here; what it said last stands.
            ("org.freedesktop.DBus", "NameOwnerChanged") if new_owner(&msg).is_none() => continue,
            ("org.freedesktop.DBus", "NameOwnerChanged") => {
                (read_sources_due, read_goa_due) = (true, true);
                true
            }
            _ if path.starts_with(GOA_PATH) => !std::mem::replace(&mut read_goa_due, true),
            _ if path.starts_with(SOURCES_PATH) => {
                if let (Some(status), Some(uid)) = (only_status(&msg), paths.get(path)) {
                    book.set_status(uid, &status, now);
                    report(book);
                    continue;
                }
                !std::mem::replace(&mut read_sources_due, true)
            }
            _ => continue,
        };
        if due {
            wake(listener).map_err(code)?;
        }
    }
    Err(Error("watch-ended".into()))
}

#[cfg(test)]
mod tests;
