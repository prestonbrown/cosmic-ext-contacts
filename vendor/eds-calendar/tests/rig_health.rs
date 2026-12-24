//! Account health against the private EDS and a fake Online Accounts (`tools/test-eds.sh test`).

mod common;

use std::time::{Duration, Instant};

use common::{Rig, draft, nd, serve, wait};
use eds_calendar::Config;
use eds_calendar::health::{self, Account, State, Watch};
use zbus::blocking::{Connection, connection};
use zbus::zvariant::OwnedObjectPath;

/// Waits for a report whose one account is in `want`.
fn reaches(watch: &Watch, want: impl Fn(&State) -> bool) -> Account {
    let end = Instant::now() + Duration::from_secs(20);
    let mut last = None;
    while Instant::now() < end {
        if let Ok(accounts) = watch.reports().try_recv() {
            if accounts.len() == 1 && want(&accounts[0].state) {
                return accounts[0].clone();
            }
            last = Some(accounts);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("not reached; the last report was {last:?}");
}

fn config(rig: &Rig) -> Config {
    Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    }
}

type Objects = std::collections::HashMap<
    OwnedObjectPath,
    std::collections::HashMap<
        String,
        std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
    >,
>;

/// The registry's object for each source, by UID.
fn source_objects(conn: &Connection) -> std::collections::HashMap<String, OwnedObjectPath> {
    let manager = zbus::blocking::Proxy::new(
        conn,
        "org.gnome.evolution.dataserver.Sources5",
        "/org/gnome/evolution/dataserver/SourceManager",
        "org.freedesktop.DBus.ObjectManager",
    )
    .unwrap();
    let objects: Objects = manager.call("GetManagedObjects", &()).unwrap();
    objects
        .into_iter()
        .filter_map(|(path, i)| {
            let uid = i.get("org.gnome.evolution.dataserver.Source")?.get("UID")?;
            Some((<&str>::try_from(uid).ok()?.to_string(), path))
        })
        .collect()
}

/// The registry's object for the source `uid`.
fn source_object(conn: &Connection, uid: &str) -> OwnedObjectPath {
    source_objects(conn)
        .remove(uid)
        .expect("the source is listed")
}

fn source_proxy<'a>(conn: &'a Connection, uid: &str) -> zbus::blocking::Proxy<'a> {
    zbus::blocking::Proxy::new(
        conn,
        "org.gnome.evolution.dataserver.Sources5",
        source_object(conn, uid),
        "org.gnome.evolution.dataserver.Source",
    )
    .unwrap()
}

/// The message of the request the registry still holds for `uid`.
fn held_request(conn: &Connection, uid: &str) -> String {
    let reply = source_proxy(conn, uid)
        .call_method("GetLastCredentialsRequiredArguments", &())
        .unwrap();
    let args: (String, String, String, String, String) = reply.body().deserialize().unwrap();
    args.4
}

/// Has the registry announce that `uid` could not sign in, as a failed fetch does.
fn announce(conn: &Connection, uid: &str, reason: &str, message: &str) {
    source_proxy(conn, uid)
        .call_method(
            "InvokeCredentialsRequired",
            &(reason, "", "", "org.example.Error", message),
        )
        .unwrap();
}

#[test]
fn signing_out_and_in_again_is_reported_while_watching() {
    let rig = Rig::with_account();
    let watch = health::watch(&config(&rig));
    let account = reaches(&watch, |s| *s == State::Fine);
    assert_eq!(account.uid, "rig-acct");
    assert_eq!(account.provider, "Google");

    rig.set_attention(true);
    reaches(&watch, |s| *s == State::NeedsSignIn);
    rig.set_attention(false);
    reaches(&watch, |s| *s == State::Fine);
}

#[test]
fn an_announced_failure_is_reported_with_its_words_until_forgotten() {
    let rig = Rig::with_account();
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Fine);
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    announce(
        &conn,
        "rig-chores",
        "error",
        "No credentials found in the keyring",
    );
    reaches(&watch, |s| *s == State::NeedsSignIn);
    watch.forget();
    reaches(&watch, |s| *s == State::Fine);
}

#[test]
fn without_online_accounts_the_accounts_are_still_reported() {
    let rig = Rig::start();
    let watch = health::watch(&config(&rig));
    // The seeded account holds no Online Accounts section here, so it has no provider.
    let account = reaches(&watch, |s| *s == State::Fine);
    assert_eq!(account.provider, "");
}

/// Fails when any report within `time` has an account in another state than `want`.
fn stays(watch: &Watch, time: Duration, want: &State) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        if let Ok(accounts) = watch.reports().try_recv() {
            assert!(accounts.iter().all(|a| a.state == *want), "{accounts:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Adds a CalDAV calendar "rig-remote" to the account. Nothing listens on port 1 of this computer.
fn write_refusing_calendar(rig: &Rig) {
    std::fs::write(
        rig.dir.join("config/evolution/sources/rig-remote.source"),
        "[Data Source]\nDisplayName=Remote\nParent=rig-acct\nEnabled=true\n\n[Calendar]\nBackendName=caldav\n\n\
         [Authentication]\nHost=127.0.0.1\nPort=1\nMethod=none\nUser=river\n\n[Security]\nMethod=none\n\n[WebDAV Backend]\nResourcePath=/cal/\n",
    )
    .unwrap();
}

#[test]
fn a_calendar_whose_server_refuses_the_connection_makes_the_account_unreachable() {
    let rig = Rig::start();
    write_refusing_calendar(&rig);
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Fine);
    let client = rig.client();
    let end = Instant::now() + Duration::from_secs(20);
    let remote = loop {
        if let Some(s) = client
            .sources()
            .unwrap()
            .into_iter()
            .find(|s| s.uid == "rig-remote")
        {
            break s;
        }
        assert!(Instant::now() < end, "the new source was not listed");
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = client.refresh(&remote);
    reaches(&watch, |s| *s == State::Unreachable);
}

/// Stands in for an open calendar: the property that names its source.
struct Backend;

#[zbus::interface(name = "org.gnome.evolution.dataserver.Calendar")]
impl Backend {
    #[zbus(property)]
    fn cache_dir(&self) -> String {
        "/nowhere/evolution/calendar/rig-work".into()
    }
}

#[test]
fn a_calendars_error_signal_counts_for_its_account() {
    let rig = Rig::start();
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Fine);
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .serve_at("/org/example/Calendar", Backend)
        .unwrap()
        .build()
        .unwrap();
    conn.emit_signal(
        None::<&str>,
        "/org/example/Calendar",
        "org.gnome.evolution.dataserver.Calendar",
        "Error",
        &"Server said 500",
    )
    .unwrap();
    reaches(&watch, |s| {
        *s == State::Error("Work: Server said 500".into())
    });
}

/// Opens the calendar and has it fetched. It stays open as long as the connection does.
fn hold_open(rig: &Rig, uid: &str) -> Connection {
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let (path, name): (String, String) = loop {
        let opened = conn.call_method(
            Some("org.gnome.evolution.dataserver.Calendar8"),
            "/org/gnome/evolution/dataserver/CalendarFactory",
            Some("org.gnome.evolution.dataserver.CalendarFactory"),
            "OpenCalendar",
            &uid,
        );
        match opened {
            Ok(m) => break m.body().deserialize().unwrap(),
            Err(e) => assert!(Instant::now() < end, "not opened: {e}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    for method in ["Open", "Refresh"] {
        conn.call_method(
            Some(name.as_str()),
            path.as_str(),
            Some("org.gnome.evolution.dataserver.Calendar"),
            method,
            &(),
        )
        .unwrap();
    }
    conn
}

#[test]
fn a_watcher_that_starts_late_agrees_with_one_that_was_there() {
    let rig = Rig::start();
    write_refusing_calendar(&rig);
    let early = health::watch(&config(&rig));
    reaches(&early, |s| *s == State::Fine);
    let _open = hold_open(&rig, "rig-remote");
    reaches(&early, |s| *s == State::Unreachable);
    let late = health::watch(&config(&rig));
    let first = late.reports().recv_blocking().unwrap();
    assert_eq!(first[0].state, State::Unreachable);
    stays(&late, Duration::from_secs(12), &State::Unreachable);
}

#[test]
fn online_accounts_going_away_does_not_end_a_sign_out() {
    let rig = Rig::with_account();
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Fine);
    rig.set_attention(true);
    reaches(&watch, |s| *s == State::NeedsSignIn);
    let pid = std::fs::read_to_string(rig.dir.join("pids/fake-goa")).unwrap();
    let killed = std::process::Command::new("kill")
        .arg(pid.trim())
        .status()
        .unwrap();
    assert!(killed.success());
    stays(&watch, Duration::from_secs(5), &State::NeedsSignIn);
}

/// Stands in for NetworkManager on the rig's own bus.
struct Network(u32);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Network {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0
    }
}

#[test]
fn the_network_coming_and_going_is_followed() {
    let rig = Rig::with_account();
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .serve_at("/org/freedesktop/NetworkManager", Network(20))
        .unwrap()
        .name("org.freedesktop.NetworkManager")
        .unwrap()
        .build()
        .unwrap();
    // SAFETY: the rig tests run one at a time, and no other thread of this one reads the environment now.
    unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &rig.bus) };
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Unreachable);
    let say = |state: u32| {
        conn.emit_signal(
            None::<&str>,
            "/org/freedesktop/NetworkManager",
            "org.freedesktop.NetworkManager",
            "StateChanged",
            &state,
        )
        .unwrap();
    };
    say(70);
    reaches(&watch, |s| *s == State::Fine);
    say(10);
    reaches(&watch, |s| *s == State::Unreachable);
    // Without NetworkManager nothing says there is no network.
    conn.release_name("org.freedesktop.NetworkManager").unwrap();
    reaches(&watch, |s| *s == State::Fine);
}

const NO_KEY: &str = "Failed to obtain an access token: No credentials found in the keyring";

#[test]
fn what_was_announced_before_a_sign_in_does_not_mark_a_new_watcher() {
    let rig = Rig::with_account();
    // A part of the account that is not connected, as an online collection is while nothing uses it.
    write_refusing_calendar(&rig);
    drop(hold_open(&rig, "rig-remote"));
    let end = Instant::now() + Duration::from_secs(20);
    while !rig
        .client()
        .sources()
        .unwrap()
        .iter()
        .any(|s| s.uid == "rig-remote" && s.status == "disconnected")
    {
        assert!(Instant::now() < end, "the new source is not disconnected");
        std::thread::sleep(Duration::from_millis(100));
    }
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    rig.set_attention(true);
    let early = health::watch(&config(&rig));
    reaches(&early, |s| *s == State::NeedsSignIn);
    // Really signed out, a watcher that starts now says so at once.
    let second = health::watch(&config(&rig));
    let first = second.reports().recv_blocking().unwrap();
    assert_eq!(first[0].state, State::NeedsSignIn, "{first:?}");
    drop(second);
    announce(&conn, "rig-remote", "error", NO_KEY);
    rig.set_attention(false);
    reaches(&early, |s| *s == State::Fine);
    // A request the registry still answers with, though nobody is signed out: the watcher that starts now
    // does not take it.
    drop(early);
    announce(&conn, "rig-remote", "error", NO_KEY);
    assert_eq!(held_request(&conn, "rig-remote"), NO_KEY);
    let late = health::watch(&config(&rig));
    let first = late.reports().recv_blocking().unwrap();
    assert_eq!(first[0].state, State::Fine, "{first:?}");
    stays(&late, Duration::from_secs(12), &State::Fine);
    // Said again while someone listens, it is true now.
    announce(&conn, "rig-remote", "error", NO_KEY);
    reaches(&late, |s| *s == State::NeedsSignIn);
}

/// Puts an address book "rig-book" in the account.
fn write_address_book(rig: &Rig) {
    std::fs::write(
        rig.dir.join("config/evolution/sources/rig-book.source"),
        "[Data Source]\nDisplayName=People\nParent=rig-acct\nEnabled=true\n\n[Address Book]\nBackendName=local\n",
    )
    .unwrap();
}

/// Sets the connection status the registry holds for `uid`, once the source is listed.
fn set_status(rig: &Rig, conn: &Connection, uid: &str, status: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let set = source_objects(conn).contains_key(uid)
            && source_proxy(conn, uid)
                .set_property("ConnectionStatus", status)
                .is_ok();
        if set {
            return;
        }
        assert!(Instant::now() < end, "{uid} of {:?} not set", rig.dir);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// What a watcher that starts now says first.
fn first_state(rig: &Rig) -> State {
    let watch = health::watch(&config(rig));
    watch.reports().recv_blocking().unwrap()[0].state.clone()
}

#[test]
fn a_refused_address_book_does_not_mark_an_account_whose_calendar_is_connected() {
    let rig = Rig::with_account();
    write_address_book(&rig);
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    set_status(&rig, &conn, "rig-book", "awaiting-credentials");
    announce(&conn, "rig-book", "rejected", "Unauthorized");
    // Nothing else is connected, so the request is all there is to go by.
    assert_eq!(first_state(&rig), State::NeedsSignIn);
    set_status(&rig, &conn, "rig-work", "connected");
    assert_eq!(first_state(&rig), State::Fine);
    rig.set_attention(true);
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::NeedsSignIn);
}

#[test]
fn a_refusal_online_accounts_never_saw_ends_when_another_part_connects() {
    let rig = Rig::with_account();
    write_address_book(&rig);
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    set_status(&rig, &conn, "rig-book", "awaiting-credentials");
    let watch = health::watch(&config(&rig));
    reaches(&watch, |s| *s == State::Fine);
    announce(&conn, "rig-book", "rejected", "Unauthorized");
    reaches(&watch, |s| *s == State::NeedsSignIn);
    set_status(&rig, &conn, "rig-work", "connected");
    reaches(&watch, |s| *s == State::Fine);
}

#[test]
fn a_remote_list_added_by_itself_says_when_its_password_is_refused() {
    let rig = Rig::start();
    std::fs::write(
        rig.dir.join("config/evolution/sources/rig-own.source"),
        "[Data Source]\nDisplayName=Team\nParent=caldav-stub\nEnabled=true\n\n[Task List]\nBackendName=caldav\n\n\
         [Authentication]\nHost=127.0.0.1\nPort=1\nMethod=plain/password\nUser=river\n",
    )
    .unwrap();
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    set_status(&rig, &conn, "rig-own", "awaiting-credentials");
    announce(&conn, "rig-own", "rejected", "Unauthorized");
    let watch = health::watch(&config(&rig));
    let end = Instant::now() + Duration::from_secs(20);
    let mut all = Vec::new();
    while !all
        .iter()
        .any(|a: &Account| a.uid == "rig-own" && a.state == State::NeedsSignIn)
    {
        if let Ok(new) = watch.reports().try_recv() {
            all = new;
        }
        assert!(Instant::now() < end, "{all:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let listed = rig.client().sources().unwrap();
    let own = listed.iter().find(|s| s.uid == "rig-own").unwrap();
    assert_eq!(
        (own.account_uid.as_str(), own.account.as_str()),
        ("rig-own", "")
    );
}

/// Adds an event to a calendar whose server refuses it with `status`, and waits until EDS asks for a password. The
/// account's state is then for `follow` to check. EDS itself waits 60 s.
fn refused_change(status: &str, follow: impl FnOnce(&Watch)) {
    let rig = Rig::start();
    let (server, client, remote) = serve(&rig);
    // The first fetch connects the calendar.
    wait("connection", || {
        let _ = client.refresh(&remote);
        let all = client.sources().unwrap();
        let s = all.iter().find(|s| s.uid == remote.uid)?;
        (s.status == "connected").then_some(())
    });
    std::fs::write(server.dir.join("refuse"), status).unwrap();
    let watch = health::watch(&config(&rig));
    server_reaches(&watch, |s| *s == State::Fine);
    let saving = std::thread::spawn(move || {
        let d = draft("Lunch", nd(2027, 3, 12, 12, 0), nd(2027, 3, 12, 13, 0));
        let _ = client.create_event(&remote, &d);
    });
    let conn = connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    wait("request for a password", || {
        held_request(&conn, "rig-dav")
            .contains(status)
            .then_some(())
    });
    follow(&watch);
    drop(rig);
    let _ = saving.join();
}

/// Waits for a report in which the account of the CalDAV server is in `want`.
fn server_reaches(watch: &Watch, want: impl Fn(&State) -> bool) {
    wait("such a report", || {
        let all = watch.reports().try_recv().ok()?;
        all.iter()
            .any(|a| a.uid == "rig-dav" && want(&a.state))
            .then_some(())
    });
}

#[test]
fn a_change_a_server_without_a_password_forbids_is_no_sign_out() {
    refused_change("403", |watch| {
        stays(watch, Duration::from_secs(25), &State::Fine)
    });
}

#[test]
fn a_change_a_server_wants_a_password_for_is_a_sign_out() {
    refused_change("401", |watch| {
        server_reaches(watch, |s| *s == State::NeedsSignIn)
    });
}
