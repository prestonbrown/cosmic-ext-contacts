//! A daily series with three changed days, on a local calendar or on the fake server.
#![allow(dead_code)]

use std::path::Path;

use eds_calendar::{Client, Event, Saved, Scope, Source};

use super::{ME, Rig, Server, caldav, dav_source, nd, source, utc, wait};

const NY: &str = "TZID=America/New_York";

/// Every day at 9:00 from 8 March 2027 with the 9th skipped, and the 11th, 12th and 16th changed: own titles
/// and 15:00. `who` is lines for guests.
pub fn gym(uid: &str, who: &str) -> Vec<String> {
    let mut all = vec![format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20270301T080000Z\r\nSEQUENCE:3\r\nSUMMARY:Gym\r\nLOCATION:Hall\r\n\
DTSTART;{NY}:20270308T090000\r\nDTEND;{NY}:20270308T100000\r\nRRULE:FREQ=DAILY;UNTIL=20270319T130000Z\r\n\
EXDATE;{NY}:20270309T090000\r\n{who}END:VEVENT\r\n"
    )];
    for (day, title) in [(11, "Eleven"), (12, "Twelve"), (16, "Gym")] {
        all.push(format!(
            "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20270301T080000Z\r\nSEQUENCE:5\r\nSUMMARY:{title}\r\n\
LOCATION:Hall\r\nRECURRENCE-ID;{NY}:202703{day}T090000\r\nDTSTART;{NY}:202703{day}T150000\r\n\
DTEND;{NY}:202703{day}T160000\r\n{who}X-DAY:{day}\r\nEND:VEVENT\r\n"
        ));
    }
    all
}

pub fn guests() -> String {
    format!(
        "ORGANIZER:mailto:{ME}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}\r\n\
ATTENDEE;PARTSTAT=ACCEPTED:mailto:lena@example.test\r\n"
    )
}

/// A calendar on the private EDS: the local one, or one on the fake server.
pub struct Place {
    // Dropped before the rig, whose folder it is in.
    pub server: Option<Server>,
    pub client: Client,
    pub source: Source,
    pub rig: Rig,
}

pub fn local() -> Place {
    let rig = Rig::start();
    let client = rig.client();
    let source = source(&client.sources().unwrap(), "Work");
    Place {
        server: None,
        client,
        source,
        rig,
    }
}

pub fn remote() -> Place {
    let rig = Rig::start();
    let object = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VEVENT\r\nUID:other\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Other\r\nDTSTART:20270301T150000Z\r\nDTEND:20270301T160000Z\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";
    let (server, port) = caldav(&rig, "other", object, &[]);
    let webdav = format!("CalendarAutoSchedule=true\nEmailAddress={ME}\n");
    let (client, source) = dav_source(&rig, "rig-dav", "Server", "Calendar", &port, &webdav);
    wait("event", || {
        client.has_events(&source).unwrap().then_some(())
    });
    Place {
        server: Some(server),
        client,
        source,
        rig,
    }
}

/// The components as sets of lines, without what EDS stamps on them and without SEQUENCE.
pub fn plain(components: &[String]) -> Vec<String> {
    let text = components.join("\r\n").replace("\r\n ", "");
    let mut all: Vec<String> = text
        .split("BEGIN:VEVENT")
        .skip(1)
        .map(|block| {
            let end = block.find("END:VEVENT").unwrap();
            let stamps = [
                "DTSTAMP",
                "LAST-MODIFIED",
                "CREATED",
                "X-EVOLUTION",
                "SEQUENCE",
            ];
            let mut lines: Vec<&str> = block[..end]
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !stamps.iter().any(|s| l.starts_with(s)))
                .collect();
            lines.sort_unstable();
            lines.join("|")
        })
        .collect();
    all.sort();
    all
}

impl Place {
    pub fn dir(&self) -> &Path {
        &self.server.as_ref().unwrap().dir
    }

    /// Sets or takes away a control file of the fake server.
    pub fn control(&self, name: &str, text: Option<&str>) {
        let file = self.dir().join(name);
        match text {
            Some(text) => std::fs::write(file, text).unwrap(),
            None => std::fs::remove_file(file).unwrap(),
        }
    }

    pub fn add(&self, uid: &str, who: &str) {
        let saved = Saved {
            components: gym(uid, who),
            ..Default::default()
        };
        self.client.restore_event(&self.source, &saved).unwrap();
        if self.server.is_none() {
            // The local calendar's file is written a moment after the change.
            let file = self
                .rig
                .dir
                .join("data/evolution/calendar/rig-work/calendar.ics");
            wait("file", || {
                let text = std::fs::read_to_string(&file).unwrap_or_default();
                (text.matches(uid).count() == 4).then_some(())
            });
        }
    }

    pub fn stored(&self, uid: &str) -> Vec<String> {
        let c = self.rig.client();
        plain(&c.snapshot_event(&self.source, uid).unwrap().components)
    }

    /// What the server holds, or for the local calendar what EDS does.
    pub fn held(&self, uid: &str) -> Vec<String> {
        if self.server.is_none() {
            return self.stored(uid);
        }
        let of = |p: &Path| std::fs::read_to_string(p).unwrap();
        let files = std::fs::read_dir(self.dir()).unwrap();
        files
            .map(|f| f.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "ics"))
            .map(|p| of(&p))
            .find(|t| t.contains(&format!("UID:{uid}\r")))
            .map_or(Vec::new(), |t| plain(&[t]))
    }

    /// How many series the calendar has besides `other`: two after a split.
    pub fn copies(&self) -> usize {
        let read = self.client.read_calendar(
            &self.source,
            chrono_tz::America::New_York,
            utc(2027, 3, 1),
            utc(2027, 4, 1),
        );
        let mut uids: Vec<String> = read
            .unwrap()
            .events
            .into_iter()
            .filter(|e| e.uid.starts_with("gym") || e.uid.contains("@cosmic-ext-calendar"))
            .map(|e| e.uid)
            .collect();
        uids.sort();
        uids.dedup();
        uids.len()
    }

    pub fn on(&self, uid: &str, day: u32) -> Event {
        let read = self.client.read_calendar(
            &self.source,
            chrono_tz::America::New_York,
            utc(2027, 3, 1),
            utc(2027, 4, 1),
        );
        read.unwrap()
            .events
            .into_iter()
            .find(|e| e.uid == uid && e.start == nd(2027, 3, day, 9, 0))
            .unwrap()
    }

    pub fn puts(&self) -> Vec<String> {
        let dir = std::fs::read_dir(self.dir().join("puts")).unwrap();
        let mut files: Vec<_> = dir.map(|f| f.unwrap().path()).collect();
        files.sort();
        files
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect()
    }

    /// Removes the whole event, wherever its days are.
    pub fn remove(&self, uid: &str) {
        let read = self.client.read_calendar(
            &self.source,
            chrono_tz::America::New_York,
            utc(2027, 3, 1),
            utc(2027, 4, 1),
        );
        let mut all = read.unwrap().events.into_iter();
        let one = all.find(|e| e.uid == uid).unwrap();
        self.client
            .remove_event(&self.source, &one, Scope::All)
            .unwrap();
    }
}
