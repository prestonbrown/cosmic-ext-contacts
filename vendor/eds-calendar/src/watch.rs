//! Live updates: one thread per calendar listens to an EDS view of all its objects, and one to the
//! source registry. A change made by any program becomes a [`Reply::Changed`] or
//! [`Reply::SourcesChanged`]; the UI then reads again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_channel::Sender;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::message::Type;
use zbus::names::BusName;
use zbus::zvariant::OwnedObjectPath;
use zbus::{MatchRule, message::Message};

use crate::client::{Client, Error, SOURCES_NAME, code};
use crate::log::Log;
use crate::source::Source;
use crate::worker::Reply;

const VIEW_IFACE: &str = "org.gnome.evolution.dataserver.CalendarView";
/// Pause before connecting again after the bus or EDS went away; it doubles on each quick failure.
const RETRY: Duration = Duration::from_secs(3);
const RETRY_MAX: Duration = Duration::from_secs(60);
/// A watcher that ran at least this long was healthy: the next failure starts over at `RETRY`.
const HEALTHY: Duration = Duration::from_secs(30);

/// The pause after a connection that lasted `ran` and followed a pause of `last` (zero before the first).
pub(crate) fn next_pause(last: Duration, ran: Duration) -> Duration {
    if ran >= HEALTHY || last.is_zero() {
        RETRY
    } else {
        (last * 2).min(RETRY_MAX)
    }
}

/// Sleeps `total`, in short steps so a stop is noticed.
pub(crate) fn pause(stop: &AtomicBool, total: Duration) {
    let end = std::time::Instant::now() + total;
    while !stop.load(Ordering::Relaxed) && std::time::Instant::now() < end {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// How often a watcher wakes to look at `stop` and at whether EDS is still the same process.
const TICK: Duration = Duration::from_secs(2);
const WAKE_IFACE: &str = "org.cosmic_ext.eds_calendar.Wake";

/// A running watcher; `stop` ends it within a tick or at its next retry.
pub(crate) struct Watcher {
    pub stop: Arc<AtomicBool>,
}

impl Watcher {
    pub fn calendar(
        bus: Option<String>,
        timeout: Duration,
        source: Source,
        tx: Sender<Reply>,
        log: Log,
    ) -> Watcher {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("eds-calendar-watch".into())
            .spawn(move || {
                let (mut again, mut wait) = (false, Duration::ZERO);
                while !flag.load(Ordering::Relaxed) {
                    let started = std::time::Instant::now();
                    let r =
                        watch_calendar(bus.as_deref(), timeout, &source, again, &tx, &flag, &log);
                    again = true;
                    if let Err(e) = r {
                        log.line(&format!("watch failed: {e}"));
                    }
                    wait = next_pause(wait, started.elapsed());
                    pause(&flag, wait);
                }
            })
            .expect("a watcher thread starts");
        Watcher { stop }
    }

    pub fn registry(
        bus: Option<String>,
        timeout: Duration,
        tx: Sender<Reply>,
        log: Log,
    ) -> Watcher {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::Builder::new()
            .name("eds-calendar-registry".into())
            .spawn(move || {
                let (mut again, mut wait) = (false, Duration::ZERO);
                while !flag.load(Ordering::Relaxed) {
                    let started = std::time::Instant::now();
                    let r = watch_registry(bus.as_deref(), timeout, again, &tx, &flag);
                    again = true;
                    if let Err(e) = r {
                        log.line(&format!("registry watch failed: {e}"));
                    }
                    wait = next_pause(wait, started.elapsed());
                    pause(&flag, wait);
                }
            })
            .expect("a watcher thread starts");
        Watcher { stop }
    }
}

/// Sends the connection a directed signal again and again, so a thread blocked on its messages wakes up.
/// Stops when dropped.
pub(crate) struct Ticker {
    done: Arc<AtomicBool>,
}

impl Ticker {
    fn start(conn: &Connection) -> Ticker {
        Ticker::every(conn, TICK)
    }

    pub(crate) fn every(conn: &Connection, period: Duration) -> Ticker {
        let done = Arc::new(AtomicBool::new(false));
        let (flag, conn) = (done.clone(), conn.clone());
        std::thread::Builder::new()
            .name("eds-calendar-tick".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    std::thread::sleep(period);
                    if wake(&conn).is_err() {
                        return;
                    }
                }
            })
            .expect("a ticker thread starts");
        Ticker { done }
    }
}

/// Sends the connection a signal to itself; see [`is_tick`].
pub(crate) fn wake(conn: &Connection) -> zbus::Result<()> {
    let me = conn.unique_name().map(|n| n.to_string());
    let to = me.as_deref().and_then(|n| BusName::try_from(n).ok());
    conn.emit_signal(to, "/wake", WAKE_IFACE, "Tick", &())
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn is_tick(msg: &Message) -> bool {
    let h = msg.header();
    h.message_type() == Type::Signal && h.interface().is_some_and(|i| i.as_str() == WAKE_IFACE)
}

/// The unique name that owns `name` now.
fn owner_of(dbus: &DBusProxy<'_>, name: &str) -> Result<String, Error> {
    let name = BusName::try_from(name).map_err(|_| Error("name".into()))?;
    dbus.get_name_owner(name)
        .map(|o| o.to_string())
        .map_err(|_| Error("gone".into()))
}

/// Follows one calendar until it stops or fails. From the second connection on (`again`), the first load is
/// reported as a change: whatever changed while the watcher was disconnected went unseen.
fn watch_calendar(
    bus: Option<&str>,
    timeout: Duration,
    source: &Source,
    again: bool,

    tx: &Sender<Reply>,
    stop: &AtomicBool,
    log: &Log,
) -> Result<(), Error> {
    let client = Client::connect(bus, timeout)?;
    let cal = client.open_calendar(source)?;
    let conn = client.connection();
    let dbus = DBusProxy::new(conn).map_err(code)?;
    // The process behind the view; when it goes, the view is gone with it and no signal says so.
    let owner = owner_of(&dbus, cal.destination().as_str())?;
    let path: OwnedObjectPath = cal.call("GetView", &("#t",)).map_err(code)?;
    let view =
        Proxy::new(conn, cal.destination().to_owned(), path.clone(), VIEW_IFACE).map_err(code)?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(cal.destination().to_owned())
        .map_err(code)?
        .interface(VIEW_IFACE)
        .map_err(code)?
        .path(path)
        .map_err(code)?
        .build();
    // Every message of the connection: the view's signals, and the ticker's.
    let messages = MessageIterator::from(conn.clone());
    dbus.add_match_rule(rule)
        .map_err(|_| Error("match".into()))?;
    let _ticker = Ticker::start(conn);
    view.call_method("Start", &()).map_err(code)?;
    log.line("watching a calendar");
    let mut loaded = false;
    for msg in messages {
        let Ok(msg) = msg else { break };
        if stop.load(Ordering::Relaxed) {
            let _ = view.call_method("Dispose", &());
            return Ok(());
        }
        if is_tick(&msg) {
            if owner_of(&dbus, cal.destination().as_str()).is_ok_and(|o| o == owner) {
                continue;
            }
            return Err(Error("watch-ended".into()));
        }
        let header = msg.header();
        if header.message_type() != Type::Signal
            || header.interface().is_none_or(|i| i.as_str() != VIEW_IFACE)
        {
            continue;
        }
        let Some(member) = header.member() else {
            continue;
        };
        match member.as_str() {
            "Complete" => {
                loaded = true;
                if again {
                    let _ = tx.send_blocking(Reply::Changed(source.uid.clone()));
                }
            }
            "ObjectsAdded" | "ObjectsModified" | "ObjectsRemoved" if loaded => {
                let _ = tx.send_blocking(Reply::Changed(source.uid.clone()));
            }
            _ => {}
        }
    }
    Err(Error("watch-ended".into()))
}

fn watch_registry(
    bus: Option<&str>,
    timeout: Duration,
    again: bool,
    tx: &Sender<Reply>,
    stop: &AtomicBool,
) -> Result<(), Error> {
    let client = Client::connect(bus, timeout)?;
    let conn = client.connection();
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(SOURCES_NAME)
        .map_err(code)?
        .build();
    let messages = MessageIterator::from(conn.clone());
    DBusProxy::new(conn)
        .map_err(code)?
        .add_match_rule(rule)
        .map_err(|_| Error("match".into()))?;
    let _ticker = Ticker::start(conn);
    if again {
        let _ = tx.send_blocking(Reply::SourcesChanged);
    }
    for msg in messages {
        let Ok(msg) = msg else { break };
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let h = msg.header();
        // The bus's own signals (names coming and going) and the ticker's are not changes.
        let own = h
            .interface()
            .is_some_and(|i| matches!(i.as_str(), WAKE_IFACE | "org.freedesktop.DBus"));
        if h.message_type() == Type::Signal && !own {
            let _ = tx.send_blocking(Reply::SourcesChanged);
        }
    }
    Err(Error("watch-ended".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn the_pause_doubles_to_a_limit_and_starts_over_after_a_healthy_run() {
        assert_eq!(next_pause(Duration::ZERO, secs(1)), secs(3));
        assert_eq!(next_pause(secs(3), secs(1)), secs(6));
        assert_eq!(next_pause(secs(6), secs(0)), secs(12));
        assert_eq!(next_pause(secs(40), secs(2)), secs(60));
        assert_eq!(next_pause(secs(60), secs(2)), secs(60));
        assert_eq!(next_pause(secs(60), secs(30)), secs(3));
        assert_eq!(next_pause(secs(12), secs(3600)), secs(3));
    }
}
