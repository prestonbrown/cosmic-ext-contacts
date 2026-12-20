//! The script the speed gate runs inside the app (`CONTACTS_PERF=1`, with `CONTACTS_PROBE=1`): scrolls, searches
//! and selects on a timer so `tools/speed-gate.sh` can read the timing marks. It sends the same messages a key
//! or click would; the compositor's input path is not part of it.

use std::time::{Duration, Instant};

use contacts_core::ContactId;

use crate::list::Line;
use crate::probe;
use crate::state::State;

pub enum Step {
    None,
    Scroll(f32),
    Search(String),
    Select(ContactId),
    /// Opens the form of the selected contact.
    OpenForm,
    /// Types one letter at the end of the first name.
    Type(char),
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Waiting,
    Steady,
    Fling,
    Search,
    Select,
    Form,
    Typing,
    Done,
}

const SEARCHES: [&str; 24] = [
    "a", "al", "ald", "alde", "alder", "b", "br", "bry", "bryn", "c", "co", "cor", "corin", "d",
    "da", "dar", "dara", "ex", "exa", "exam", "example", "test", "work", "555",
];

/// What the script types into the first name of the open form.
const TYPED: [char; 40] = [
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's',
    't', 'u', 'v', 'w', 'x', 'y', 'z', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l',
    'm', 'n',
];

pub struct Script {
    phase: Phase,
    since: Instant,
    y: f32,
    dir: f32,
    next: usize,
    last_action: Instant,
    ids: Vec<ContactId>,
}

impl Script {
    pub fn from_env() -> Option<Script> {
        std::env::var_os("CONTACTS_PERF").map(|_| Script {
            phase: Phase::Waiting,
            since: Instant::now(),
            y: 0.0,
            dir: 1.0,
            next: 0,
            last_action: Instant::now(),
            ids: Vec::new(),
        })
    }

    pub fn ticking(&self) -> bool {
        !matches!(self.phase, Phase::Waiting | Phase::Done)
    }

    /// Called when the idle measurement is over.
    pub fn start_ticks(&mut self, state: &State) {
        self.ids = state
            .lines()
            .items()
            .iter()
            .filter_map(|l| match l {
                Line::Contact(id) => Some(id.clone()),
                Line::Heading(_) => None,
            })
            .take(60)
            .collect();
        self.enter(Phase::Steady);
    }

    fn enter(&mut self, p: Phase) {
        self.phase = p;
        self.since = Instant::now();
        self.last_action = Instant::now();
        self.next = 0;
        let name = match p {
            Phase::Steady => "scroll-steady",
            Phase::Fling => "scroll-fling",
            Phase::Search => "search-run",
            Phase::Select => "select-run",
            Phase::Form => "form-open",
            Phase::Typing => "type-run",
            Phase::Done => "done",
            Phase::Waiting => "waiting",
        };
        probe::mark("phase", name);
    }

    pub fn step(&mut self, state: &State, now: Instant) -> Step {
        let max = state.lines().max_offset(state.view_h);
        let in_phase = now.duration_since(self.since);
        match self.phase {
            Phase::Waiting => Step::None,
            Phase::Steady => {
                if in_phase > Duration::from_secs(8) {
                    self.enter(Phase::Fling);
                    return Step::None;
                }
                self.move_by(8.0, max)
            }
            Phase::Fling => {
                if in_phase > Duration::from_secs(3) {
                    self.y = 0.0;
                    self.enter(Phase::Search);
                    return Step::Scroll(0.0);
                }
                self.move_by(400.0, max)
            }
            Phase::Search => {
                if now.duration_since(self.last_action) < Duration::from_millis(150) {
                    return Step::None;
                }
                self.last_action = now;
                if self.next < SEARCHES.len() {
                    self.next += 1;
                    return Step::Search(SEARCHES[self.next - 1].to_string());
                }
                self.enter(Phase::Select);
                Step::Search(String::new())
            }
            Phase::Select => {
                if now.duration_since(self.last_action) < Duration::from_millis(120) {
                    return Step::None;
                }
                self.last_action = now;
                if self.next < self.ids.len() {
                    self.next += 1;
                    return Step::Select(self.ids[self.next - 1].clone());
                }
                self.enter(Phase::Form);
                Step::OpenForm
            }
            Phase::Form => {
                if now.duration_since(self.since) < Duration::from_millis(800) {
                    return Step::None;
                }
                self.enter(Phase::Typing);
                Step::None
            }
            Phase::Typing => {
                if now.duration_since(self.last_action) < Duration::from_millis(100) {
                    return Step::None;
                }
                self.last_action = now;
                if self.next < TYPED.len() {
                    self.next += 1;
                    return Step::Type(TYPED[self.next - 1]);
                }
                self.enter(Phase::Done);
                probe::mark("rss", &format!("kb={}", probe::rss_kb()));
                if let Ok(s) = std::fs::read_to_string("/proc/self/status")
                    && let Some(l) = s.lines().find(|l| l.starts_with("VmHWM:"))
                {
                    probe::mark(
                        "rss-peak",
                        l.trim_start_matches("VmHWM:")
                            .trim()
                            .trim_end_matches("kB")
                            .trim(),
                    );
                }
                Step::Exit
            }
            Phase::Done => Step::None,
        }
    }

    fn move_by(&mut self, px: f32, max: f32) -> Step {
        self.y += self.dir * px;
        if self.y >= max {
            self.y = max;
            self.dir = -1.0;
        } else if self.y <= 0.0 {
            self.y = 0.0;
            self.dir = 1.0;
        }
        Step::Scroll(self.y)
    }
}
