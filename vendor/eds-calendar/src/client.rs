//! Evolution Data Server over D-Bus, blocking: the source registry and the calendar factory.
//!
//! A calendar is opened, asked for the objects in a time range (or told to create, change or remove
//! one) and closed again.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use zbus::blocking::{Connection, Proxy, connection};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::check::Check;
use crate::held::etag;
use crate::ical::{self, Event, Reply};
use crate::invite;
use crate::kept::{lost_fields, partly_kept};
use crate::past::{Past, Trail};
use crate::recur;
use crate::series::{Change, Failed, Saved};
use crate::source::{self, Kind, RawSource, Source};
use crate::task_write::Replaced;
use crate::todo::{self, RawTodo, TaskRead};
use crate::write::{self, Draft};

pub(crate) const SOURCES_NAME: &str = "org.gnome.evolution.dataserver.Sources5";
const SOURCES_PATH: &str = "/org/gnome/evolution/dataserver/SourceManager";
const CAL_FACTORY: (&str, &str, &str) = (
    "org.gnome.evolution.dataserver.Calendar8",
    "/org/gnome/evolution/dataserver/CalendarFactory",
    "org.gnome.evolution.dataserver.CalendarFactory",
);
const CAL_IFACE: &str = "org.gnome.evolution.dataserver.Calendar";

/// Why a read failed: a D-Bus error name or a short word. Never EDS's own text, which can name an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn code(e: zbus::Error) -> Error {
    Error(match e {
        zbus::Error::MethodError(name, _, _) => name.to_string(),
        zbus::Error::InputOutput(_) => "io".into(),
        zbus::Error::NameTaken => "name-taken".into(),
        zbus::Error::Address(_) => "address".into(),
        zbus::Error::InterfaceNotFound => "interface-not-found".into(),
        zbus::Error::Failure(_) => "failure".into(),
        _ => "dbus".into(),
    })
}

/// An error code that says which step of a write failed.
pub(crate) fn step(what: &str, e: zbus::Error) -> Error {
    Error(format!("{what}: {}", code(e)))
}

/// One calendar's events for a time range.
#[derive(Debug, Clone, Default)]
pub struct CalendarRead {
    /// The events that overlap the range, recurring ones expanded into one event per occurrence and
    /// each stamped with its source.
    pub events: Vec<Event>,
    /// False for a calendar EDS says cannot be changed.
    pub writable: bool,
    /// The user's own address in this calendar; empty when the backend knows none.
    pub address: String,
    /// True when storing an event with guests, or an answer to one, makes the server tell the others.
    pub sends_invitations: bool,
}

pub struct Client {
    conn: Connection,
    /// By source and UID.
    past: Mutex<HashMap<(String, String), Past>>,
    pub(crate) replaced: Mutex<Replaced>,
}

fn proxy<'a>(
    conn: &'a Connection,
    name: &'a str,
    path: &'a str,
    iface: &'a str,
) -> Result<Proxy<'a>, Error> {
    zbus::blocking::proxy::Builder::new(conn)
        .destination(name)
        .map_err(code)?
        .path(path)
        .map_err(code)?
        .interface(iface)
        .map_err(code)?
        .cache_properties(CacheProperties::No)
        .build()
        .map_err(code)
}

fn proxy_owned(
    conn: &Connection,
    name: String,
    path: String,
    iface: &'static str,
) -> Result<Proxy<'static>, Error> {
    zbus::blocking::proxy::Builder::new(conn)
        .destination(name)
        .map_err(code)?
        .path(path)
        .map_err(code)?
        .interface(iface)
        .map_err(code)?
        .cache_properties(CacheProperties::No)
        .build()
        .map_err(code)
}

impl Client {
    /// Connects to the bus at `bus_address`, or to the session bus when it is None. Each call has a
    /// time limit of `call_timeout`.
    pub fn connect(bus_address: Option<&str>, call_timeout: Duration) -> Result<Client, Error> {
        let builder = match bus_address {
            Some(a) => connection::Builder::address(a).map_err(code)?,
            None => connection::Builder::session().map_err(code)?,
        };
        let conn = builder.method_timeout(call_timeout).build().map_err(code)?;
        Ok(Client {
            conn,
            past: Mutex::default(),
            replaced: Mutex::default(),
        })
    }

    /// A trail for a change of the event `uid`, which knows the states that earlier changes from here replaced.
    pub(crate) fn trail(&self, source: &Source, uid: &str) -> Trail {
        let mut all = self.past.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, past| !past.is_idle());
        let past = all.entry((source.uid.clone(), uid.to_string()));
        Trail {
            past: past.or_default().clone(),
            ..Default::default()
        }
    }

    /// The registry's sources as key files.
    pub fn raw_sources(&self) -> Result<Vec<RawSource>, Error> {
        let om = proxy(
            &self.conn,
            SOURCES_NAME,
            SOURCES_PATH,
            "org.freedesktop.DBus.ObjectManager",
        )?;
        let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
            om.call("GetManagedObjects", &()).map_err(code)?;
        let mut out = Vec::new();
        for ifaces in objects.values() {
            let Some(props) = ifaces.get("org.gnome.evolution.dataserver.Source") else {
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
            let status = text("ConnectionStatus").unwrap_or_default();
            out.push(RawSource { uid, data, status });
        }
        out.sort_by(|a, b| a.uid.cmp(&b.uid));
        Ok(out)
    }

    /// Every calendar and task list, enabled or not.
    pub fn sources(&self) -> Result<Vec<Source>, Error> {
        Ok(source::list(&self.raw_sources()?))
    }

    /// Opens the source's calendar or task list, whichever it is.
    pub(crate) fn open_calendar(&self, source: &Source) -> Result<Proxy<'_>, Error> {
        let factory = proxy(&self.conn, CAL_FACTORY.0, CAL_FACTORY.1, CAL_FACTORY.2)?;
        let method = match source.kind {
            Kind::Calendar => "OpenCalendar",
            Kind::TaskList => "OpenTaskList",
        };
        let _opening = crate::gate::opens().hold(&source.uid);
        let (path, name): (String, String) = factory
            .call(method, &(source.uid.as_str(),))
            .map_err(code)?;
        let cal = proxy_owned(&self.conn, name, path, CAL_IFACE)?;
        cal.call_method("Open", &()).map_err(code)?;
        Ok(cal)
    }

    /// Asks EDS to fetch the calendar or task list from its server again. It answers before the fetch is done.
    pub fn refresh(&self, source: &Source) -> Result<(), Error> {
        let cal = self.open_calendar(source)?;
        let r = cal.call_method("Refresh", &()).map(drop).map_err(code);
        let _ = cal.call_method("Close", &());
        r
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Runs `f` on the opened calendar of `source`, then closes it.
    pub(crate) fn with_calendar<T>(
        &self,
        source: &Source,
        f: impl FnOnce(&Proxy<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if source.kind != Kind::Calendar {
            return Err(Error("not-a-calendar".into()));
        }
        let cal = self.open_calendar(source)?;
        let r = f(&cal);
        let _ = cal.call_method("Close", &());
        r
    }

    /// Runs `f` on the opened task list of `source`, then closes it.
    fn with_task_list<T>(
        &self,
        source: &Source,
        f: impl FnOnce(&Proxy<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if source.kind != Kind::TaskList {
            return Err(Error("not-a-task-list".into()));
        }
        let list = self.open_calendar(source)?;
        let r = f(&list);
        let _ = list.call_method("Close", &());
        r
    }

    pub(crate) fn with_writable_task_list<T>(
        &self,
        source: &Source,
        f: impl FnOnce(&Proxy<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.with_task_list(source, |list| {
            if !list.get_property::<bool>("Writable").unwrap_or(true) {
                return Err(Error("read-only".into()));
            }
            f(list)
        })
    }

    /// Every task of one task list, completed ones included.
    pub fn read_tasks(&self, source: &Source) -> Result<TaskRead, Error> {
        self.with_task_list(source, |list| {
            let objects: Vec<String> = list.call("GetObjectList", &("#t",)).map_err(code)?;
            let todos = objects
                .into_iter()
                .filter_map(|ics| {
                    Some(RawTodo {
                        uid: todo::uid_of(&ics)?,
                        ics,
                    })
                })
                .collect();
            let writable = list.get_property::<bool>("Writable").unwrap_or(true);
            Ok(TaskRead { todos, writable })
        })
    }

    /// Adds a task: `ics` holds one VTODO (alone or in a VCALENDAR) with its UID set. Returns the UID it is
    /// stored under, which is another one when the server names its tasks itself, as Google and Microsoft do.
    pub fn create_task(&self, source: &Source, ics: &str) -> Result<String, Error> {
        let uid = todo::uid_of(ics).ok_or_else(|| Error("no-uid".into()))?;
        let text = todo::component_of(ics).ok_or_else(|| Error("no-component".into()))?;
        self.with_writable_task_list(source, |list| {
            let given: Vec<String> = list
                .call("CreateObjects", &(vec![text], 0u32))
                .map_err(code)?;
            Ok(todo::stored_uid(uid, given))
        })
    }

    /// Replaces the stored task that has the UID of `ics` with `ics`, whatever is there. An edit made from an earlier
    /// reading goes through [`Client::change_task`].
    pub fn modify_task(&self, source: &Source, ics: &str) -> Result<(), Error> {
        let text = todo::component_of(ics).ok_or_else(|| Error("no-component".into()))?;
        self.with_writable_task_list(source, |list| {
            list.call_method("ModifyObjects", &(vec![text], "all", 0u32))
                .map_err(|e| step("modify", e))?;
            Ok(())
        })
    }

    /// Removes the task with `uid`, whatever it says by now; see [`Client::remove_task_if`].
    pub fn remove_task(&self, source: &Source, uid: &str) -> Result<(), Error> {
        self.with_writable_task_list(source, |list| {
            list.call_method(
                "RemoveObjects",
                &(vec![(uid.to_string(), String::new())], "all", 0u32),
            )
            .map_err(code)?;
            Ok(())
        })
    }

    /// Like `with_calendar`, but fails with `read-only` for a calendar EDS says cannot be changed.
    pub(crate) fn with_writable_calendar<T>(
        &self,
        source: &Source,
        f: impl FnOnce(&Proxy<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        self.with_calendar(source, |cal| {
            if !cal.get_property::<bool>("Writable").unwrap_or(true) {
                return Err(Error("read-only".into()));
            }
            f(cal)
        })
    }

    /// Adds an event to `source`; returns its UID. Fails with `partly-kept` ([`Error::not_kept_fields`]) when it is
    /// there but for something that its server left out.
    pub fn create_event(&self, source: &Source, draft: &Draft) -> Result<String, Error> {
        let now = Utc::now();
        let uid = write::new_uid(now);
        self.create_event_text(source, &write::new_component(draft, &uid, now))?;
        Ok(uid)
    }

    /// Adds `component`, one whole VEVENT with its UID set, as written. For callers that need properties
    /// a [`Draft`] does not carry, such as alarms.
    pub fn create_event_text(&self, source: &Source, component: &str) -> Result<(), Error> {
        self.with_writable_calendar(source, |cal| {
            let uids: Vec<String> = cal
                .call("CreateObjects", &(vec![component.to_string()], 0u32))
                .map_err(code)?;
            // EDS has read it from a server that did not say it stored what it was sent.
            let held = uids.first().map(|uid| stored_components(cal, uid));
            let Some(Ok(held)) = held else {
                return Ok(());
            };
            let lost = match etag(&held.components) {
                Some(_) => lost_fields(&[], &[component.to_string()], &[], &held.components),
                None => Vec::new(),
            };
            partly_kept(&lost).map_or(Ok(()), Err)
        })
    }

    /// Answers the invitation with `uid` as the guest `me`, for every occurrence that names them. Fails
    /// with `not-invited` when none does.
    pub fn answer_event(
        &self,
        source: &Source,
        uid: &str,
        me: &str,
        answer: Reply,
    ) -> Result<(), Error> {
        let check = self.begin_answer(source, uid, me, answer);
        check.and_then(|c| self.wait_for(c)).map_err(|f| f.error)
    }

    /// Answers like [`Client::answer_event`], and leaves the look at the server to the caller; see [`Client::look`].
    pub(crate) fn begin_answer(
        &self,
        source: &Source,
        uid: &str,
        me: &str,
        answer: Reply,
    ) -> Result<Option<Check>, Failed> {
        self.begin_change(source, uid, |stored| {
            let wanted = invite::answered_all(stored, me, answer);
            let wanted = wanted.ok_or_else(|| Error("not-invited".into()))?;
            Ok(Change::told(wanted))
        })
    }

    /// Sets who is invited to the event (or series) with `uid`, organized by `me`; see
    /// [`invite::with_guests`].
    pub fn set_guests(
        &self,
        source: &Source,
        uid: &str,
        me: &str,
        guests: &[String],
    ) -> Result<(), Error> {
        let check = self.begin_guests(source, uid, me, guests);
        check.and_then(|c| self.wait_for(c)).map_err(|f| f.error)
    }

    /// Sets the guests like [`Client::set_guests`], and leaves the look at the server to the caller; see
    /// [`Client::look`].
    pub(crate) fn begin_guests(
        &self,
        source: &Source,
        uid: &str,
        me: &str,
        guests: &[String],
    ) -> Result<Option<Check>, Failed> {
        check_addresses(me, guests)?;
        self.begin_change(source, uid, |stored| {
            let mut wanted = write::component_texts(&stored.join("\r\n"));
            let series = wanted.iter_mut().find(|(is_day, _)| !is_day);
            let invited = series.and_then(|(_, text)| {
                *text = invite::with_guests(text, me, guests)?;
                Some(())
            });
            invited.ok_or_else(|| Error("no-component".into()))?;
            let wanted = wanted.into_iter().map(|(_, text)| text).collect();
            Ok(Change::told(wanted))
        })
    }

    /// Adds an event with `guests`, organized by `me`, in one write; returns its UID.
    pub fn create_invited_event(
        &self,
        source: &Source,
        draft: &Draft,
        me: &str,
        guests: &[String],
    ) -> Result<String, Error> {
        check_addresses(me, guests)?;
        let now = Utc::now();
        let uid = write::new_uid(now);
        let text = invite::with_guests(&write::new_component(draft, &uid, now), me, guests)
            .ok_or_else(|| Error("no-component".into()))?;
        self.create_event_text(source, &text)?;
        Ok(uid)
    }

    /// True when the calendar holds any event at all, of any date.
    pub fn has_events(&self, source: &Source) -> Result<bool, Error> {
        self.with_calendar(source, |cal| {
            let all: Vec<String> = cal.call("GetObjectList", &("#t",)).map_err(code)?;
            Ok(!all.is_empty())
        })
    }

    /// Every stored component of the event with `uid` (a series with its moved instances is several).
    /// Empty when the calendar has none.
    pub fn snapshot_event(&self, source: &Source, uid: &str) -> Result<Saved, Error> {
        self.with_calendar(source, |cal| stored_components(cal, uid))
    }

    /// The events of one calendar that overlap [from, to). `zone` is the zone for times written
    /// without one.
    pub fn read_calendar(
        &self,
        source: &Source,
        zone: Tz,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<CalendarRead, Error> {
        self.read_calendar_with(source, zone, (from, to), &[])
    }

    /// Reads like [`Client::read_calendar`], with the events of `instead`, a UID and components each, in place of
    /// what is stored of them.
    pub(crate) fn read_calendar_with(
        &self,
        source: &Source,
        zone: Tz,
        (from, to): (DateTime<Utc>, DateTime<Utc>),
        instead: &[(String, Vec<String>)],
    ) -> Result<CalendarRead, Error> {
        if source.kind != Kind::Calendar {
            return Err(Error("not-a-calendar".into()));
        }
        let cal = self.open_calendar(source)?;
        let query = format!(
            "(occur-in-time-range? {} {})",
            sexp_time(from),
            sexp_time(to)
        );
        let objects: Result<Vec<String>, Error> =
            cal.call("GetObjectList", &(query,)).map_err(code);
        let writable = cal.get_property::<bool>("Writable").unwrap_or(true);
        let address = cal
            .get_property::<String>("CalEmailAddress")
            .unwrap_or_default();
        let sends_invitations = cal
            .get_property::<Vec<String>>("Capabilities")
            .unwrap_or_default()
            .iter()
            .flat_map(|c| c.split(','))
            .any(|c| c == "save-schedules");
        let mut raw: Vec<Event> = Vec::new();
        let result = objects.and_then(|objects| {
            raw = objects
                .iter()
                .flat_map(|o| ical::parse_events(o, zone))
                .collect();
            // A range query can leave out a series' moved instances, depending on what EDS has
            // cached; every component of each series found is asked for by its UID.
            let mut series: Vec<String> = raw
                .iter()
                .filter(|e| e.rrule.is_some() || e.recurrence_id.is_some())
                .map(|e| e.uid.clone())
                .collect();
            series.sort();
            series.dedup();
            for chunk in series.chunks(40) {
                let query = format!(
                    "(or {})",
                    chunk
                        .iter()
                        .map(|u| format!("(uid? \"{}\")", sexp_text(u)))
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                let all: Vec<String> = cal.call("GetObjectList", &(query,)).map_err(code)?;
                raw.retain(|e| !chunk.contains(&e.uid));
                raw.extend(all.iter().flat_map(|o| ical::parse_events(o, zone)));
            }
            Ok(())
        });
        let _ = cal.call_method("Close", &());
        result?;
        raw.retain(|e| !instead.iter().any(|(uid, _)| *uid == e.uid));
        let texts = instead.iter().flat_map(|(_, texts)| texts);
        raw.extend(texts.flat_map(|t| ical::parse_events(t, zone)));
        let mut events = recur::expand(&raw, from, to);
        for e in &mut events {
            e.source = source.uid.clone();
        }
        Ok(CalendarRead {
            events,
            writable,
            address,
            sends_invitations,
        })
    }
}

fn check_addresses(me: &str, guests: &[String]) -> Result<(), Error> {
    if std::iter::once(me)
        .chain(guests.iter().map(String::as_str))
        .all(invite::is_address)
    {
        Ok(())
    } else {
        Err(Error("bad-address".into()))
    }
}

fn uid_query(uid: &str) -> String {
    format!("(uid? \"{}\")", sexp_text(uid))
}

pub(crate) fn stored_components(cal: &Proxy<'_>, uid: &str) -> Result<Saved, Error> {
    let components: Vec<String> = cal
        .call("GetObjectList", &(uid_query(uid),))
        .map_err(code)?;
    Ok(Saved {
        components,
        ..Default::default()
    })
}

/// Text for a string inside a query: backslash and quote escaped.
fn sexp_text(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn sexp_time(t: DateTime<Utc>) -> String {
    format!("(make-time \"{}\")", t.format("%Y%m%dT%H%M%SZ"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn query_text_escapes_quotes_and_backslashes() {
        assert_eq!(sexp_text(r#"a"b\c"#), r#"a\"b\\c"#);
    }

    #[test]
    fn a_time_range_is_written_as_utc_make_time() {
        let t = Utc.with_ymd_and_hms(2027, 3, 7, 5, 0, 9).unwrap();
        assert_eq!(sexp_time(t), "(make-time \"20270307T050009Z\")");
    }
}
