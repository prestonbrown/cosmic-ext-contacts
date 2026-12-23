//! Evolution Data Server over D-Bus, blocking: the source registry and the calendar factory.
//!
//! A calendar is opened, asked for the objects in a time range (or told to create, change or remove
//! one) and closed again.

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use zbus::blocking::{Connection, Proxy, connection};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::ical::{self, Event, Reply};
use crate::invite;
use crate::recur;
use crate::source::{self, Kind, RawSource, Source};
use crate::split;
use crate::todo::{self, RawTodo, TaskRead};
use crate::write::{self, Draft, Edit, Scope};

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
fn step(what: &str, e: zbus::Error) -> Error {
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
        Ok(Client { conn })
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
    fn with_calendar<T>(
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

    fn with_writable_task_list<T>(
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

    /// Replaces the stored task that has the UID of `ics` with `ics`.
    pub fn modify_task(&self, source: &Source, ics: &str) -> Result<(), Error> {
        let text = todo::component_of(ics).ok_or_else(|| Error("no-component".into()))?;
        self.with_writable_task_list(source, |list| {
            list.call_method("ModifyObjects", &(vec![text], "all", 0u32))
                .map_err(|e| step("modify", e))?;
            Ok(())
        })
    }

    /// Removes the task with `uid`.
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
    fn with_writable_calendar<T>(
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

    /// Adds an event to `source`; returns its UID.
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
            let _: Vec<String> = cal
                .call("CreateObjects", &(vec![component.to_string()], 0u32))
                .map_err(code)?;
            Ok(())
        })
    }

    /// Changes `occurrence` (an event read from `source`) to `draft`, for one occurrence, the series, or
    /// the occurrence and every later one (the series is split there; see [`crate::split`]).
    pub fn modify_event(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
        draft: &Draft,
    ) -> Result<(), Error> {
        self.with_writable_calendar(source, |cal| {
            if scope == Scope::Following {
                return modify_following(cal, occurrence, draft).map(drop);
            }
            modify_in(cal, occurrence, scope, draft)
        })
    }

    /// Changes like [`Client::modify_event`] and returns what [`Client::restore_event`] needs to undo it;
    /// None when the changed event could not be read back.
    pub fn modify_event_saving(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
        draft: &Draft,
    ) -> Result<Option<Saved>, Error> {
        let mut saved = self.snapshot_event(source, &occurrence.uid)?;
        let added = self.with_writable_calendar(source, |cal| {
            if scope == Scope::Following {
                return modify_following(cal, occurrence, draft);
            }
            modify_in(cal, occurrence, scope, draft).map(|()| None)
        })?;
        let read = |uid: &str| self.snapshot_event(source, uid).map(|s| s.components);
        let Ok(after) = read(&occurrence.uid) else {
            return Ok(None);
        };
        let added = match added {
            Some(uid) => match read(&uid) {
                Ok(components) => Some((uid, components)),
                Err(_) => return Ok(None),
            },
            None => None,
        };
        saved.modified = Some(Modified { after, added });
        Ok(Some(saved))
    }

    /// Removes `occurrence`, its whole series, or it and every later occurrence.
    pub fn remove_event(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<(), Error> {
        self.with_writable_calendar(source, |cal| {
            if scope == Scope::Following {
                return remove_following(cal, occurrence);
            }
            let rid = write::rid_of(occurrence);
            let ask = if scope == Scope::This {
                rid.clone()
            } else {
                String::new()
            };
            let kind = scope.mod_type(!rid.is_empty());
            cal.call_method(
                "RemoveObjects",
                &(vec![(occurrence.uid.clone(), ask)], kind, 0u32),
            )
            .map_err(code)?;
            Ok(())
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
        self.with_writable_calendar(source, |cal| {
            let stored = stored_components(cal, uid)?;
            let changed = invite::with_answer(&stored.components.join("\r\n"), me, answer);
            if changed.is_empty() {
                return Err(Error("not-invited".into()));
            }
            for (is_instance, text) in changed {
                let kind = if is_instance { "this" } else { "all" };
                cal.call_method("ModifyObjects", &(vec![text], kind, 0u32))
                    .map_err(|e| step("answer", e))?;
            }
            Ok(())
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
        check_addresses(me, guests)?;
        self.with_writable_calendar(source, |cal| {
            let stored = stored_components(cal, uid)?;
            let series = write::component_texts(&stored.components.join("\r\n"))
                .into_iter()
                .find(|(is_instance, _)| !is_instance)
                .and_then(|(_, text)| invite::with_guests(&text, me, guests))
                .ok_or_else(|| Error("no-component".into()))?;
            cal.call_method("ModifyObjects", &(vec![series], "all", 0u32))
                .map_err(|e| step("invite", e))?;
            Ok(())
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

    /// Removes like [`Client::remove_event`] and returns what [`Client::restore_event`] needs to undo it.
    pub fn remove_event_saving(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<Saved, Error> {
        let mut saved = self.snapshot_event(source, &occurrence.uid)?;
        self.remove_event(source, occurrence, scope)?;
        // Without it a following-removal cannot be undone, which `restore_event` reports.
        let after = self
            .snapshot_event(source, &occurrence.uid)
            .map(|a| a.components)
            .unwrap_or_default();
        saved.removed = Some(Removed {
            scope,
            rid: write::rid_of(occurrence),
            after,
        });
        Ok(saved)
    }

    /// Undoes a change made by [`Client::modify_event_saving`], or a removal made by
    /// [`Client::remove_event_saving`].
    ///
    /// A change is undone only when the calendar still holds what the change left, else the restore fails
    /// with `changed`. A removal is undone by touching only what it changed:
    /// - one occurrence: its skipped day is taken out of the series, and its moved instance comes back;
    /// - a whole event: it is created again, when nothing is stored under its UID;
    /// - an occurrence and every later one: the series and its later moved instances come back, when
    ///   the calendar still holds what the removal left.
    ///
    /// Anything else stored under the UID since, such as an edit of another occurrence, stays; when the
    /// calendar differs from what the removal left, the restore fails with `changed` or `exists`.
    pub fn restore_event(&self, source: &Source, saved: &Saved) -> Result<(), Error> {
        let uid = saved.uid().ok_or_else(|| Error("no-component".into()))?;
        self.with_writable_calendar(source, |cal| {
            let now = stored_components(cal, &uid)?;
            if let Some(modified) = &saved.modified {
                return restore_modified(cal, &uid, saved, modified, &now);
            }
            let removed = saved.removed.as_ref();
            if now.components.is_empty() {
                // The removal left something, so what is missing was deleted since.
                if removed.is_some_and(|r| !r.after.is_empty()) {
                    return Err(Error("changed".into()));
                }
                return add_components(cal, saved);
            }
            match removed {
                Some(r) if r.scope == Scope::This && !r.rid.is_empty() => {
                    restore_occurrence(cal, saved, r, &now)
                }
                Some(r) if r.scope == Scope::Following && same_texts(&now, &r.after) => {
                    restore_following(cal, saved, &now)
                }
                _ if same_texts(&now, saved) => Ok(()),
                Some(_) => Err(Error("changed".into())),
                None => Err(Error("exists".into())),
            }
        })
    }

    /// Moves the event with `uid` (all of a series, moved instances included) from one calendar to another
    /// as it is stored, so its UID, people, alerts and extension properties stay. The copy is made first; if the
    /// original cannot be removed the copy is removed again.
    pub fn move_event(&self, from: &Source, to: &Source, uid: &str) -> Result<(), Error> {
        let saved = self.with_writable_calendar(from, |cal| stored_components(cal, uid))?;
        if saved.components.is_empty() {
            return Err(Error("not-found".into()));
        }
        self.with_writable_calendar(to, |cal| {
            if !stored_components(cal, uid)?.components.is_empty() {
                return Err(Error("exists".into()));
            }
            add_components(cal, &saved)
        })?;
        let removed = self.with_writable_calendar(from, |cal| remove_uid(cal, uid));
        if let Err(e) = removed {
            // The copy goes again; when that fails too the event is in both calendars.
            let undone = self.with_writable_calendar(to, |cal| remove_uid(cal, uid));
            return Err(match undone {
                Ok(()) => e,
                Err(_) => Error(format!("{e}; copy-left")),
            });
        }
        Ok(())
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

/// What an event is stored as, to put it back later.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    /// The texts EDS returned for the UID.
    pub components: Vec<String>,
    /// How it was removed, when it was: set by [`Client::remove_event_saving`].
    pub removed: Option<Removed>,
    /// What it was changed to, when it was: set by [`Client::modify_event_saving`].
    pub modified: Option<Modified>,
}

/// A change, as [`Client::restore_event`] needs to undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modified {
    /// What the calendar held under the UID right after the change.
    pub after: Vec<String>,
    /// The series a "this and following" change added, with its UID.
    pub added: Option<(String, Vec<String>)>,
}

/// A removal, as [`Client::restore_event`] needs to undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub scope: Scope,
    /// The occurrence's identifier (see [`write::rid_of`]); empty for an event that does not repeat.
    pub rid: String,
    /// What the calendar held under the UID right after the removal.
    pub after: Vec<String>,
}

impl Saved {
    /// The UID of the stored event.
    pub fn uid(&self) -> Option<String> {
        write::event_uid(&self.components.join("\r\n"))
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

fn stored_components(cal: &Proxy<'_>, uid: &str) -> Result<Saved, Error> {
    let components: Vec<String> = cal
        .call("GetObjectList", &(uid_query(uid),))
        .map_err(code)?;
    Ok(Saved {
        components,
        removed: None,
        modified: None,
    })
}

/// True when both hold the same component texts, in any order, not counting the lines EDS stamps on
/// every write (DTSTAMP, CREATED, LAST-MODIFIED, the CalDAV entity tag).
fn same_texts(now: &Saved, other: &impl AsTexts) -> bool {
    let norm = |v: &[String]| {
        let mut v: Vec<String> = v
            .iter()
            .map(|t| {
                t.lines()
                    .map(str::trim)
                    .filter(|l| {
                        ![
                            "DTSTAMP:",
                            "CREATED:",
                            "LAST-MODIFIED:",
                            "X-EVOLUTION-CALDAV-ETAG:",
                        ]
                        .iter()
                        .any(|n| l.starts_with(n))
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect();
        v.sort();
        v
    };
    norm(&now.components) == norm(other.texts())
}

trait AsTexts {
    fn texts(&self) -> &[String];
}

impl AsTexts for Saved {
    fn texts(&self) -> &[String] {
        &self.components
    }
}

impl AsTexts for Vec<String> {
    fn texts(&self) -> &[String] {
        self
    }
}

/// The RECURRENCE-ID values (as digits) of the moved instances in `texts`.
fn instance_ids(texts: &[String]) -> Vec<String> {
    write::blocks_of(&texts.join("\r\n"))
        .iter()
        .filter_map(|b| write::recurrence_digits(b))
        .collect()
}

/// Gives back one removed occurrence: its skipped day leaves the series, and its moved instance, when it
/// had one, is created again.
fn restore_occurrence(
    cal: &Proxy<'_>,
    saved: &Saved,
    removed: &Removed,
    now: &Saved,
) -> Result<(), Error> {
    let stored = now.components.join("\r\n");
    if let Some(series) = split::without_exdate(&stored, &removed.rid) {
        cal.call_method("ModifyObjects", &(vec![series], "all", 0u32))
            .map_err(|e| step("restore", e))?;
    }
    let wanted = write::digits(&removed.rid);
    let here = instance_ids(&now.components);
    for (is_instance, text) in write::component_texts(&saved.components.join("\r\n")) {
        let id = write::recurrence_digits(&write::blocks_of(&text)[0]);
        if is_instance && id.as_deref() == Some(wanted.as_str()) && !here.contains(&wanted) {
            cal.call_method("ModifyObjects", &(vec![text], "this", 0u32))
                .map_err(|e| step("add-moved", e))?;
        }
    }
    Ok(())
}

/// Gives back a series that was cut, with the moved instances the cut took away.
fn restore_following(cal: &Proxy<'_>, saved: &Saved, now: &Saved) -> Result<(), Error> {
    let here = instance_ids(&now.components);
    let blocks = write::component_texts(&saved.components.join("\r\n"));
    let Some((_, series)) = blocks.iter().find(|(rid, _)| !*rid) else {
        return Err(Error("no-component".into()));
    };
    cal.call_method("ModifyObjects", &(vec![series.clone()], "all", 0u32))
        .map_err(|e| step("restore", e))?;
    for (is_instance, text) in &blocks {
        let id = write::recurrence_digits(&write::blocks_of(text)[0]);
        if *is_instance && id.is_some_and(|i| !here.contains(&i)) {
            cal.call_method("ModifyObjects", &(vec![text.clone()], "this", 0u32))
                .map_err(|e| step("add-moved", e))?;
        }
    }
    Ok(())
}

/// Puts a changed event back as `saved` holds it, when the calendar still holds what the change left.
fn restore_modified(
    cal: &Proxy<'_>,
    uid: &str,
    saved: &Saved,
    modified: &Modified,
    now: &Saved,
) -> Result<(), Error> {
    if !same_texts(now, &modified.after) {
        return Err(Error("changed".into()));
    }
    if let Some((added, texts)) = &modified.added
        && !same_texts(&stored_components(cal, added)?, texts)
    {
        return Err(Error("changed".into()));
    }
    let old = write::component_texts(&saved.components.join("\r\n"));
    let rid_of = |text: &str| write::recurrence_value(&write::blocks_of(text)[0]);
    let kept: Vec<String> = old
        .iter()
        .filter_map(|(_, t)| rid_of(t).map(|r| write::digits(&r)))
        .collect();
    // Instances the change added go first: removing one can leave a skipped day on the series,
    // which writing the series afterwards takes away again.
    let extra: Vec<String> = write::component_texts(&now.components.join("\r\n"))
        .iter()
        .filter_map(|(_, t)| rid_of(t))
        .filter(|r| !kept.contains(&write::digits(r)))
        .collect();
    remove_instances(cal, uid, extra)?;
    for (is_instance, text) in &old {
        if !is_instance {
            cal.call_method("ModifyObjects", &(vec![text.clone()], "all", 0u32))
                .map_err(|e| step("restore", e))?;
        }
    }
    for (is_instance, text) in &old {
        if *is_instance {
            cal.call_method("ModifyObjects", &(vec![text.clone()], "this", 0u32))
                .map_err(|e| step("add-moved", e))?;
        }
    }
    if let Some((added, _)) = &modified.added {
        remove_uid(cal, added)?;
    }
    Ok(())
}

fn remove_uid(cal: &Proxy<'_>, uid: &str) -> Result<(), Error> {
    cal.call_method(
        "RemoveObjects",
        &(vec![(uid.to_string(), String::new())], "all", 0u32),
    )
    .map_err(|e| step("remove", e))?;
    Ok(())
}

/// Creates the series (or single event) of `saved`, then each moved instance of it.
fn add_components(cal: &Proxy<'_>, saved: &Saved) -> Result<(), Error> {
    let blocks = write::component_texts(&saved.components.join("\r\n"));
    let (series, instances): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|(rid, _)| !*rid);
    let Some((_, series)) = series.into_iter().next() else {
        return Err(Error("no-component".into()));
    };
    let _: Vec<String> = cal
        .call("CreateObjects", &(vec![series], 0u32))
        .map_err(|e| step("create", e))?;
    for (_, text) in instances {
        cal.call_method("ModifyObjects", &(vec![text], "this", 0u32))
            .map_err(|e| step("add-moved", e))?;
    }
    Ok(())
}

/// The edit of one occurrence or the series, written in place.
fn modify_in(
    cal: &Proxy<'_>,
    occurrence: &Event,
    scope: Scope,
    draft: &Draft,
) -> Result<(), Error> {
    let stored = stored_components(cal, &occurrence.uid)?;
    let patched = write::patched(
        &stored.components.join("\r\n"),
        &Edit {
            occurrence,
            scope,
            draft,
        },
    )
    .ok_or_else(|| Error("no-component".into()))?;
    let rid = write::rid_of(occurrence);
    let kind = scope.mod_type(!rid.is_empty());
    cal.call_method("ModifyObjects", &(vec![patched.component], kind, 0u32))
        .map_err(|e| step("modify", e))?;
    for (old_rid, component) in patched.detached {
        let was = stored_instance(&stored, &old_rid);
        cal.call_method(
            "RemoveObjects",
            &(
                vec![(occurrence.uid.clone(), old_rid.clone())],
                "only-this",
                0u32,
            ),
        )
        .map_err(|e| step("remove-moved", e))?;
        if let Err(e) = cal.call_method("ModifyObjects", &(vec![component], "this", 0u32)) {
            // The instance is gone: put it back as it was.
            if let Some(text) = was {
                let _ = cal.call_method("ModifyObjects", &(vec![text], "this", 0u32));
            }
            return Err(step("add-moved", e));
        }
    }
    remove_instances(cal, &occurrence.uid, patched.dropped)
}

/// The stored text of the moved instance whose RECURRENCE-ID is `rid`.
fn stored_instance(stored: &Saved, rid: &str) -> Option<String> {
    let wanted = write::digits(rid);
    write::component_texts(&stored.components.join("\r\n"))
        .into_iter()
        .find(|(_, text)| {
            write::recurrence_digits(&write::blocks_of(text)[0]).as_deref() == Some(wanted.as_str())
        })
        .map(|(_, text)| text)
}

fn remove_instances(cal: &Proxy<'_>, uid: &str, rids: Vec<String>) -> Result<(), Error> {
    for rid in rids {
        cal.call_method(
            "RemoveObjects",
            &(vec![(uid.to_string(), rid)], "only-this", 0u32),
        )
        .map_err(|e| step("remove-moved", e))?;
    }
    Ok(())
}

/// "This and following": the new series is created first, so a failure leaves the old one as it was; if the old
/// one cannot be cut the new one is removed again. Returns the new series' UID, or None when the change
/// reached the whole series.
fn modify_following(
    cal: &Proxy<'_>,
    occurrence: &Event,
    draft: &Draft,
) -> Result<Option<String>, Error> {
    let stored = stored_components(cal, &occurrence.uid)?;
    let now = Utc::now();
    let new_uid = write::new_uid(now);
    let split = split::split(
        &stored.components.join("\r\n"),
        occurrence,
        draft,
        &new_uid,
        now,
    )
    .map_err(|c| Error(c.into()))?;
    let Some(split) = split else {
        return modify_in(cal, occurrence, Scope::All, draft).map(|()| None);
    };
    let _: Vec<String> = cal
        .call("CreateObjects", &(vec![split.new_series], 0u32))
        .map_err(|e| step("create-new", e))?;
    let cut = cal
        .call_method("ModifyObjects", &(vec![split.cut.old], "all", 0u32))
        .map_err(|e| step("cut-old", e));
    if let Err(e) = cut {
        let _ = remove_uid(cal, &new_uid);
        return Err(e);
    }
    for text in split.moved {
        if let Err(e) = cal.call_method("ModifyObjects", &(vec![text], "this", 0u32)) {
            // The old series was cut already: make it whole again and drop the new one, so the moved
            // instances after the cut do not show next to a second series.
            let original = write::component_texts(&stored.components.join("\r\n"))
                .into_iter()
                .find(|(is_instance, _)| !is_instance)
                .map(|(_, text)| text);
            if let Some(text) = original {
                let _ = cal.call_method("ModifyObjects", &(vec![text], "all", 0u32));
            }
            let _ = remove_uid(cal, &new_uid);
            return Err(step("add-moved", e));
        }
    }
    remove_instances(cal, &occurrence.uid, split.cut.gone)?;
    Ok(Some(new_uid))
}

fn remove_following(cal: &Proxy<'_>, occurrence: &Event) -> Result<(), Error> {
    let stored = stored_components(cal, &occurrence.uid)?;
    let cut = split::truncate(&stored.components.join("\r\n"), occurrence)
        .map_err(|c| Error(c.into()))?;
    let Some(cut) = cut else {
        return remove_uid(cal, &occurrence.uid);
    };
    cal.call_method("ModifyObjects", &(vec![cut.old], "all", 0u32))
        .map_err(|e| step("cut-old", e))?;
    remove_instances(cal, &occurrence.uid, cut.gone)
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

    #[test]
    fn a_moved_instance_is_found_by_its_recurrence_id_whatever_its_form() {
        let stored = Saved {
            components: vec![
                "BEGIN:VEVENT\r\nUID:s\r\nDTSTART:20270301T090000Z\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n".into(),
                "BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270304T090000\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n".into(),
            ],
            removed: None,
            modified: None,
        };
        let text = stored_instance(&stored, "20270304T090000").unwrap();
        assert!(text.contains("SUMMARY:Moved\r\n"));
        assert_eq!(stored_instance(&stored, "20270305T090000"), None);
    }
}
