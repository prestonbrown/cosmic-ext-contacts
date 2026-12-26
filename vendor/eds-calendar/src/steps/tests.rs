use super::*;

const NY: &str = "DTSTART;TZID=America/New_York:20270308T090000";

fn series(more: &str) -> String {
    format!("BEGIN:VEVENT\r\nUID:a\r\n{NY}\r\nRRULE:FREQ=DAILY\r\n{more}END:VEVENT\r\n")
}

/// A changed day of March at 9:00 in New York, titled `title`.
fn day(day: u32, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=America/New_York:202703{day:02}T090000\r\n\
SUMMARY:{title}\r\nEND:VEVENT\r\n"
    )
}

fn id(day: u32) -> String {
    format!("202703{day:02}T090000")
}

fn moves(all: &[(u32, u32)]) -> Vec<Move> {
    all.iter().map(|(a, b)| (id(*a), id(*b))).collect()
}

/// The steps in short: `+11 Ten`, `-10`, `series`.
fn short(steps: &[Step]) -> Vec<String> {
    steps
        .iter()
        .map(|s| match s {
            Step::Day(text) => {
                let title = text.split("SUMMARY:").nth(1).unwrap().lines().next();
                let rid = text.split("RECURRENCE-ID").nth(1).unwrap().lines().next();
                let rid = rid.unwrap().rsplit(':').next().unwrap();
                format!("+{} {}", &rid[6..8], title.unwrap())
            }
            Step::Remove(rid) => format!("-{}", &rid[6..8]),
            Step::Series(_) => "series".into(),
        })
        .collect()
}

/// The titles in the calendar after each step, as EDS keeps changed days: one for each RECURRENCE-ID.
fn titles_after_each(now: &[String], steps: &[Step]) -> Vec<Vec<String>> {
    let mut held: std::collections::BTreeMap<String, String> = Default::default();
    let title = |t: &str| {
        t.split("SUMMARY:")
            .nth(1)
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_string()
    };
    for d in parts(now).days {
        held.insert(d.rid, title(&d.text));
    }
    let mut out = Vec::new();
    for s in steps {
        match s {
            Step::Day(text) => {
                held.insert(day_ids(std::slice::from_ref(text)).remove(0), title(text));
            }
            Step::Remove(rid) => {
                held.remove(rid).expect("only a stored day is removed");
            }
            Step::Series(_) => {}
        }
        out.push(held.values().cloned().collect());
    }
    out
}

fn all_there(now: &[String], steps: &[Step], titles: &[&str]) {
    for (n, held) in titles_after_each(now, steps).iter().enumerate() {
        for t in titles {
            assert!(
                held.iter().any(|h| h == t),
                "{t} is gone after step {n}: {:?}",
                short(steps)
            );
        }
    }
}

#[test]
fn a_chain_of_days_is_written_from_its_far_end() {
    let now = [
        series(""),
        day(10, "Ten"),
        day(11, "Eleven"),
        day(12, "Twelve"),
    ];
    let later = [
        series("X:1\r\n"),
        day(11, "Ten"),
        day(12, "Eleven"),
        day(13, "Twelve"),
    ];
    let steps_later = steps(&now, &later, &moves(&[(10, 11), (11, 12), (12, 13)]));
    assert_eq!(
        short(&steps_later),
        ["+13 Twelve", "+12 Eleven", "+11 Ten", "-10", "series"]
    );
    all_there(&now, &steps_later, &["Ten", "Eleven", "Twelve"]);
    // Back again, from the other end.
    let back = steps(&later, &now, &moves(&[(11, 10), (12, 11), (13, 12)]));
    assert_eq!(
        short(&back),
        ["+10 Ten", "+11 Eleven", "+12 Twelve", "-13", "series"]
    );
    all_there(&later, &back, &["Ten", "Eleven", "Twelve"]);
}

#[test]
fn days_apart_are_all_written_before_the_old_ones_go() {
    let now = [series(""), day(10, "Ten"), day(15, "Fifteen")];
    let later = [series("X:1\r\n"), day(11, "Ten"), day(16, "Fifteen")];
    let s = steps(&now, &later, &moves(&[(10, 11), (15, 16)]));
    assert_eq!(
        short(&s),
        ["+11 Ten", "+16 Fifteen", "-10", "-15", "series"]
    );
}

#[test]
fn a_day_that_goes_does_not_hold_up_the_one_that_takes_its_place() {
    let now = [series(""), day(10, "Ten"), day(11, "Eleven")];
    let later = [series("X:1\r\n"), day(11, "Ten")];
    let s = steps(&now, &later, &moves(&[(10, 11)]));
    assert_eq!(short(&s), ["+11 Ten", "-10", "series"]);
}

#[test]
fn a_day_that_keeps_its_place_is_never_removed_and_an_unchanged_one_is_not_written() {
    let now = [series(""), day(10, "Ten"), day(11, "Eleven")];
    let renamed = [series("X:1\r\n"), day(10, "New"), day(11, "Eleven")];
    assert_eq!(short(&steps(&now, &renamed, &[])), ["+10 New", "series"]);
    assert_eq!(short(&steps(&now, &now, &[])), [""; 0]);
    let stamped = [
        series("LAST-MODIFIED:20270301T000000Z\r\n"),
        day(10, "Ten"),
        day(11, "Eleven"),
    ];
    assert_eq!(short(&steps(&now, &stamped, &[])), [""; 0]);
}

#[test]
fn the_series_is_written_after_a_removal_even_when_it_did_not_change() {
    // EDS leaves a skipped day on the series in place of the removed one.
    let now = [series(""), day(10, "Ten")];
    assert_eq!(short(&steps(&now, &now[..1], &[])), ["-10", "series"]);
}

#[test]
fn a_place_written_in_utc_is_emptied_before_it_is_taken() {
    // 14:00 UTC is 9:00 in New York on 11 March.
    let in_utc = day(11, "Eleven").replace(
        ";TZID=America/New_York:20270311T090000",
        ":20270311T140000Z",
    );
    let later_utc = in_utc.replace("20270311T140000Z", "20270312T140000Z");
    let now = [series(""), day(10, "Ten"), in_utc];
    let later = [series("X:1\r\n"), day(11, "Ten"), later_utc];
    let ids = vec![
        (id(10), id(11)),
        ("20270311T140000Z".into(), "20270312T140000Z".into()),
    ];
    let s = steps(&now, &later, &ids);
    assert_eq!(short(&s), ["+12 Eleven", "-11", "+11 Ten", "-10", "series"]);
    all_there(&now, &s, &["Ten", "Eleven"]);
}

#[test]
fn nothing_is_written_with_a_lower_sequence_than_it_replaces() {
    let now = [
        series("SEQUENCE:7\r\n"),
        day(10, "Ten"),
        day(11, "Eleven\r\nSEQUENCE:5"),
    ];
    let later = [
        series("SEQUENCE:3\r\nX:1\r\n"),
        day(11, "Ten\r\nSEQUENCE:2"),
        day(12, "Eleven\r\nSEQUENCE:5"),
    ];
    let s = steps(&now, &later, &moves(&[(10, 11), (11, 12)]));
    let text = |n: usize| match &s[n] {
        Step::Day(t) | Step::Series(t) => t.clone(),
        Step::Remove(_) => panic!("a removal"),
    };
    assert_eq!(short(&s), ["+12 Eleven", "+11 Ten", "-10", "series"]);
    assert_eq!(text(1), day(11, "Ten\r\nSEQUENCE:5"));
    assert_eq!(text(3), series("SEQUENCE:7\r\nX:1\r\n"));
    // One without the line gets it, and an alarm's own lines are left alone.
    let alarm = "BEGIN:VALARM\r\nSEQUENCE:9\r\nEND:VALARM\r\n";
    assert_eq!(
        at_least(&series(alarm), 4),
        series(alarm).replace("BEGIN:VEVENT\r\n", "BEGIN:VEVENT\r\nSEQUENCE:4\r\n")
    );
    assert_eq!(
        at_least(&series("SEQUENCE:4\r\n"), 4),
        series("SEQUENCE:4\r\n")
    );
}

fn hours_later(day: &str) -> String {
    day.replace("T090000", "T100000")
}

#[test]
fn a_new_time_gets_a_place_on_the_series_before_a_changed_day_goes_there() {
    let skipped = "EXDATE;TZID=America/New_York:20270309T090000\r\n";
    let now = [series(skipped), day(10, "Ten"), day(12, "Twelve")];
    let later: Vec<String> = now.iter().map(|t| hours_later(t)).collect();
    let ids: Vec<Move> = [10, 12].map(|d| (id(d), hours_later(&id(d)))).to_vec();
    let s = steps(&now, &later, &ids);
    assert_eq!(
        short(&s),
        ["series", "+10 Ten", "+12 Twelve", "-10", "-12", "series"]
    );
    let Step::Series(first) = &s[0] else {
        panic!("the series is first")
    };
    let places = "RDATE;TZID=America/New_York:20270310T100000\r\nRDATE;TZID=America/New_York:20270312T100000\r\n";
    assert_eq!(*first, series(&format!("{skipped}{places}")));
    // Guests would be told of each write.
    let guest = |t: &String| {
        t.replace(
            "UID:a\r\n",
            "UID:a\r\nATTENDEE:mailto:lena@example.test\r\n",
        )
    };
    let who: Vec<String> = now.iter().map(guest).collect();
    let told: Vec<String> = later.iter().map(guest).collect();
    assert_eq!(
        short(&steps(&who, &told, &ids)),
        ["+10 Ten", "+12 Twelve", "-10", "-12", "series"]
    );
}

#[test]
fn a_changed_day_that_goes_to_a_skipped_day_ends_the_skipping_first() {
    let now = [
        series("EXDATE;TZID=America/New_York:20270310T090000,20270311T090000\r\n"),
        day(12, "Twelve"),
    ];
    let later = [
        series("EXDATE;TZID=America/New_York:20270309T090000,20270310T090000\r\n"),
        day(11, "Twelve"),
    ];
    let s = steps(&now, &later, &moves(&[(12, 11)]));
    assert_eq!(short(&s), ["series", "+11 Twelve", "-12", "series"]);
    assert_eq!(
        s[0],
        Step::Series(series("EXDATE;TZID=America/New_York:20270310T090000\r\n"))
    );
}

/// Going back from a half-way state writes the series last even when its text did not change.
#[test]
fn a_place_made_for_a_day_is_taken_away_again() {
    let now = [series("SEQUENCE:7\r\n"), day(12, "Twelve")];
    let extra = "RDATE;TZID=America/New_York:20270401T100000\r\n";
    let later = [series(extra), day(12, "Twelve"), day(1, "First")];
    let s = steps(&now, &later, &[]);
    // 1 March is before the series: it has no place, and gets one only while the days are written.
    assert_eq!(short(&s), ["series", "+01 First", "series"]);
    let same = [now[0].clone(), day(12, "Twelve"), day(1, "First")];
    let s = steps(&now, &same, &[]);
    assert_eq!(short(&s), ["series", "+01 First", "series"]);
    assert_eq!(s[2], Step::Series(now[0].clone()));
}

/// Guests take a day out of their calendars only when the SEQUENCE rises.
#[test]
fn a_skipped_day_raises_the_sequence() {
    let slot = wall_time(&id(10), &[], chrono_tz::Tz::UTC).unwrap();
    let step = skip(&[series("SEQUENCE:4\r\n")], slot);
    let Some(Step::Series(text)) = step else {
        panic!("{step:?}");
    };
    assert!(text.contains("SEQUENCE:5\r\n"), "{text}");
    assert!(text.contains("EXDATE;TZID=America/New_York:20270310T090000\r\n"));
    assert_eq!(skip(&[day(10, "Ten")], slot), None);
}

/// `now` with a place that someone gave to `n`.
fn placed(now: &[String], n: usize) -> Vec<String> {
    let mut now = now.to_vec();
    now[n] = now[n].replace("END:VEVENT", "LOCATION:Phone\r\nEND:VEVENT");
    now
}

/// `now` after a server has put lines of its own on `n`.
fn added_to(now: &[String], n: usize) -> Vec<String> {
    let mut now = now.to_vec();
    now[n] = now[n].replace("END:VEVENT", "X-SERVER:1\r\nEND:VEVENT");
    now
}

#[test]
fn a_state_is_ours_when_only_our_write_changed_it() {
    let skip = "EXDATE;TZID=America/New_York:20270312T090000\r\n";
    let old = vec![series(""), day(11, "Eleven"), day(12, "Twelve")];
    let ten = Step::Day(day(10, "Ten"));
    let with_ten = [old.clone(), vec![day(10, "Ten")]].concat();
    assert!(follows(&old, &ten, &with_ten));
    for n in 0..4 {
        assert!(follows(&old, &ten, &added_to(&with_ten, n)));
    }
    assert!(!follows(&old, &ten, &old), "not there");
    assert!(!follows(&old, &ten, &placed(&with_ten, 1)), "another day");
    assert!(!follows(&old, &ten, &placed(&with_ten, 0)), "the series");
    let mut renamed = with_ten.clone();
    renamed[3] = day(10, "Phone 555-0100");
    assert!(!follows(&old, &ten, &renamed), "another title");
    let mut own_way = with_ten.clone();
    own_way[3] = day(10, "Ten").replace("SUMMARY", "DESCRIPTION:<p>Shoes</p>\r\nSUMMARY");
    own_way[3] = own_way[3].replace("America/New_York:", "My Zone:");
    assert!(
        follows(&old, &ten, &own_way),
        "notes and a zone in its own way"
    );
    let mut moved = with_ten.clone();
    moved[3] = day(10, "Ten").replace("SUMMARY", "DTSTART:20270310T180000Z\r\nSUMMARY");
    assert!(!follows(&old, &ten, &moved), "another time");

    let remove = Step::Remove(id(12));
    let without = vec![series(skip), day(11, "Eleven")];
    assert!(follows(&old, &remove, &without));
    assert!(!follows(&old, &remove, &old), "still there");
    let mut renamed = without.clone();
    renamed[1] = day(11, "Phone 555-0100");
    assert!(!follows(&old, &remove, &renamed), "another day");
    assert!(!follows(&old, &remove, &placed(&without, 0)), "the series");

    let titled = Step::Series(series("SUMMARY:Gym\r\n"));
    let mut new = old.clone();
    new[0] = series("SUMMARY:Gym\r\n");
    assert!(follows(&old, &titled, &added_to(&new, 0)));
    assert!(!follows(&old, &titled, &old), "the old title");
    assert!(!follows(&old, &titled, &new[..2]), "a day less");
}

#[test]
fn a_server_that_leaves_extra_dates_out_has_changed_nothing_else() {
    let place = "RDATE;TZID=America/New_York:20270401T120000\r\n";
    let old = [series(""), day(11, "Eleven")];
    let step = Step::Series(series(&format!("SUMMARY:New\r\n{place}")));
    let now = |lines: &str| [series(lines), day(11, "Eleven")];
    assert!(follows(&old, &step, &now("SUMMARY:New\r\n")));
    assert!(!follows(&old, &step, &now("SUMMARY:Phone\r\n")));
    let other = "SUMMARY:New\r\nRDATE;TZID=America/New_York:20270402T120000\r\n";
    assert!(!follows(&old, &step, &now(other)), "another extra date");
}

#[test]
fn a_skipped_day_can_come_back_as_a_canceled_one() {
    let skip = "EXDATE;TZID=America/New_York:20270312T090000\r\n";
    let canceled = |n: u32| {
        let off = format!(
            "DTSTART;TZID=America/New_York:202703{n}T090000\r\nSTATUS:CANCELLED\r\nSUMMARY"
        );
        day(n, "Gym").replace("SUMMARY", &off)
    };
    let old = [series(skip), day(11, "Eleven")];
    let ten = Step::Day(day(10, "Ten"));
    let now = |n| [series(""), day(11, "Eleven"), day(10, "Ten"), canceled(n)];
    assert!(follows(&old, &ten, &now(12)));
    assert!(!follows(&old, &ten, &now(13)), "deleted by someone");
    let skips = Step::Series(series(skip));
    let before = [series(""), day(11, "Eleven")];
    assert!(follows(
        &before,
        &skips,
        &[series(""), day(11, "Eleven"), canceled(12)]
    ));
    let remove = Step::Remove(id(11));
    assert!(follows(&before, &remove, &[series(""), canceled(11)]));
    // The next write of the series no longer names the day.
    let off = [series(""), day(11, "Eleven"), canceled(12)];
    let titled = |t: &str| [series(t), day(11, "Eleven"), canceled(12)];
    let new = Step::Series(series("SUMMARY:New\r\n"));
    assert!(follows(&off, &new, &titled("SUMMARY:New\r\n")));
    assert!(!follows(&off, &new, &titled("SUMMARY:Phone\r\n")));
}

#[test]
fn a_write_is_waited_for_by_what_it_says_that_is_new() {
    let day = |n: u32, title: &str| {
        let start = format!("DTSTART;TZID=America/New_York:202703{n}T150000\r\nSUMMARY");
        day(n, title).replace("SUMMARY", &start)
    };
    let old = [series(""), day(11, "Eleven")];
    let news = |t: String| News::of(&old, &t);
    assert!(news(series("SEQUENCE:0\r\n")) != News::Days);
    assert!(news(day(11, "Eleven")) == News::Nothing);
    assert!(news(day(11, "Ten")) == News::Text);
    assert!(news(series("RDATE;TZID=America/New_York:20270310T120000\r\n")) == News::Text);
    assert!(news(day(12, "Eleven")) == News::Days);
    assert!(news(series("").replace("DAILY", "WEEKLY")) == News::Days);
}

#[test]
fn midnight_is_not_the_place_of_an_all_day_occurrence() {
    let all_day = "BEGIN:VEVENT\r\nUID:a\r\nDTSTART;VALUE=DATE:20270308\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
    let midnight = day(11, "Eleven").replace("T090000", "T000000");
    let p = parts(&[all_day.to_string(), midnight]);
    let at = |rid: &str| p.day_at(rid, Tz::UTC).is_some();
    assert_eq!((at("20270311"), at("20270311T000000")), (false, true));
    let own = day(11, "Eleven").replace(
        ";TZID=America/New_York:20270311T090000",
        ";VALUE=DATE:20270311",
    );
    let p = parts(&[all_day.to_string(), own]);
    let at = |rid: &str| p.day_at(rid, Tz::UTC).is_some();
    assert_eq!((at("20270311"), at("20270311T000000")), (true, false));
}

#[test]
fn a_write_before_others_is_waited_for_longer_than_the_last() {
    let long = |last: bool| -> i64 {
        let all = News::Text.pauses(last).iter();
        all.map(|p| p.num_milliseconds()).sum()
    };
    assert_eq!((long(false), long(true)), (7500, 1000));
}
