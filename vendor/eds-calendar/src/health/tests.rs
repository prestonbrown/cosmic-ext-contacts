use super::*;

fn raw(uid: &str, data: &str, status: &str) -> RawSource {
    RawSource {
        uid: uid.into(),
        data: data.into(),
        status: status.into(),
    }
}

/// An Online Accounts account `acct` with a calendar `work` and a task list `tasks`, beside a local calendar.
fn sources(work_status: &str) -> Vec<RawSource> {
    vec![
        raw(
            "acct",
            "[Data Source]\nDisplayName=river@example.test\n[Collection]\nBackendName=google\n[GNOME Online Accounts]\nAccountId=g1\n",
            "",
        ),
        raw(
            "work",
            "[Data Source]\nDisplayName=Work\nParent=acct\n[Calendar]\nBackendName=caldav\n",
            work_status,
        ),
        raw(
            "tasks",
            "[Data Source]\nDisplayName=Chores\nParent=acct\n[Task List]\nBackendName=gtasks\n",
            "disconnected",
        ),
        raw(
            "local",
            "[Data Source]\nDisplayName=Personal\nParent=local-stub\n[Calendar]\nBackendName=local\n",
            "",
        ),
        raw(
            "local-stub",
            "[Data Source]\nDisplayName=On This Computer\n",
            "",
        ),
    ]
}

fn goa(attention: bool) -> Vec<Goa> {
    vec![Goa {
        id: "g1".into(),
        provider: "Google".into(),
        attention,
    }]
}

/// The start of a test's clock; `at(n)` is n seconds later.
struct Clock(Instant);

impl Clock {
    fn at(&self, seconds: u64) -> Instant {
        self.0 + Duration::from_secs(seconds)
    }
}

fn book() -> (Book, Clock) {
    let clock = Clock(Instant::now());
    let mut b = Book::default();
    b.set_sources(sources("disconnected"), clock.at(0));
    b.set_goa(goa(false));
    (b, clock)
}

/// The same sources in an account with its own password, which Online Accounts does not hold.
fn password_book(work_status: &str) -> (Book, Clock) {
    let clock = Clock(Instant::now());
    let mut all = sources(work_status);
    all[0].data = all[0]
        .data
        .replace("[GNOME Online Accounts]\nAccountId=g1\n", "");
    let mut b = Book::default();
    b.set_sources(all, clock.at(0));
    (b, clock)
}

fn state(b: &Book, now: Instant) -> State {
    b.accounts(now)[0].state.clone()
}

const NO_KEY: &str =
    "Failed to obtain an access token for \"river\": No credentials found in the keyring";
const REFUSED: &str = "org.gtk.GDBus.UnmappedGError.Quark._g_2dio_2derror_2dquark.Code39";
const OTHER: &str = "org.example.Error";
/// EDS's own "authentication required", which it makes of a 401 or 403 once the source was connected.
const ASKS: &str = "org.gtk.GDBus.UnmappedGError.Quark._e_2dclient_2derror_2dquark.Code5";
/// A 403 while the source was connecting.
const FORBIDDEN: &str =
    "org.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark.Code403";

#[test]
fn only_accounts_are_listed_and_a_disconnected_source_is_not_a_fault() {
    let (b, t) = book();
    let all = b.accounts(t.at(0));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].uid, "acct");
    assert_eq!(all[0].name, "river@example.test");
    assert_eq!(all[0].provider, "Google");
    assert_eq!(all[0].state, State::Fine);
}

#[test]
fn attention_needed_means_signed_out_until_it_clears() {
    let (mut b, t) = book();
    b.error("work", NO_KEY, t.at(1));
    b.set_goa(goa(true));
    assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
    // Signing in again drops what was announced while signed out.
    b.set_goa(goa(false));
    assert_eq!(state(&b, t.at(2)), State::Fine);
}

#[test]
fn signing_in_drops_what_every_source_of_the_account_said_before() {
    let (mut b, t) = book();
    b.set_status("work", "awaiting-credentials", t.at(1));
    b.credentials_required("work", "rejected", OTHER, "Unauthorized", t.at(1));
    b.credentials_required("acct", "error", OTHER, NO_KEY, t.at(1));
    b.error("tasks", "Server said 500", t.at(1));
    b.set_goa(goa(true));
    b.set_goa(goa(false));
    // Only some sources reconnect.
    b.set_status("work", "connected", t.at(11));
    assert_eq!(state(&b, t.at(11)), State::Fine);
    assert_eq!(state(&b, t.at(10_000)), State::Fine);
    // What is still wrong is said again, and counts.
    b.credentials_required("acct", "error", OTHER, NO_KEY, t.at(10_001));
    assert_eq!(state(&b, t.at(10_001)), State::NeedsSignIn);
}

#[test]
fn a_missing_token_is_a_sign_in_problem_until_a_part_of_the_account_connects() {
    let (mut b, t) = book();
    b.credentials_required("acct", "error", OTHER, NO_KEY, t.at(1));
    assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
    b.set_status("work", "connecting", t.at(2));
    b.set_status("work", "connected", t.at(3));
    assert_eq!(state(&b, t.at(3)), State::Fine);
}

#[test]
fn an_old_request_of_an_online_account_that_stopped_trying_is_not_replayed() {
    let (mut b, t) = book();
    assert!(!b.replays("work"));
    b.set_status("work", "awaiting-credentials", t.at(1));
    assert!(b.replays("work"));
    b.set_status("work", "connected", t.at(2));
    assert!(!b.replays("work"));
    // An account with a password of its own has nobody else to say what is wrong.
    let (b, _) = password_book("disconnected");
    assert!(b.replays("work"));
}

#[test]
fn an_error_names_the_part_that_fails_when_the_rest_does_not() {
    let (mut b, t) = book();
    b.error("work", "Server said 500", t.at(1));
    assert_eq!(
        state(&b, t.at(1)),
        State::Error("Work: Server said 500".into())
    );
    b.error("tasks", "Server said 500", t.at(2));
    assert_eq!(state(&b, t.at(2)), State::Error("Server said 500".into()));
}

#[test]
fn an_error_of_a_calendar_or_a_refresh_is_kept_with_its_words() {
    let (mut b, t) = book();
    b.error("work", "Server said 500", t.at(1));
    assert_eq!(
        state(&b, t.at(1)),
        State::Error("Work: Server said 500".into())
    );
    let (mut b, t) = book();
    b.credentials_required("tasks", "error", OTHER, "No space left", t.at(1));
    assert_eq!(
        state(&b, t.at(1)),
        State::Error("Chores: No space left".into())
    );
}

#[test]
fn a_rejected_password_needs_a_sign_in_and_a_later_error_does_not_hide_it() {
    let (mut b, t) = book();
    b.credentials_required("work", "rejected", "", "", t.at(1));
    b.error("work", "Authentication failed", t.at(1));
    assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
    // The next attempt has begun, and says nothing yet.
    b.set_status("work", "connecting", t.at(2));
    assert_eq!(state(&b, t.at(2)), State::NeedsSignIn);
}

#[test]
fn a_password_that_is_asked_for_counts_once_the_wait_has_lasted() {
    let (b, t) = password_book("awaiting-credentials");
    assert_eq!(b.accounts(t.at(0))[0].provider, "");
    assert_eq!(state(&b, t.at(9)), State::Fine);
    assert_eq!(state(&b, t.at(10)), State::NeedsSignIn);

    // EDS found the password itself.
    let (mut b, t) = password_book("disconnected");
    b.set_status("work", "awaiting-credentials", t.at(1));
    b.set_status("work", "connecting", t.at(3));
    b.set_status("work", "connected", t.at(4));
    assert_eq!(state(&b, t.at(60)), State::Fine);
}

#[test]
fn a_change_the_server_forbids_is_not_a_missing_password() {
    let (mut b, t) = password_book("connected");
    b.set_status("work", "awaiting-credentials", t.at(1));
    let put = "Failed to put data: HTTP error code 403 (Forbidden)";
    b.credentials_required("work", "required", ASKS, put, t.at(1));
    assert_eq!(state(&b, t.at(60)), State::Fine);
    // The same source loses its password while it still waits.
    let gone = "Failed to put data: HTTP error code 401 (Unauthorized)";
    b.credentials_required("work", "required", ASKS, gone, t.at(61));
    assert_eq!(state(&b, t.at(70)), State::Fine);
    assert_eq!(state(&b, t.at(71)), State::NeedsSignIn);
}

#[test]
fn a_forbidden_change_does_not_hide_a_refused_password() {
    let (mut b, t) = password_book("awaiting-credentials");
    b.credentials_required("work", "rejected", OTHER, "Unauthorized", t.at(1));
    let put = "Failed to put data: HTTP error code 403 (Forbidden)";
    b.credentials_required("work", "required", ASKS, put, t.at(2));
    assert_eq!(state(&b, t.at(2)), State::NeedsSignIn);
}

#[test]
fn a_server_that_forbids_connecting_without_a_password_needs_a_sign_in() {
    let (mut b, t) = password_book("awaiting-credentials");
    let list = "Failed to get properties: HTTP error code 403 (Forbidden)";
    b.credentials_required("work", "required", FORBIDDEN, list, t.at(1));
    assert_eq!(state(&b, t.at(10)), State::NeedsSignIn);
}

#[test]
fn waiting_for_online_accounts_to_give_a_token_is_not_a_sign_out() {
    let (mut b, t) = book();
    b.set_status("work", "awaiting-credentials", t.at(1));
    assert_eq!(state(&b, t.at(300)), State::Fine);
}

#[test]
fn a_failed_token_request_is_an_error_though_the_source_still_waits() {
    let (mut b, t) = book();
    b.set_status("work", "awaiting-credentials", t.at(1));
    b.credentials_required("work", "error", OTHER, "Server said 503", t.at(2));
    assert_eq!(
        state(&b, t.at(2)),
        State::Error("Work: Server said 503".into())
    );
    assert_eq!(
        state(&b, t.at(300)),
        State::Error("Work: Server said 503".into())
    );
}

#[test]
fn a_server_that_is_not_reached_is_not_an_error() {
    let (mut b, t) = book();
    b.error("work", "Could not resolve host: example.test", t.at(1));
    assert_eq!(state(&b, t.at(1)), State::Unreachable);
    b.error("tasks", "Server said 500", t.at(1));
    assert_eq!(
        state(&b, t.at(1)),
        State::Error("Chores: Server said 500".into())
    );
}

#[test]
fn without_a_network_accounts_are_unreachable_but_a_known_sign_out_still_shows() {
    let (mut b, t) = book();
    b.set_online(false, t.at(1));
    assert_eq!(state(&b, t.at(1)), State::Unreachable);
    b.error("work", "Server said 500", t.at(1));
    assert_eq!(state(&b, t.at(1)), State::Unreachable);
    b.set_goa(goa(true));
    assert_eq!(state(&b, t.at(2)), State::NeedsSignIn);
    b.set_goa(goa(false));
    // What failed while offline is gone once the network is back.
    b.error("work", "Server said 500", t.at(3));
    b.set_online(true, t.at(4));
    assert_eq!(state(&b, t.at(4)), State::Fine);
}

#[test]
fn connecting_drops_the_error_and_staying_connected_keeps_it() {
    let (mut b, t) = book();
    b.error("work", "Server said 500", t.at(1));
    b.set_sources(sources("connected"), t.at(2));
    assert_eq!(state(&b, t.at(2)), State::Fine);
    b.error("work", "Server said 500", t.at(3));
    b.set_sources(sources("connected"), t.at(4));
    assert_eq!(
        state(&b, t.at(4)),
        State::Error("Work: Server said 500".into())
    );
    b.forget(t.at(5));
    assert_eq!(state(&b, t.at(5)), State::Fine);
}

#[test]
fn an_error_that_is_not_announced_again_passes_after_two_fetches() {
    // Fetched each hour unless the source says otherwise: 2 x 60 + 5 minutes, and 2 x 15 + 5.
    for (every, minutes) in [("", 125), ("[Refresh]\nIntervalMinutes=15\n", 35)] {
        let (_, t) = book();
        let mut all = sources("connected");
        all[1].data.push_str(every);
        let mut b = Book::default();
        b.set_sources(all, t.at(0));
        b.error("work", "Operation timed out", t.at(0));
        b.expire(t.at(minutes * 60 - 1));
        assert_eq!(state(&b, t.at(minutes * 60 - 1)), State::Unreachable);
        b.expire(t.at(minutes * 60));
        assert_eq!(state(&b, t.at(minutes * 60)), State::Fine);
    }
    // A sign-out does not pass by itself.
    let (mut b, t) = book();
    b.credentials_required("work", "rejected", "", "", t.at(0));
    b.expire(t.at(1_000_000));
    assert_eq!(state(&b, t.at(1_000_000)), State::NeedsSignIn);
}

#[test]
fn a_disabled_account_is_left_out() {
    let mut all = sources("");
    all[0].data = all[0]
        .data
        .replace("[Collection]", "Enabled=false\n[Collection]");
    let t = Instant::now();
    let mut b = Book::default();
    b.set_sources(all, t);
    assert_eq!(b.accounts(t), []);
}

#[test]
fn a_refused_connection_that_eds_calls_rejected_is_not_a_sign_out_in_any_language() {
    for (name, message) in [
        (OTHER, "Could not connect to 127.0.0.1: Connection refused"),
        (REFUSED, "Verbindungsaufbau abgelehnt"),
    ] {
        let (mut b, t) = password_book("awaiting-credentials");
        b.credentials_required("work", "rejected", name, message, t.at(1));
        assert_eq!(state(&b, t.at(1)), State::Unreachable);
        // Trying again, or the network coming back, does not turn it into one.
        b.forget(t.at(20));
        assert_eq!(state(&b, t.at(20)), State::Fine);
        assert_eq!(state(&b, t.at(90)), State::Unreachable);
        b.set_online(false, t.at(100));
        b.set_online(true, t.at(110));
        assert_eq!(state(&b, t.at(200)), State::Unreachable);
    }
}

#[test]
fn a_refresh_token_eds_reports_as_a_refused_connection_is_a_sign_out() {
    let (_, t) = password_book("");
    let mut all = sources("awaiting-credentials");
    all[0].data = all[0]
        .data
        .replace("[GNOME Online Accounts]\nAccountId=g1\n", "");
    all[1].data.push_str("[Authentication]\nMethod=Google\n");
    let mut b = Book::default();
    b.set_sources(all, t.at(0));
    let message = "Failed to refresh access token. Sign to the server again, please.";
    b.credentials_required("work", "rejected", REFUSED, message, t.at(1));
    assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
}

#[test]
fn two_accounts_of_one_provider_are_told_apart() {
    let account = |uid: &str, name: &str, provider: &str| Account {
        uid: uid.into(),
        name: name.into(),
        provider: provider.into(),
        state: State::Fine,
    };
    let all = [
        account("a", "river@example.test", "Google"),
        account("b", "work@example.test", "Google"),
        account("c", "river", "Nextcloud"),
        account("d", "Old server", ""),
    ];
    let labels: Vec<String> = all.iter().map(|a| label(a, &all)).collect();
    assert_eq!(
        labels,
        [
            "Google (river@example.test)",
            "Google (work@example.test)",
            "Nextcloud",
            "Old server"
        ]
    );
}

#[test]
fn a_source_that_waits_after_a_failure_keeps_it_however_long_it_takes() {
    let (mut b, t) = password_book("awaiting-credentials");
    b.credentials_required("work", "rejected", REFUSED, "Refused", t.at(1));
    b.expire(t.at(1_000_000));
    assert_eq!(state(&b, t.at(1_000_000)), State::Unreachable);
}

#[test]
fn a_request_for_a_password_replaces_an_older_error_and_outranks_a_later_one() {
    let (mut b, t) = password_book("disconnected");
    b.error("work", "Server said 500", t.at(1));
    b.set_status("work", "awaiting-credentials", t.at(2));
    b.credentials_required("work", "required", OTHER, "Password not found", t.at(2));
    b.error("work", "Authentication required", t.at(3));
    assert_eq!(state(&b, t.at(12)), State::NeedsSignIn);
}

/// Who the account is, for the rows of [`what_was_said_before_counts_by_this_table`].
#[derive(Debug, Clone, Copy)]
enum Who {
    /// Held by Online Accounts, which says whether it needs attention.
    Online(bool),
    OwnPassword,
}

/// One row: the account, how the refused part and another part stand, and the verdict for a watcher that
/// starts now and reads "rejected" from before.
type Row = (Who, &'static str, &'static str, State);

#[test]
fn what_was_said_before_counts_by_this_table() {
    use State::{Fine, NeedsSignIn};
    use Who::{Online, OwnPassword};
    let rows: &[Row] = &[
        (Online(false), "disconnected", "connected", Fine),
        (Online(false), "disconnected", "disconnected", Fine),
        (Online(false), "awaiting-credentials", "connected", Fine),
        (
            Online(false),
            "awaiting-credentials",
            "disconnected",
            NeedsSignIn,
        ),
        (Online(true), "disconnected", "connected", NeedsSignIn),
        (
            Online(true),
            "awaiting-credentials",
            "connected",
            NeedsSignIn,
        ),
        (OwnPassword, "disconnected", "disconnected", NeedsSignIn),
        (
            OwnPassword,
            "awaiting-credentials",
            "connected",
            NeedsSignIn,
        ),
        (OwnPassword, "connected", "connected", Fine),
    ];
    for (who, refused, other, verdict) in rows {
        let clock = Clock(Instant::now());
        let mut all = sources(refused);
        all[2].status = other.to_string();
        if let Who::OwnPassword = who {
            all[0].data = all[0]
                .data
                .replace("[GNOME Online Accounts]\nAccountId=g1\n", "");
        }
        let mut b = Book::default();
        b.set_sources(all, clock.at(0));
        b.replayed("work", "rejected", OTHER, "Unauthorized", clock.at(0));
        if let Who::Online(attention) = who {
            b.set_goa(goa(*attention));
        }
        assert_eq!(
            state(&b, clock.at(60)),
            *verdict,
            "{who:?} {refused} {other}"
        );
    }
}

#[test]
fn a_part_that_connects_later_ends_what_was_said_before_and_not_what_is_said_after() {
    let (mut b, t) = book();
    b.set_status("work", "awaiting-credentials", t.at(1));
    b.replayed("work", "rejected", OTHER, "Unauthorized", t.at(1));
    assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
    b.set_status("tasks", "connected", t.at(5));
    assert_eq!(state(&b, t.at(5)), State::Fine);
    b.set_status("tasks", "disconnected", t.at(6));
    assert_eq!(state(&b, t.at(6)), State::Fine);
    b.credentials_required("work", "rejected", OTHER, "Unauthorized", t.at(7));
    assert_eq!(state(&b, t.at(7)), State::NeedsSignIn);
}

#[test]
fn a_refusal_ends_when_another_part_of_an_online_account_connects() {
    for said in [("rejected", "Unauthorized"), ("error", NO_KEY)] {
        let (mut b, t) = book();
        b.credentials_required("tasks", said.0, OTHER, said.1, t.at(1));
        assert_eq!(state(&b, t.at(1)), State::NeedsSignIn);
        b.set_status("work", "connecting", t.at(2));
        b.set_status("work", "connected", t.at(3));
        assert_eq!(state(&b, t.at(3)), State::Fine);
        // Said after that, it is true now.
        b.credentials_required("tasks", said.0, OTHER, said.1, t.at(4));
        assert_eq!(state(&b, t.at(4)), State::NeedsSignIn);
    }
    // With a password of its own, one part tells nothing about another's.
    let (mut b, t) = password_book("disconnected");
    b.credentials_required("tasks", "rejected", OTHER, "Unauthorized", t.at(1));
    b.set_status("work", "connected", t.at(2));
    assert_eq!(state(&b, t.at(2)), State::NeedsSignIn);
}

#[test]
fn a_remote_list_added_by_itself_is_an_account_and_a_local_one_is_not() {
    let own = |status: &str| {
        raw(
            "own",
            "[Data Source]\nDisplayName=Team\nParent=caldav-stub\n[Task List]\nBackendName=caldav\n[Authentication]\nHost=dav.example.test\n",
            status,
        )
    };
    let local = raw(
        "mine",
        "[Data Source]\nDisplayName=Mine\nParent=local-stub\n[Task List]\nBackendName=local\n",
        "",
    );
    let clock = Clock(Instant::now());
    let mut b = Book::default();
    b.set_sources(vec![own("awaiting-credentials"), local], clock.at(0));
    let all = b.accounts(clock.at(30));
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].uid.as_str(), all[0].name.as_str()), ("own", "Team"));
    assert_eq!(all[0].provider, "");
    assert_eq!(all[0].state, State::NeedsSignIn);
    b.set_status("own", "connected", clock.at(31));
    assert_eq!(b.accounts(clock.at(31))[0].state, State::Fine);
}

#[test]
fn parts_that_fail_differently_are_not_quoted_under_each_others_names() {
    let (mut b, t) = book();
    b.error("work", "Server said 500", t.at(1));
    b.error("tasks", "Server said 403", t.at(1));
    let State::Error(said) = state(&b, t.at(1)) else {
        panic!("no error");
    };
    // The sources are read in the order the registry lists them.
    assert_eq!(said, "Work: Server said 500");
}
