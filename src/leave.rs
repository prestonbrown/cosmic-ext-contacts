//! Ending the program. A delete that still waits when the window closes is finished by a second process without a
//! window, started here: the window and its D-Bus name go at once, so the app can be started again meanwhile.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eds::DeleteOutcome;

/// The argument that starts the process which finishes deletes. It reads them from its standard input.
pub const FINISH_DELETES: &str = "finish-deletes";

/// How long the second process tries.
const FINISH_WAIT: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_millis(200);
/// What the second process writes once it has read the deletes.
const TAKEN: &str = "taken";

/// One delete: the book and the card as the person saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delete {
    pub book: String,
    pub seen: String,
}

/// Ends the process once everything is saved or handed over. Closing the toolkit's event loop instead frees the
/// Wayland connection while the toolkit's own Wayland thread may still be destroying popups and cursors on it, which
/// crashes.
pub fn leave() -> ! {
    std::process::exit(0)
}

fn encode(deletes: &[Delete]) -> Vec<u8> {
    let mut out = Vec::new();
    for text in deletes.iter().flat_map(|d| [&d.book, &d.seen]) {
        out.extend_from_slice(format!("{}\n", text.len()).as_bytes());
        out.extend_from_slice(text.as_bytes());
    }
    out
}

/// Reads what `encode` wrote. Anything cut short is an error, so a half-read card is never acted on.
fn decode(mut from: impl BufRead) -> io::Result<Vec<Delete>> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut text = || -> io::Result<Option<String>> {
        let mut line = String::new();
        if from.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let len: u64 = line.trim_end().parse().map_err(|_| bad())?;
        let mut bytes = Vec::new();
        from.by_ref().take(len).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != len {
            return Err(bad());
        }
        String::from_utf8(bytes).map(Some).map_err(|_| bad())
    };
    let mut out = Vec::new();
    while let Some(book) = text()? {
        let seen = text()?.ok_or_else(bad)?;
        out.push(Delete { book, seen });
    }
    Ok(out)
}

/// Starts the second process and gives it the deletes. Returns once it has them.
pub fn hand_over(deletes: &[Delete]) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    // This name still opens the program after an update replaced its file.
    let mut child = Command::new("/proc/self/exe")
        .arg0("cosmic-ext-contacts")
        .arg(FINISH_DELETES)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let mut input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    input.write_all(&encode(deletes))?;
    drop(input);
    let mut answer = String::new();
    BufReader::new(child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?).read_line(&mut answer)?;
    if answer.trim_end() == TAKEN {
        Ok(())
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// Whether trying again can help: the book has not opened yet, or EDS is on its way back.
fn worth_a_retry(o: &DeleteOutcome) -> bool {
    match o {
        DeleteOutcome::Offline => true,
        DeleteOutcome::Failed { reason } => {
            reason == "no-such-book" || reason == "book-unavailable" || eds::is_transient(reason)
        }
        _ => false,
    }
}

/// The second process: reads the deletes, says so, and sends them until each has its answer or the time is up.
pub fn finish_deletes() -> i32 {
    let deletes = match decode(io::stdin().lock()) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{} deletes not read: {:?}", eds::clock(), e.kind());
            return 1;
        }
    };
    println!("{TAKEN}");
    let _ = io::stdout().flush();
    let deadline = Instant::now() + FINISH_WAIT;
    // A call to a server that does not answer has no short limit of its own.
    std::thread::spawn(|| {
        std::thread::sleep(FINISH_WAIT);
        eprintln!(
            "{} edit: deletes given up after the window closed",
            eds::clock()
        );
        std::process::exit(1);
    });
    let eds = eds::start(eds::Config {
        log: std::sync::Arc::new(|l| eprintln!("{l}")),
        ..eds::Config::default()
    });
    let one = |d: &Delete| loop {
        let o = eds
            .delete(&d.book, &d.seen)
            .recv_blocking()
            .unwrap_or(DeleteOutcome::Interrupted);
        if !worth_a_retry(&o) || Instant::now() >= deadline {
            return matches!(o, DeleteOutcome::Deleted | DeleteOutcome::AlreadyGone);
        }
        std::thread::sleep(RETRY);
    };
    let done = std::thread::scope(|s| {
        let all: Vec<_> = deletes.iter().map(|d| s.spawn(|| one(d))).collect();
        all.into_iter()
            .filter_map(|t| t.join().ok())
            .filter(|gone| *gone)
            .count()
    });
    eprintln!(
        "{} edit: deletes finished after the window closed: {done} of {}",
        eds::clock(),
        deletes.len()
    );
    i32::from(done != deletes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delete(book: &str, seen: &str) -> Delete {
        Delete {
            book: book.into(),
            seen: seen.into(),
        }
    }

    #[test]
    fn deletes_arrive_as_they_were_sent() {
        let all = vec![
            delete("b1", "BEGIN:VCARD\r\nFN:Zoë\r\n\r\n12\nEND:VCARD\r\n"),
            delete("b2", ""),
        ];
        assert_eq!(encode(&all[1..]), b"2\nb20\n");
        assert_eq!(decode(&encode(&all)[..]).unwrap(), all);
        assert_eq!(decode(&b""[..]).unwrap(), []);
    }

    #[test]
    fn a_cut_off_message_is_refused_whole() {
        for bad in ["2\nb29\nBEGIN", "2\nb2", "9\nb2", "x\nb2", "-1\n"] {
            assert!(decode(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_book_that_may_come_back_is_tried_again() {
        let failed = |r: &str| DeleteOutcome::Failed { reason: r.into() };
        assert!(worth_a_retry(&DeleteOutcome::Offline));
        assert!(worth_a_retry(&failed("no-such-book")));
        assert!(worth_a_retry(&failed("book-unavailable")));
        assert!(worth_a_retry(&failed("org.freedesktop.DBus.Error.NoReply")));
        assert!(!worth_a_retry(&failed("not-removed")));
        assert!(!worth_a_retry(&DeleteOutcome::Deleted));
        assert!(!worth_a_retry(&DeleteOutcome::Changed {
            newer: String::new()
        }));
    }
}
