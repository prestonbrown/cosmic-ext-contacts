//! Following the online accounts, for the sign-in bar and the sidebar's link.

use std::sync::{Arc, Mutex};

use cosmic::iced::Subscription;
use cosmic::iced::futures::stream;
use eds_calendar::health;

use crate::app::Message;

/// The channel the watcher reports on; taken by the subscription when it starts.
static REPORTS: Mutex<Option<eds_calendar::Receiver<Vec<health::Account>>>> = Mutex::new(None);

/// Starts following the accounts on the session bus, until the returned watch is dropped.
pub fn watch() -> health::Watch {
    let watch = health::watch(&eds_calendar::Config {
        log: Arc::new(|l| eprintln!("{l}")),
        ..eds_calendar::Config::default()
    });
    *REPORTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(watch.reports().clone());
    watch
}

/// One `Accounts` for each report of the watcher.
pub fn reports() -> Subscription<Message> {
    Subscription::run_with(7u8, |_| {
        let rx = REPORTS.lock().unwrap_or_else(|e| e.into_inner()).take();
        stream::unfold(rx, |rx| async move {
            match rx {
                Some(r) => {
                    let list = r.recv().await.ok()?;
                    Some((Message::Accounts(list), Some(r)))
                }
                None => std::future::pending().await,
            }
        })
    })
}
