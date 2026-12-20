struct Rig {
    dir: PathBuf,
    open_port: u16,
    /// Set when started with `--proxy`: the port the "dav" book connects to.
    #[allow(dead_code)]
    proxy_port: Option<u16>,
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/test-eds.sh")
}

impl Rig {
    fn start(args: &[&str]) -> Rig {
        let out = Command::new(script())
            .arg("start")
            .args(args)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .output()
            .expect("tools/test-eds.sh runs");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "the rig did not start:\n{stderr}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let dir = PathBuf::from(
            stdout
                .lines()
                .last()
                .expect("the rig prints its folder")
                .trim(),
        );
        let ports = std::fs::read_to_string(dir.join("ports.env")).unwrap();
        let port = |k: &str| -> u16 {
            ports
                .lines()
                .find_map(|l| l.strip_prefix(k))
                .and_then(|v| v.strip_prefix('='))
                .unwrap()
                .parse()
                .unwrap()
        };
        Rig {
            open_port: port("RIG_RADICALE_OPEN_PORT"),
            proxy_port: ports
                .contains("RIG_PROXY_PORT=")
                .then(|| port("RIG_PROXY_PORT")),
            dir,
        }
    }

    /// Stops the test before any call, read or write, unless EDS is the rig's own: a scratch folder with
    /// the marker, a bus inside it, and no sign of the live session.
    fn assert_private(&self) {
        let name = self.dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("contacts-rig-"), "not a rig folder: {name}");
        assert!(self.dir.join(".contacts-rig-scratch").is_file(), "no scratch marker");
        let bus = self.bus();
        assert!(bus.starts_with(&format!("unix:path={}/", self.dir.display())), "{bus}");
        assert!(!bus.contains("/run/user/"), "the bus looks like the live one: {bus}");
        assert_ne!(Some(bus), std::env::var("DBUS_SESSION_BUS_ADDRESS").ok());
        assert!(self.dir.join("home").is_dir() && self.dir.join("config").is_dir());
    }

    fn bus(&self) -> String {
        format!("unix:path={}/run/bus", self.dir.display())
    }

    fn ctl(&self, args: &[&str]) -> String {
        let out = Command::new(script())
            .arg("ctl")
            .arg(&self.dir)
            .args(args)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "ctl {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn sources_dir(&self) -> PathBuf {
        self.dir.join("config/evolution/sources")
    }

    fn photo_roots(&self) -> PhotoRoots {
        PhotoRoots::from_dirs(
            Some(self.dir.join("data")),
            Some(self.dir.join("cache")),
            Some(self.dir.join("home")),
        )
    }

    fn config(&self, logs: &Logs) -> Config {
        Config {
            bus_address: Some(self.bus()),
            log: logs.sink(),
            call_timeout: Duration::from_secs(20),
            open_timeout: Duration::from_secs(20),
            retry_min: Duration::from_millis(300),
            retry_max: Duration::from_secs(2),
            ..Config::default()
        }
    }

    /// An HTTP request to the open Radicale server. Returns the status code.
    fn dav(&self, method: &str, path: &str, body: &str) -> u16 {
        let mut s = TcpStream::connect(("127.0.0.1", self.open_port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/vcard\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        reply.split(' ').nth(1).unwrap().parse().unwrap()
    }

    fn dump(&self, book: &str) -> String {
        let out = Command::new(script())
            .arg("ctl")
            .arg(&self.dir)
            .args(["exec", "python3", "-I"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/rig-cards.py"))
            .args(["dump", book])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "dump {book}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Every card file and collection property on the open server, by name, with its bytes.
    fn server_files(&self) -> BTreeMap<String, Vec<u8>> {
        let root = self.dir.join("radicale-open/data/collection-root");
        let mut out = BTreeMap::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                if p.is_dir() {
                    if name != ".Radicale.cache" {
                        stack.push(p);
                    }
                } else if name.ends_with(".vcf") || name == ".Radicale.props" {
                    out.insert(
                        p.strip_prefix(&root).unwrap().display().to_string(),
                        std::fs::read(&p).unwrap(),
                    );
                }
            }
        }
        out
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = Command::new(script())
            .arg("stop")
            .arg(&self.dir)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output();
    }
}

fn doc_portal_mounted() -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .unwrap()
        .lines()
        .any(|l| l.contains(" /run/user/1000/doc "))
}

// --------------------------------------------------------------------------------------- logging

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<String>>>);

impl Logs {
    fn sink(&self) -> eds::LogSink {
        let v = self.0.clone();
        Arc::new(move |l| v.lock().unwrap().push(l.to_string()))
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Logs hold counts, timings and error codes: nothing of the rig's made-up data may appear.
    fn assert_clean(&self) {
        let lines = self.lines();
        assert!(!lines.is_empty(), "no log lines at all");
        for line in &lines {
            for secret in [
                "rig-",
                "Rig account",
                "Locked account",
                "Writable",
                "Read only",
                "Locked",
                "Ashgrove",
                "Alder",
                "example.test",
                "Pixel",
                "ldap",
                "system-address-book",
                "127.0.0.1",
                "contacts-rig",
            ] {
                assert!(!line.contains(secret), "log line leaks {secret:?}: {line}");
            }
            let b = line.as_bytes();
            assert!(
                b.len() > 13
                    && b[2] == b':'
                    && b[5] == b':'
                    && b[8] == b'.'
                    && &line[12..18] == " eds: ",
                "{line}"
            );
        }
    }
}

// ----------------------------------------------------------------------------------------- model

/// What a caller would hold after applying the events, checking the order guarantees as it goes.
#[derive(Default)]
struct Model {
    books: BTreeMap<String, Book>,
    cards: HashMap<String, BTreeMap<String, String>>,
    first_loads: HashMap<String, usize>,
    unavailable: Vec<Unavailable>,
    available: usize,
    events: usize,
    batches: usize,
    biggest_batch: usize,
}

fn uid_of(card: &str) -> String {
    eds::card_uid(card).expect("every card has a UID")
}

fn fn_of(card: &str) -> String {
    card.lines()
        .find_map(|l| l.strip_prefix("FN:"))
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

impl Model {
    fn apply(&mut self, ev: Event) {
        self.events += 1;
        match ev {
            Event::Available => self.available += 1,
            Event::Unavailable(u) => self.unavailable.push(u),
            Event::BookFound(b) => {
                assert!(self.available > 0, "a book before Available");
                assert!(!self.books.contains_key(&b.uid), "book found twice");
                self.cards.insert(b.uid.clone(), BTreeMap::new());
                self.books.insert(b.uid.clone(), b);
            }
            Event::BookChanged(b) => {
                let old = self.books.insert(b.uid.clone(), b.clone());
                assert!(old.is_some(), "changed before found");
                assert_ne!(old.unwrap(), b, "a change event that changes nothing");
            }
            Event::BookGone { uid } => {
                assert!(self.books.remove(&uid).is_some(), "gone before found");
                self.cards.remove(&uid);
                self.first_loads.remove(&uid);
            }
            Event::Cards(batch) => {
                let cards = self
                    .cards
                    .get_mut(&batch.book)
                    .expect("cards before the book was found");
                self.batches += 1;
                self.biggest_batch = self
                    .biggest_batch
                    .max(batch.added.len() + batch.changed.len() + batch.removed.len());
                for c in batch.added {
                    let uid = uid_of(&c);
                    assert!(
                        cards.insert(uid.clone(), c).is_none(),
                        "card {uid} added twice"
                    );
                }
                for c in batch.changed {
                    let uid = uid_of(&c);
                    assert!(
                        cards.insert(uid.clone(), c).is_some(),
                        "card {uid} changed but never added"
                    );
                }
                for uid in batch.removed {
                    assert!(
                        cards.remove(&uid).is_some(),
                        "card {uid} removed but never added"
                    );
                }
            }
            Event::FirstLoadFinished { book } => {
                assert!(
                    self.books.contains_key(&book),
                    "first load of an unknown book"
                );
                *self.first_loads.entry(book).or_default() += 1;
            }
        }
    }

    fn count(&self, book: &str) -> usize {
        self.cards.get(book).map_or(0, |c| c.len())
    }

    fn summary(&self) -> String {
        let books: Vec<String> = self
            .books
            .values()
            .map(|b| {
                format!(
                    "{}:{:?}:{}cards:loads={}",
                    b.uid,
                    b.status,
                    self.count(&b.uid),
                    self.first_loads.get(&b.uid).unwrap_or(&0)
                )
            })
            .collect();
        format!(
            "available={} unavailable={:?} books=[{}]",
            self.available,
            self.unavailable,
            books.join(" ")
        )
    }
}

struct Session {
    handle: Handle,
    model: Model,
    logs: Logs,
    began: Instant,
}

impl Session {
    fn new(rig: &Rig) -> Session {
        rig.assert_private();
        let logs = Logs::default();
        Session {
            handle: eds::start(rig.config(&logs)),
            model: Model::default(),
            logs,
            began: Instant::now(),
        }
    }

    /// A session on a bus the caller chose. The address must be explicit, outside `/run/user`, and either
    /// inside a marked rig folder or a path that does not exist.
    fn with_config(config: Config, logs: Logs) -> Session {
        let bus = config.bus_address.clone().expect("an explicit bus address");
        let path = bus.strip_prefix("unix:path=").expect("a unix path bus");
        assert!(!path.contains("/run/user/"), "the bus looks like the live one: {bus}");
        let path = Path::new(path);
        if path.exists() {
            let rig_dir = path.parent().and_then(Path::parent).expect("a rig folder");
            assert!(
                rig_dir.join(".contacts-rig-scratch").is_file(),
                "the bus is not inside a marked rig folder: {bus}"
            );
        }
        Session {
            handle: eds::start(config),
            model: Model::default(),
            logs,
            began: Instant::now(),
        }
    }

    /// Applies events until `done` holds. Fails with the model's summary after `secs`.
    fn wait(&mut self, what: &str, secs: u64, done: impl Fn(&Model) -> bool) -> Duration {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if done(&self.model) {
                return self.began.elapsed();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let rx = self.handle.events().clone();
            let got = future::block_on(future::or(async { rx.recv().await.ok() }, async {
                Timer::after(left).await;
                None
            }));
            match got {
                Some(ev) => self.model.apply(ev),
                None => panic!(
                    "timed out ({secs}s) waiting for {what}: {}\nlog:\n{}",
                    self.model.summary(),
                    self.logs.lines().join("\n")
                ),
            }
        }
    }

    /// Applies whatever arrives during `ms` milliseconds.
    fn settle(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            let rx = self.handle.events().clone();
            let got = future::block_on(future::or(async { rx.recv().await.ok() }, async {
                Timer::after(left).await;
                None
            }));
            match got {
                Some(ev) => self.model.apply(ev),
                None => break,
            }
        }
    }

    fn all_loaded(&mut self, books: &[&str]) -> Duration {
        let books: Vec<String> = books.iter().map(|s| s.to_string()).collect();
        self.wait("every book's first load", 60, move |m| {
            books
                .iter()
                .all(|b| m.first_loads.get(b).copied().unwrap_or(0) >= 1)
        })
    }
}

const LOCAL: &str = "system-address-book";
const DAV: &str = "rig-dav";
const RO: &str = "rig-ro";
const LOCKED: &str = "rig-locked";
