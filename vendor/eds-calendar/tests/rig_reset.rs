//! Another device puts changed days back to their series around a save, an Undo or a Restore: the days are then
//! missing, as if the server had left them out, and only its version of the event tells the two apart. On the private
//! EDS of `tools/test-eds.sh`. Run with `tools/test-eds.sh test`.

mod common;

use chrono::Duration;
use common::draft;
use common::gym::{Place, gym, plain, remote};
use eds_calendar::{Failed, Repeat, Saved, Scope};

#[derive(Clone, Copy, Debug)]
enum Edit {
    Hour,
    Title,
    /// An hour later from the 10th on.
    Following,
}
use Edit::{Following, Hour, Title};

/// How the server answers a write.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    WithEtag,
    WithoutEtag,
    /// Without an ETag, and with a line of its own in every VEVENT.
    AddsLines,
}

fn put(at: &Place) {
    let saved = Saved {
        components: gym("gym", ""),
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

fn save(at: &Place, edit: Edit) -> Result<Option<Saved>, Failed> {
    let (day, hours, scope) = match edit {
        Hour => (8, 1, Scope::All),
        Title => (8, 0, Scope::All),
        Following => (10, 1, Scope::Following),
    };
    let e = at.on("gym", day);
    let start = e.start + Duration::hours(hours);
    let title = if matches!(edit, Title) { "New" } else { "Gym" };
    let mut d = draft(title, start, start + e.duration);
    d.location = e.location.clone();
    d.repeat = Repeat::Unchanged;
    at.client.modify_event_saving(&at.source, &e, scope, &d)
}

fn code(r: Result<(), Failed>) -> String {
    r.expect_err("a failure").error.0
}

/// The events of the calendar as the server has them, without the lines it adds.
fn held(at: &Place) -> Vec<String> {
    let files = std::fs::read_dir(at.dir()).unwrap();
    let texts: Vec<String> = files
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ics") && !p.ends_with("other.ics"))
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect();
    let all = plain(&texts);
    all.iter().map(|t| t.replace("|X-MARK:1", "")).collect()
}

fn without(all: &[String], titles: &[&str]) -> Vec<String> {
    let mut all = all.to_vec();
    all.retain(|t| !titles.iter().any(|n| t.contains(&format!("SUMMARY:{n}"))));
    all
}

/// Runs `f` for each way a server answers. `f` gets a calendar with the event in it, how many writes the save takes,
/// and what the server holds after it.
fn each(edits: &[Edit], f: impl Fn(&Place, Edit, Way, usize, &[String])) {
    let at = remote();
    for way in [Way::WithEtag, Way::WithoutEtag, Way::AddsLines] {
        match way {
            Way::WithEtag => {}
            Way::WithoutEtag => at.control("noetag", Some("")),
            Way::AddsLines => at.control("titles", Some("mark")),
        }
        for edit in edits {
            put(&at);
            let before = at.puts().len();
            let saved = save(&at, *edit).unwrap().unwrap();
            let writes = at.puts().len() - before;
            let after = held(&at);
            at.client.restore_event(&at.source, &saved).unwrap();
            assert_eq!(held(&at), plain(&gym("gym", "")), "{edit:?}, {way:?}");
            f(&at, *edit, way, writes, &after);
            at.remove("gym");
        }
    }
}

const RESETS: [&[&str]; 2] = [&["Twelve"], &["Eleven", "Twelve"]];

fn reset(titles: &[&str]) -> String {
    let named: Vec<String> = titles.iter().map(|t| format!("SUMMARY:{t}")).collect();
    format!("{}=>reset", named.join("&"))
}

/// Removes every series that a change added.
fn clear(at: &Place) {
    for f in std::fs::read_dir(at.dir()).unwrap() {
        let p = f.unwrap().path();
        if p.extension().is_some_and(|e| e == "ics") && !p.ends_with("other.ics") {
            std::fs::remove_file(p).unwrap();
        }
    }
    common::wait("empty", || {
        at.client.refresh(&at.source).unwrap();
        at.stored("gym").is_empty().then_some(())
    });
}

#[test]
fn a_reset_right_after_a_save_stays_until_someone_asks_for_the_days() {
    let run = |edits: &[Edit]| {
        each(edits, |at, edit, way, writes, after| {
            for titles in RESETS {
                let what = format!("{edit:?}, {way:?}, {titles:?}");
                // The added series is written first, with its three days.
                let last = if matches!(edit, Following) { 4 } else { writes };
                at.control("after", Some(&format!("{last}|{}", reset(titles))));
                let failed = save(at, edit).expect_err(&what);
                assert_eq!(failed.error.0, "days-missing", "{what}");
                let kept = failed.kept.expect(&what);
                let days: Vec<usize> = kept.missing.iter().map(|m| m.days.len()).collect();
                assert_eq!(days, [titles.len()], "{what}");
                let shape = |all: &[String]| -> Vec<String> {
                    // The UID of the added series is new each time.
                    let mut all: Vec<String> = all
                        .iter()
                        .map(|t| {
                            let lines = t.split('|').filter(|l| !l.starts_with("UID:"));
                            lines.collect::<Vec<_>>().join("|")
                        })
                        .collect();
                    all.sort();
                    all
                };
                assert_eq!(shape(&held(at)), shape(&without(after, titles)), "{what}");

                let puts = at.puts().len();
                assert_eq!(at.client.restore_event(&at.source, &kept), Ok(()), "{what}");
                assert_eq!(at.puts().len() - puts, titles.len(), "{what}");
                assert_eq!(shape(&held(at)), shape(after), "{what}");
                clear(at);
                put(at);
            }
        });
    };
    run(&[Hour, Title]);
    run(&[Following]);
}

#[test]
fn the_days_come_back_to_what_the_event_is_by_then() {
    let at = remote();
    put(&at);
    let before = at.puts().len();
    let saved = save(&at, Hour).unwrap().unwrap();
    let writes = at.puts().len() - before;
    at.client.restore_event(&at.source, &saved).unwrap();
    at.control("after", Some(&format!("{writes}|{}", reset(&["Twelve"]))));
    let kept = save(&at, Hour).unwrap_err().kept.unwrap();

    let file = at.dir().join("gym.ics");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("LOCATION:Hall", "LOCATION:Phone")).unwrap();
    assert_eq!(at.client.restore_event(&at.source, &kept), Ok(()));
    let now = held(&at);
    let places = |p: &str| now.iter().filter(|t| t.contains(p)).count();
    assert_eq!((places("LOCATION:Phone"), places("LOCATION:Hall")), (3, 1));
    assert!(now.iter().any(|t| t.contains("SUMMARY:Twelve")));

    // Someone deletes the day itself: there is no place for it.
    let text = std::fs::read_to_string(&file).unwrap();
    let day = text
        .split("BEGIN:VEVENT")
        .find(|t| t.contains("SUMMARY:Twelve"));
    let day = format!(
        "BEGIN:VEVENT{}",
        day.unwrap().replace("END:VCALENDAR\r\n", "")
    );
    let skipped =
        "RRULE:FREQ=DAILY;UNTIL=20270319T140000Z\r\nEXDATE;TZID=America/New_York:20270312T100000";
    let text = text
        .replace(&day, "")
        .replace("RRULE:FREQ=DAILY;UNTIL=20270319T140000Z", skipped);
    std::fs::write(&file, text).unwrap();
    let before = held(&at);
    let undone = at.client.restore_event_saving(&at.source, &kept);
    assert_eq!(code(undone), "changed");
    assert_eq!(held(&at), before);
}

#[test]
fn a_reset_is_not_undone_with_the_save_before_it() {
    each(&[Hour, Title], |at, edit, way, _, after| {
        for titles in RESETS {
            let what = format!("{edit:?}, {way:?}, {titles:?}");
            let saved = save(at, edit).expect(&what).expect(&what);
            at.control("before", Some(&format!("1|{}", reset(titles))));
            let undone = at.client.restore_event_saving(&at.source, &saved);
            assert_eq!(code(undone), "changed", "{what}");
            assert_eq!(held(at), without(after, titles), "{what}");
            let again = at.client.restore_event_saving(&at.source, &saved);
            assert_eq!(code(again), "changed", "{what}");
            assert_eq!(held(at), without(after, titles), "{what}");
            clear(at);
            put(at);
        }
    });
}

#[test]
fn a_reset_between_the_writes_of_an_undo_stays() {
    each(&[Hour], |at, _, way, writes, _| {
        for nth in 1..writes {
            let what = format!("{way:?}, after write {nth}");
            let saved = save(at, Hour).expect(&what).expect(&what);
            at.control("after", Some(&format!("{nth}|{}", reset(&["Twelve"]))));
            let undone = at.client.restore_event_saving(&at.source, &saved);
            assert_eq!(code(undone), "changed", "{what}");
            let now = held(at);
            assert_eq!(without(&now, &["Twelve"]), now, "{what}");
            clear(at);
            put(at);
        }
    });
}

/// The text comparison does not count a color, since servers add lines of their own. The server's version tells.
#[test]
fn a_color_from_another_device_is_not_undone_with_the_save_before_it() {
    let at = remote();
    put(&at);
    let before = at.puts().len();
    let saved = save(&at, Hour).unwrap().unwrap();
    let writes = at.puts().len() - before;
    at.client.restore_event(&at.source, &saved).unwrap();
    let color = "SUMMARY:Twelve=>SUMMARY:Twelve\r\nCOLOR:tomato";
    let times = (1..writes).map(|n| ("after", n));
    for (when, nth) in [("before", 1)].into_iter().chain(times) {
        let saved = save(&at, Hour).unwrap().unwrap();
        at.control(when, Some(&format!("{nth}|{color}")));
        let undone = at.client.restore_event_saving(&at.source, &saved);
        assert_eq!(code(undone), "changed", "{when} write {nth}");
        let now = held(&at).join("\n");
        assert!(now.contains("COLOR:tomato"), "{when} write {nth}: {now}");
        clear(&at);
        put(&at);
    }
}

/// The save stops with both places of the 11th there; taking one away is what its next write does too.
#[test]
fn a_change_of_a_half_saved_event_stays() {
    each(&[Hour], |at, _, way, _, _| {
        for titles in [&["Twelve"], &["Eleven"]] {
            let what = format!("{way:?}, {titles:?}");
            at.control("allow", Some("2"));
            let kept = save(at, Hour).expect_err(&what).kept.expect(&what);
            at.control("allow", None);
            at.control("before", Some(&format!("1|{}", reset(titles))));
            let undone = at.client.restore_event_saving(&at.source, &kept);
            assert_eq!(code(undone), "changed", "{what}");
            let now = held(at);
            assert_eq!(without(&now, titles), now, "{what}");
            let again = at.client.restore_event_saving(&at.source, &kept);
            assert_eq!(code(again), "changed", "{what}");
            assert_eq!(held(at), now, "{what}");
            clear(at);
            put(at);
        }
    });
}
