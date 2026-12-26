use super::*;

/// Daily at 9:00 in New York from 8 to 19 March 2027, with more lines.
fn series(more: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Gym\r\nDTSTART;TZID=America/New_York:20270308T090000\r\n\
DTEND;TZID=America/New_York:20270308T100000\r\nRRULE:FREQ=DAILY;UNTIL=20270319T130000Z\r\n{more}END:VEVENT\r\n"
    )
}

/// The changed day of `day` March, from `hour` on.
fn day(day: u32, hour: u32, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=America/New_York:202703{day:02}T090000\r\nSUMMARY:{title}\r\n\
DTSTART;TZID=America/New_York:202703{day:02}T{hour:02}0000\r\n\
DTEND;TZID=America/New_York:202703{day:02}T{:02}0000\r\nEND:VEVENT\r\n",
        hour + 1
    )
}

fn id(day: u32) -> String {
    format!("202703{day:02}T090000")
}

fn wanted() -> Vec<String> {
    vec![
        series("EXDATE;TZID=America/New_York:20270309T090000\r\n"),
        day(11, 15, "Eleven"),
        day(12, 15, "Twelve"),
    ]
}

#[test]
fn a_server_may_write_the_same_days_otherwise() {
    let held = [
        // 9:00 in New York is 14:00 UTC until the clocks change on 14 March.
        day(12, 15, "Twelve").replace(
            ";TZID=America/New_York:20270312T090000",
            ":20270312T140000Z",
        ),
        day(11, 15, "Eleven")
            .replace(
                "DTEND;TZID=America/New_York:20270311T160000",
                "DURATION:PT1H",
            )
            .replace(
                "SUMMARY",
                "X-SERVER:1\r\nCREATED:20270101T000000Z\r\nSUMMARY",
            ),
        series("SEQUENCE:9\r\nEXDATE:20270309T140000Z\r\n").replace(
            "RRULE:FREQ=DAILY;UNTIL=20270319T130000Z",
            "RRULE:UNTIL=20270319T200000Z;FREQ=DAILY;INTERVAL=1",
        ),
    ];
    assert!(same_days(&wanted(), &held, &[id(10)]));
}

#[test]
fn a_day_that_is_missing_moved_or_back_is_seen() {
    let all = wanted();
    let with = |n: usize, text: String| {
        let mut held = all.clone();
        held[n] = text;
        held
    };
    let gone = [id(16)];
    assert!(same_days(&all, &all, &gone));
    let cases = [
        ("a changed day is missing", all[..2].to_vec()),
        ("the series is missing", all[1..].to_vec()),
        ("nothing is there", Vec::new()),
        ("another time", with(1, day(11, 16, "Eleven"))),
        (
            "a day with a title of its own is a plain one",
            with(1, day(11, 9, "Gym")),
        ),
        ("a skipped day is back", with(0, series(""))),
        (
            "one more day is skipped",
            with(
                0,
                series("EXDATE;TZID=America/New_York:20270309T090000,20270310T090000\r\n"),
            ),
        ),
        (
            "the series ends earlier",
            with(0, all[0].replace("20270319T", "20270318T")),
        ),
        (
            "a day that was to go",
            all.iter().cloned().chain([day(16, 15, "Gym")]).collect(),
        ),
    ];
    for (what, held) in cases {
        assert!(!same_days(&all, &held, &gone), "{what}");
    }
    // Titles are not days.
    for held in [
        with(1, day(11, 15, "Ten")),
        with(0, all[0].replace("Gym", "Swim")),
    ] {
        assert!(same_days(&all, &held, &gone));
    }
    // A changed day nobody asked about is someone else's.
    let more: Vec<String> = all.iter().cloned().chain([day(17, 15, "Gym")]).collect();
    assert!(same_days(&all, &more, &gone));
}

#[test]
fn a_canceled_day_can_be_a_skipped_one() {
    let canceled = day(11, 9, "Gym").replace("SUMMARY", "STATUS:CANCELLED\r\nSUMMARY");
    let wanted = [series(""), canceled];
    let skipped = [series("EXDATE;TZID=America/New_York:20270311T090000\r\n")];
    assert!(same_days(&wanted, &skipped, &[]));
    assert!(!same_days(&wanted, &[series("")], &[]));
    // And the other way around, but not one that the person did not skip.
    let kept_canceled = [wanted[0].clone(), wanted[1].clone()];
    assert!(same_days(&skipped, &kept_canceled, &[]));
    assert!(!same_days(&[series("")], &kept_canceled, &[]));
    assert!(ours(&kept_canceled, &skipped, &skipped, &[], false));
    assert!(!ours(
        &kept_canceled,
        &[series("")],
        &[series("")],
        &[],
        false
    ));
    assert!(is_as_written(&skipped, &kept_canceled));
    // One that says what the series says can be left out.
    assert!(same_days(
        &[series(""), day(11, 9, "Gym")],
        &[series("")],
        &[]
    ));
}

/// The change moves the canceled 10th to the 12th, which was skipped, and the skipped 12th to the 14th.
#[test]
fn a_canceled_day_can_move_to_a_skipped_one() {
    let canceled = |d| day(d, 9, "Gym").replace("SUMMARY", "STATUS:CANCELLED\r\nSUMMARY");
    let skips = |d| series(&format!("EXDATE;TZID=America/New_York:{}\r\n", id(d)));
    let old = [skips(12), canceled(10)];
    let new = [skips(14), canceled(12)];
    let moves = [(id(10), id(12))];
    assert!(ours(&new, &old, &new, &moves, false));
    assert!(ours(&old, &old, &new, &moves, false));
}

#[test]
fn a_day_with_something_of_its_own_must_be_kept() {
    let guests = |lena: &str| {
        format!(
            "ATTENDEE;PARTSTAT=ACCEPTED:mailto:river@example.test\r\n\
ATTENDEE;PARTSTAT={lena}:mailto:lena@example.test\r\n"
        )
    };
    let alert = "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n";
    let with = |lines: &str| day(11, 9, "Gym").replace("END:VEVENT", &format!("{lines}END:VEVENT"));
    let accepted = guests("ACCEPTED");
    let held = [series(&accepted)];
    let kept = |day: String| same_days(&[series(&accepted), day], &held, &[]);
    assert!(kept(with(&accepted)));
    assert!(!kept(with(&guests("DECLINED"))), "a guest's reply");
    for own in ["DESCRIPTION:Shoes\r\n", "LOCATION:Hall\r\n", alert] {
        assert!(!kept(with(&format!("{accepted}{own}"))), "{own}");
    }
}

#[test]
fn an_event_without_a_zone_is_compared_by_the_clock() {
    let floating = |t: String| t.replace(";TZID=America/New_York", "");
    let ours = [floating(series("")).replace("130000Z", "090000")];
    assert!(same_days(&ours, &[series("")], &[]));
    assert!(!same_days(
        &ours,
        &[series("").replace("T090000", "T080000")],
        &[]
    ));
}

#[test]
fn a_place_is_a_day_of_the_rule_or_an_extra_one_that_is_not_skipped() {
    let held = wanted();
    let shown = |rid: &str| shows(&held, rid, Tz::UTC);
    assert!(shown(&id(10)) && shown(&id(11)) && shown("20270311T140000Z"));
    assert!(!shown(&id(9)) && !shown(&id(20)) && !shown("20270310T100000"));
    let extra = [series("RDATE;TZID=America/New_York:20270401T120000\r\n")];
    assert!(shows(&extra, "20270401T120000", Tz::UTC));
    let two = [series("RRULE:FREQ=MONTHLY\r\n")];
    assert!(shows(&two, "20270408T090000", Tz::UTC));
}

/// EDS skips a day of a series without a zone by a time in UTC, which is another one for the person.
#[test]
fn a_day_of_a_series_without_a_zone_is_gone_only_when_its_own_time_is_skipped() {
    let floating = series("").replace(";TZID=America/New_York", "");
    let skips = |value: &str| {
        let line = format!("EXDATE:{value}\r\nEND:VEVENT");
        [floating.replace("END:VEVENT", &line)]
    };
    let ny = chrono_tz::America::New_York;
    assert!(shows(&skips("20270310T090000Z"), &id(10), ny));
    assert!(!shows(&skips("20270310T090000"), &id(10), ny));
    assert!(!shows(&skips("20270310T140000Z"), &id(10), ny));
}

/// A change to an hour later: `wanted` with every time and place at the next hour.
fn later() -> Vec<String> {
    let hour = |t: &String| {
        t.replace("T100000", "T110000")
            .replace("T090000", "T100000")
            .replace("T160000", "T170000")
            .replace("T150000", "T160000")
            .replace("T130000Z", "T140000Z")
    };
    wanted().iter().map(hour).collect()
}

fn moves() -> Vec<Move> {
    [11, 12]
        .map(|d| (id(d), id(d).replace("T09", "T10")))
        .to_vec()
}

#[test]
fn every_state_on_the_way_is_known_and_nothing_else() {
    let (old, new) = (wanted(), later());
    let is_ours = |now: &[String]| ours(now, &old, &new, &moves(), false);
    let bridge = series(
        "EXDATE;TZID=America/New_York:20270309T090000\r\nSEQUENCE:4\r\n\
RDATE;TZID=America/New_York:20270311T100000\r\nRDATE;TZID=America/New_York:20270312T100000\r\n",
    );
    let removed = bridge.replace(
        "SEQUENCE:4",
        "SEQUENCE:5\r\nEXDATE;TZID=America/New_York:20270311T090000",
    );
    let c = |v: &[&String]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    for state in [
        c(&[&old[0], &old[1], &old[2]]),
        c(&[&bridge, &old[1], &old[2]]),
        c(&[&bridge, &old[1], &new[1], &old[2]]),
        c(&[&bridge, &old[1], &new[1], &old[2], &new[2]]),
        c(&[&removed, &new[1], &old[2], &new[2]]),
        c(&[&new[0], &new[1], &new[2]]),
    ] {
        assert!(is_ours(&state), "{state:#?}");
    }
    let phone = day(12, 15, "Phone 555-0100");
    let skipped = series(
        "EXDATE;TZID=America/New_York:20270309T090000\r\nEXDATE;TZID=America/New_York:20270315T090000\r\n",
    );
    let back = series("");
    let renamed = old[0].replace("Gym", "Swim");
    let extra = day(16, 15, "Gym");
    for (what, state) in [
        ("another title", c(&[&old[0], &old[1], &phone])),
        ("a skipped day", c(&[&skipped, &old[1], &old[2]])),
        ("a day not skipped", c(&[&back, &old[1], &old[2]])),
        ("another series title", c(&[&renamed, &old[1], &old[2]])),
        ("one more day", c(&[&old[0], &old[1], &old[2], &extra])),
        (
            "a day gone from both places",
            c(&[&bridge, &old[1], &new[1]]),
        ),
        ("nothing", Vec::new()),
    ] {
        assert!(!is_ours(&state), "{what}");
    }
}

/// A server that leaves a changed day out does nothing else; a person who deletes one leaves it skipped.
#[test]
fn a_day_left_out_is_ours_and_a_day_deleted_is_not() {
    let (old, new) = (wanted(), later());
    let is_ours = |now: &[String]| ours(now, &old, &new, &moves(), true);
    let left_out = |t: &[String]| vec![t[0].clone(), t[1].clone()];
    assert!(is_ours(&left_out(&old)) && is_ours(&left_out(&new)));
    let skips = "EXDATE;TZID=America/New_York:20270312T100000\r\nEND:VEVENT";
    let mut deleted = left_out(&new);
    deleted[0] = deleted[0].replace("END:VEVENT", skips);
    assert!(!is_ours(&deleted));
    let mut renamed = left_out(&new);
    renamed[1] = renamed[1].replace("Eleven", "Phone 555-0100");
    assert!(!is_ours(&renamed));
}

#[test]
fn a_text_is_the_same_however_a_server_writes_it() {
    let titled = |t: &str| vec![series("").replace("SUMMARY:Gym", t)];
    for (ours, theirs) in [
        ("SUMMARY:Cafe\u{301}", "SUMMARY:Caf\u{e9}"),
        ("SUMMARY:Bread & tea", "SUMMARY:Bread &amp\\; tea"),
        ("SUMMARY:Bread & tea", "SUMMARY:Bread &amp; tea"),
        ("SUMMARY:Bread & tea", "SUMMARY:Bread &amp\\;amp\\; tea"),
        ("SUMMARY:", "SUMMARY:(No title)"),
        ("SUMMARY:Tea ", "SUMMARY;LANGUAGE=en:Tea"),
        ("DESCRIPTION:One\\nTwo", "DESCRIPTION:One<br>Two"),
    ] {
        assert!(same_said(&titled(ours), &titled(theirs)), "{ours}");
        assert!(is_as_written(&titled(ours), &titled(theirs)), "{ours}");
    }
    for (ours, theirs) in [
        ("SUMMARY:Tea", "SUMMARY:Teas"),
        ("SUMMARY:Tea", "SUMMARY:(No title)"),
        ("SUMMARY:Tea\r\nLOCATION:Hall", "SUMMARY:Tea"),
    ] {
        assert!(!same_said(&titled(ours), &titled(theirs)), "{ours}");
        assert!(!is_as_written(&titled(ours), &titled(theirs)), "{ours}");
    }
    // A line that only one of them has tells them apart, unless a server may have added it.
    let plain = titled("SUMMARY:Gym");
    let more = titled("SUMMARY:Gym\r\nX-SERVER:1");
    assert!(!same_said(&plain, &more) && is_as_written(&plain, &more));
}

#[test]
fn the_version_is_read_and_set_in_the_event_itself() {
    let marked = |tag: &str| series(&format!("X-EVOLUTION-CALDAV-ETAG:{tag}\r\n"));
    assert_eq!(etag(&[marked("a1")]), Some("a1".to_string()));
    assert_eq!(etag(&wanted()), None);
    assert!(same_version(&[marked("a1")], &[marked("a1")]));
    assert!(!same_version(&[marked("a1")], &[marked("b2")]));
    assert!(!same_version(&wanted(), &wanted()));
    for text in [series(""), marked("a1")] {
        let set = with_etag(&text, "b2");
        assert_eq!(set.matches("CALDAV-ETAG").count(), 1);
        assert_eq!(etag(&[set]), Some("b2".to_string()));
    }
}

#[test]
fn a_zone_of_an_unknown_name_is_compared_by_the_clock() {
    let own = |t: &String| t.replace("America/New_York", "My Zone");
    let held: Vec<String> = wanted().iter().map(own).collect();
    assert!(same_days(&wanted(), &held, &[]));
    let moved: Vec<String> = held.iter().map(|t| t.replace("T15", "T17")).collect();
    assert!(!same_days(&wanted(), &moved, &[]));
}

#[test]
fn a_canceled_day_does_not_count_as_a_changed_one() {
    let canceled = |t: String| t.replace("SUMMARY", "STATUS:CANCELLED\r\nSUMMARY");
    let mut held = wanted();
    held.push(canceled(day(9, 9, "Gym")));
    assert!(as_many_days(&wanted(), &held));
    held[2] = canceled(held[2].clone());
    assert!(!as_many_days(&wanted(), &held));
}

#[test]
fn an_alarm_is_the_same_under_another_id_of_eds() {
    let with = |id: &str, trigger: &str| {
        let alarm = format!(
            "BEGIN:VALARM\r\nTRIGGER:{trigger}\r\nX-EVOLUTION-ALARM-UID:{id}\r\nEND:VALARM\r\n"
        );
        [series(&alarm)]
    };
    assert!(same_said(&with("1", "-PT15M"), &with("2", "-PT15M")));
    assert!(!same_said(&with("1", "-PT15M"), &with("1", "-PT30M")));
}

#[test]
fn a_day_left_out_is_told_from_one_that_is_skipped_or_otherwise() {
    let whole = [series(""), day(11, 15, "Eleven"), day(12, 15, "Twelve")];
    let left = |held: &[String]| left_out(&whole, held);
    assert_eq!(left(&whole), Some(Vec::new()));
    assert_eq!(left(&whole[..2]), Some(vec![whole[2].clone()]));
    assert_eq!(left(&whole[..1]), Some(whole[1..].to_vec()));
    let skipped = series("EXDATE;TZID=America/New_York:20270312T090000\r\n");
    assert_eq!(left(&[skipped, whole[1].clone()]), None);
    assert_eq!(
        left(&[whole[0].clone(), day(11, 16, "Eleven")]),
        None,
        "moved"
    );
    assert_eq!(
        left(&[whole[0].clone(), day(11, 15, "Phone")]),
        None,
        "renamed"
    );
    assert_eq!(left(&[]), None);
}
