// Shared by write_rig.rs and write_review.rs: the forwarding proxy and a rig fixture.
// ------------------------------------------------------------------------------------------ proxy

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Pass,
    /// Every connection is closed at once: the server looks unreachable.
    Down,
    /// PUT and DELETE get this status and never reach the server.
    RefuseWrites(u16),
    /// Every request gets this status and never reaches the server.
    RefuseAll(u16),
    /// PUTs whose path contains the text get this status; everything else passes.
    RefusePath(&'static str, u16),
    /// Every request waits this long first.
    DelayAll(Duration),
    /// PUT bodies reach the server with another UID, and the reply carries no ETag: a server that names
    /// cards itself.
    RenameOnPut,
    /// PUT and DELETE reach the server after this long.
    DelayWrites(Duration),
}

/// A forwarding HTTP proxy between EDS and the open Radicale server. One request per connection.
struct Proxy {
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    fn start(listen: u16, upstream: u16) -> Proxy {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", listen)).expect("the proxy port is free");
        listener.set_nonblocking(true).unwrap();
        let p = Proxy {
            mode: Arc::new(Mutex::new(Mode::Pass)),
            seen: Arc::default(),
            stop: Arc::default(),
        };
        let (mode, seen, stop) = (p.mode.clone(), p.seen.clone(), p.stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        let (mode, seen) = (mode.clone(), seen.clone());
                        std::thread::spawn(move || {
                            let _ = forward(conn, upstream, mode, seen);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        p
    }

    fn set(&self, m: Mode) {
        *self.mode.lock().unwrap() = m;
    }

    /// How many requests with this method reached or were stopped by the proxy.
    fn count(&self, method: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == method)
            .count()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn forward(
    mut client: TcpStream,
    upstream: u16,
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
) -> std::io::Result<()> {
    client.set_nonblocking(false)?;
    let current = mode.lock().unwrap().clone();
    if current == Mode::Down {
        return Ok(());
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = client.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0);
    while buf.len() < head_end + length {
        let n = client.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (
        first.next().unwrap_or("").to_string(),
        first.next().unwrap_or("").to_string(),
    );
    seen.lock().unwrap().push((method.clone(), path.clone()));
    let is_write = method == "PUT" || method == "DELETE";
    match current {
        Mode::RefuseAll(status) => {
            write!(
                client,
                "HTTP/1.1 {status} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
            return Ok(());
        }
        Mode::RefuseWrites(status) if is_write => {
            write!(
                client,
                "HTTP/1.1 {status} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
            return Ok(());
        }
        Mode::RefusePath(part, status) if is_write && path.contains(part) => {
            write!(
                client,
                "HTTP/1.1 {status} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
            return Ok(());
        }
        Mode::DelayAll(d) => std::thread::sleep(d),
        Mode::RenameOnPut if method == "PUT" => {
            let body = String::from_utf8_lossy(&buf[head_end..]).replace("UID:rig-", "UID:srv-");
            buf.truncate(head_end);
            buf.extend_from_slice(body.as_bytes());
        }
        Mode::DelayWrites(d) if is_write => std::thread::sleep(d),
        _ => {}
    }
    let mut out = Vec::new();
    for line in head.split("\r\n").filter(|l| !l.is_empty()) {
        if !line.to_ascii_lowercase().starts_with("connection:") {
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    out.extend_from_slice(&buf[head_end..head_end + length.min(buf.len() - head_end)]);
    let mut up = TcpStream::connect(("127.0.0.1", upstream))?;
    up.write_all(&out)?;
    let mut reply = Vec::new();
    up.read_to_end(&mut reply)?;
    if *mode.lock().unwrap() == Mode::RenameOnPut && method == "PUT" {
        let text = String::from_utf8_lossy(&reply).into_owned();
        let kept: Vec<&str> = text
            .split("\r\n")
            .filter(|l| !l.to_ascii_lowercase().starts_with("etag:"))
            .collect();
        reply = kept.join("\r\n").into_bytes();
    }
    client.write_all(&reply)?;
    Ok(())
}

// ----------------------------------------------------------------------------------------- helpers

/// Strict and simple: every FN and NOTE line of the intended card is a line of the stored one.
fn notes_match() -> eds::Matcher {
    Arc::new(|intended: &str, stored: &str| {
        let stored: Vec<&str> = stored.lines().collect();
        intended
            .lines()
            .filter(|l| l.starts_with("FN:") || l.starts_with("NOTE:"))
            .all(|l| stored.contains(&l))
    })
}

fn recv<T>(rx: &eds::Receiver<T>, secs: u64) -> T {
    future::block_on(future::or(async { rx.recv().await.ok() }, async {
        Timer::after(Duration::from_secs(secs)).await;
        None
    }))
    .unwrap_or_else(|| panic!("no answer within {secs} s"))
}

fn card(uid: &str, name: &str) -> String {
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nNOTE:made up\r\nEND:VCARD\r\n"
    )
}

/// The card with its NOTE line replaced.
fn with_note(card: &str, note: &str) -> String {
    let mut out = String::new();
    for l in card.split("\r\n") {
        if l.starts_with("NOTE:") {
            out.push_str(&format!("NOTE:{note}\r\n"));
        } else if l.starts_with("END:VCARD") {
            out.push_str("END:VCARD\r\n");
        } else if !l.is_empty() {
            out.push_str(l);
            out.push_str("\r\n");
        }
    }
    out
}

fn note_of(card: &str) -> String {
    card.lines()
        .find_map(|l| l.strip_prefix("NOTE:"))
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

impl Rig {
    /// The card file the server holds, if any.
    fn server_card(&self, collection: &str, uid: &str) -> Option<String> {
        let p = self.dir.join(format!(
            "radicale-open/data/collection-root/u/{collection}/{uid}.vcf"
        ));
        std::fs::read_to_string(p).ok()
    }
}

struct Fixture {
    rig: Rig,
    proxy: Proxy,
    s: Session,
}

impl Fixture {
    /// A rig whose "dav" book goes through the proxy, with every book loaded.
    fn new() -> Fixture {
        let rig = Rig::start(&["--proxy"]);
        let proxy = Proxy::start(rig.proxy_port.unwrap(), rig.open_port);
        let mut s = Session::new(&rig);
        s.all_loaded(&[LOCAL, DAV, RO]);
        s.wait("the writable book to be ready", 30, |m| {
            m.books.get(DAV).is_some_and(|b| b.status == Status::Ready)
        });
        // EDS may have tried the book before the proxy listened.
        for _ in 0..8 {
            if recv(&s.handle.refresh_book(DAV), 120).clean {
                break;
            }
            s.settle(1000);
        }
        s.wait("the writable book's cards", 30, |m| m.count(DAV) == 12);
        Fixture { rig, proxy, s }
    }

    fn card(&self, book: &str, uid: &str) -> String {
        self.s.model.cards[book][uid].clone()
    }

    fn save(&self, book: &str, original: Option<&str>, edited: &str) -> SaveOutcome {
        recv(&self.s.handle.save(save_of(book, original, edited)), 120)
    }

    /// Goes offline as EDS sees it: the proxy cuts the connection and a refresh notices.
    fn go_offline(&mut self) {
        self.rig.ctl(&["network", "down"]);
        self.s.wait("the book to go offline", 30, |m| {
            m.books
                .get(DAV)
                .is_some_and(|b| b.status == Status::Offline)
        });
    }

    fn go_online(&mut self) {
        self.rig.ctl(&["network", "up"]);
        self.s.wait("the book to come back", 30, |m| {
            m.books.get(DAV).is_some_and(|b| b.status == Status::Ready)
        });
    }
}

fn save_of(book: &str, original: Option<&str>, edited: &str) -> Save {
    Save {
        book: book.into(),
        original: original.map(str::to_string),
        edited: edited.into(),
        matcher: notes_match(),
    }
}

const UID: &str = "rig-dav-00001";

impl Fixture {
    /// Verifies a waiting save once a second until it is no longer waiting.
    fn verify_until_settled(
        &mut self,
        book: &str,
        original: Option<&str>,
        edited: &str,
    ) -> SaveOutcome {
        for _ in 0..60 {
            let out = recv(&self.s.handle.verify(save_of(book, original, edited)), 120);
            if !matches!(out, SaveOutcome::WaitingToSync { .. }) {
                return out;
            }
            self.s.settle(1000);
        }
        panic!(
            "still waiting to sync after a minute\n{}",
            self.s.logs.lines().join("\n")
        );
    }

    fn server_note(&self, collection: &str, uid: &str) -> Option<String> {
        self.rig.server_card(collection, uid).map(|c| note_of(&c))
    }

    fn put_on_server(&self, uid: &str, body: &str) {
        let status = self.rig.dav("PUT", &format!("/u/book/{uid}.vcf"), body);
        assert!(matches!(status, 200 | 201 | 204), "PUT {status}");
    }
}

fn saved_card(out: SaveOutcome) -> String {
    match out {
        SaveOutcome::Saved { card } => card,
        other => panic!("not saved: {other:?}"),
    }
}

const NEW_UID: &str = "rig-dav-new1";
