//! Timing marks for the speed script, switched on by `CONTACTS_PROBE=1`. Marks hold counts and times only.

use std::sync::OnceLock;

use cosmic::iced::core::{
    Layout, Length, Rectangle, Size, Widget, layout, mouse, renderer, widget::Tree,
};

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CONTACTS_PROBE").is_some())
}

/// Microseconds since the Unix epoch.
pub fn wall_us() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros())
}

/// CPU time of the calling thread, microseconds.
pub fn thread_cpu_us() -> u128 {
    cpu_us(libc::CLOCK_THREAD_CPUTIME_ID)
}

/// CPU time of the whole process, microseconds.
pub fn process_cpu_us() -> u128 {
    cpu_us(libc::CLOCK_PROCESS_CPUTIME_ID)
}

fn cpu_us(clock: libc::clockid_t) -> u128 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec for the call to fill.
    unsafe { libc::clock_gettime(clock, &mut t) };
    t.tv_sec as u128 * 1_000_000 + t.tv_nsec as u128 / 1000
}

/// Resident memory in kilobytes, from `/proc/self/status`.
pub fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| {
                l.strip_prefix("VmRSS:")?
                    .trim()
                    .trim_end_matches("kB")
                    .trim()
                    .parse()
                    .ok()
            })
        })
        .unwrap_or(0)
}

/// One line for the script: `P <wall µs> <name> <fields>`.
pub fn mark(name: &str, fields: &str) {
    if enabled() {
        eprintln!("P {} {name} {fields}", wall_us());
    }
}

/// A 1 by 1 widget that writes a line each time the window is drawn, with the counters of the actions the
/// script is timing.
pub struct Frame {
    pub search: u64,
    pub select: u64,
    pub typed: u64,
}

impl<Message> Widget<Message, cosmic::Theme, cosmic::Renderer> for Frame {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(1.0), Length::Fixed(1.0))
    }

    fn layout(&mut self, _: &mut Tree, _: &cosmic::Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(1.0, 1.0))
    }

    fn draw(
        &self,
        _: &Tree,
        _: &mut cosmic::Renderer,
        _: &cosmic::Theme,
        _: &renderer::Style,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        mark(
            "frame",
            &format!(
                "cpu={} search={} select={} typed={}",
                thread_cpu_us(),
                self.search,
                self.select,
                self.typed
            ),
        );
    }
}

impl<'a, Message: 'a> From<Frame> for cosmic::Element<'a, Message> {
    fn from(f: Frame) -> Self {
        cosmic::Element::new(f)
    }
}
