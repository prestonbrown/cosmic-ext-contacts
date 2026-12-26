//! Delete with its toast, undo and redo of saved actions, and closing the window with work still in flight.

use std::time::{Duration, Instant};

use contacts_core::{Card, ContactId, Edit, repair};
use cosmic::app::Task;
use eds::{DeleteOutcome, SaveOutcome};

use crate::app::{App, Message};
use crate::decide::{AfterDelete, DELETE_WAIT, Why, after_delete, can_edit};
use crate::edit_app::{EditMsg, HistoryJob, Seen, Step, await_save, matcher_for, read_link};
use crate::fl;
use crate::leave::{Delete, hand_over, leave};
use crate::undo_toast::About;

fn text_of(card: &Card) -> String {
    String::from_utf8_lossy(card.bytes()).into_owned()
}

impl App {
    // ---- delete

    pub(crate) fn delete_selected(&mut self) -> Task<Message> {
        if self.ed.session.is_some() {
            return Task::none();
        }
        let Some(e) = self.state.selected_entry() else {
            return Task::none();
        };
        let id = e.id().clone();
        let writable = self.state.book(&id.book).map(|b| b.book.writable);
        if !can_edit(writable, e.contact().kind) {
            return Task::none();
        }
        let name = crate::names::display_name(e.contact(), self.state.config.name_order);
        let seen = Seen {
            text: text_of(e.card()),
            name: name.clone(),
        };
        self.ed.deletes.start(id.clone(), seen, Instant::now());
        if let Some(a) = &mut self.ed.aside {
            a.latest = false;
        }
        let y = self.state.hide(id.clone());
        self.want_photos();
        let toast = self.undo_toasts.toast(
            About::Delete(id.clone()),
            fl!("toast-deleted", name = name),
            fl!("edit-undo"),
            Message::Edit(EditMsg::UndoDelete(Some(id.clone()))),
            DELETE_WAIT,
        );
        let toast = self.toasts.push(toast).map(cosmic::Action::App);
        Task::batch([toast, self.scroll_task(y)])
    }

    /// Takes back the pending delete of `id`, or the latest one.
    pub(crate) fn undo_delete(&mut self, id: Option<ContactId>) -> Task<Message> {
        let Some(id) = id.or_else(|| self.ed.deletes.latest().cloned()) else {
            return Task::none();
        };
        if self.ed.deletes.undo(&id).is_none() {
            return Task::none();
        }
        let y = self.state.unhide(&id);
        self.state.select(id, true);
        self.want_photos();
        self.after_selection();
        self.scroll_task(y)
    }

    pub(crate) fn delete_tick(&mut self) -> Task<Message> {
        let due = self.ed.deletes.take_due(Instant::now());
        let tasks: Vec<_> = due
            .into_iter()
            .map(|p| {
                let rx = self.eds.delete(&p.id.book, &p.data.text);
                let id = p.id;
                cosmic::task::future(async move {
                    let o = rx.recv().await.unwrap_or(DeleteOutcome::Interrupted);
                    Message::Edit(EditMsg::DeleteDone(id, o))
                })
            })
            .collect();
        Task::batch(tasks)
    }

    pub(crate) fn delete_done(&mut self, id: ContactId, o: DeleteOutcome) -> Task<Message> {
        eprintln!(
            "{} edit: delete outcome {:?}",
            crate::clock(),
            delete_name(&o)
        );
        self.ed.deletes.answered(&id);
        match after_delete(&o) {
            AfterDelete::Gone => Task::none(),
            AfterDelete::Back(why) => {
                let y = self.state.unhide(&id);
                self.want_photos();
                let text = match why {
                    Why::Changed => fl!("toast-delete-changed"),
                    Why::Offline => fl!("toast-delete-offline"),
                    Why::Failed => fl!("toast-delete-failed"),
                };
                Task::batch([self.toast(text, 6), self.scroll_task(y)])
            }
        }
    }

    // ---- undo and redo

    fn restore_step(&mut self, redo: bool, step: Step) {
        if redo {
            self.ed.history.restore_redo(step);
        } else {
            self.ed.history.restore_undo(step);
        }
    }

    pub(crate) fn history_run(&mut self, redo: bool) -> Task<Message> {
        if self.ed.session.is_some() || self.ed.history_job.is_some() {
            return Task::none();
        }
        if !redo && let Some(reopened) = self.take_back(None) {
            return reopened;
        }
        if !redo && !self.ed.deletes.is_empty() {
            return self.undo_delete(None);
        }
        let step = if redo {
            self.ed.history.take_redo()
        } else {
            self.ed.history.take_undo()
        };
        let Some(step) = step else {
            return Task::none();
        };
        self.ed.seq += 1;
        let seq = self.ed.seq;
        match step {
            Step::Edit { key, name, undo } => {
                let id = ContactId::new(&key.0, &key.1);
                let Some(current) = self.state.directory().get(&id).map(|e| e.card().clone())
                else {
                    self.restore_step(redo, Step::Edit { key, name, undo });
                    return self.toast(fl!("history-gone"), 4);
                };
                let merged = undo.against(&current, &read_link);
                if !merged.is_clean() {
                    self.restore_step(redo, Step::Edit { key, name, undo });
                    return self.toast(fl!("history-changed"), 5);
                }
                let mut edit = Edit::begin(&current, &read_link);
                edit.form = merged.form;
                let save = eds::Save {
                    book: key.0.clone(),
                    original: Some(text_of(&current)),
                    edited: text_of(&repair(&edit.card())),
                    matcher: matcher_for(edit.clone()),
                };
                self.ed.history_job = Some(HistoryJob {
                    seq,
                    redo,
                    step: Step::Edit { key, name, undo },
                    edit: Some(edit),
                });
                let rx = self.eds.save(save);
                await_save(rx, move |o| Message::Edit(EditMsg::HistoryDone(seq, o)))
            }
            Step::Created { key, name, text } => {
                if redo {
                    let uid = key.1.clone();
                    let save = eds::Save {
                        book: key.0.clone(),
                        original: None,
                        edited: text.clone(),
                        matcher: std::sync::Arc::new(move |_i, stored| {
                            Card::parse(stored).contact().uid == uid
                        }),
                    };
                    self.ed.history_job = Some(HistoryJob {
                        seq,
                        redo,
                        step: Step::Created { key, name, text },
                        edit: None,
                    });
                    let rx = self.eds.save(save);
                    return await_save(rx, move |o| Message::Edit(EditMsg::HistoryDone(seq, o)));
                }
                let id = ContactId::new(&key.0, &key.1);
                let Some(current) = self.state.directory().get(&id).map(|e| text_of(e.card()))
                else {
                    self.restore_step(redo, Step::Created { key, name, text });
                    return self.toast(fl!("history-gone"), 4);
                };
                let rx = self.eds.delete(&key.0, &current);
                self.ed.history_job = Some(HistoryJob {
                    seq,
                    redo,
                    step: Step::Created {
                        key,
                        name,
                        text: current,
                    },
                    edit: None,
                });
                cosmic::task::future(async move {
                    let o = rx.recv().await.unwrap_or(DeleteOutcome::Interrupted);
                    Message::Edit(EditMsg::HistoryDeleted(seq, o))
                })
            }
        }
    }

    pub(crate) fn history_done(&mut self, seq: u64, o: SaveOutcome) -> Task<Message> {
        let Some(job) = self.ed.history_job.take_if(|j| j.seq == seq) else {
            return Task::none();
        };
        eprintln!(
            "{} edit: history save {}",
            crate::clock(),
            crate::edit_app::outcome_name(&o)
        );
        let (SaveOutcome::Saved { card } | SaveOutcome::WaitingToSync { card }) = o else {
            self.restore_step(job.redo, job.step);
            return self.toast(fl!("history-failed"), 5);
        };
        let saved = Card::parse(&card);
        let reverse = match (job.step, job.edit) {
            (Step::Edit { key, name, .. }, Some(edit)) => Step::Edit {
                key,
                name,
                undo: edit.undo(&saved, &read_link),
            },
            (Step::Created { key, name, .. }, _) => Step::Created {
                key,
                name,
                text: card,
            },
            (step, _) => step,
        };
        if job.redo {
            self.ed.history.done_redo(reverse);
        } else {
            self.ed.history.done_undo(reverse);
        }
        self.toast(
            if job.redo {
                fl!("toast-redone")
            } else {
                fl!("toast-undone")
            },
            3,
        )
    }

    pub(crate) fn history_deleted(&mut self, seq: u64, o: DeleteOutcome) -> Task<Message> {
        let Some(job) = self.ed.history_job.take_if(|j| j.seq == seq) else {
            return Task::none();
        };
        if matches!(o, DeleteOutcome::Deleted | DeleteOutcome::AlreadyGone) {
            self.ed.history.done_undo(job.step);
            self.toast(fl!("toast-undone"), 3)
        } else {
            self.restore_step(job.redo, job.step);
            self.toast(fl!("history-failed"), 5)
        }
    }

    // ---- closing

    /// Saves the draft, hands the deletes without an answer to a second process, and ends this one with its window.
    /// Nothing here may wait for a server: the window stays on screen until this returns.
    pub(crate) fn close_window(&mut self) -> ! {
        if self.ed.session.is_some() {
            self.write_draft(None);
        }
        let mut deletes: Vec<Delete> = self
            .ed
            .deletes
            .take_all()
            .into_iter()
            .map(|p| Delete {
                book: p.id.book,
                seen: p.data.text,
            })
            .collect();
        // Undoing the creation of a contact deletes it.
        if let Some(HistoryJob {
            redo: false,
            step: Step::Created { key, text, .. },
            ..
        }) = &self.ed.history_job
        {
            deletes.push(Delete {
                book: key.0.clone(),
                seen: text.clone(),
            });
        }
        if !deletes.is_empty()
            && let Err(e) = hand_over(&deletes)
        {
            eprintln!(
                "{} edit: deletes not handed over: {:?}",
                crate::clock(),
                e.kind()
            );
            let sent = deletes
                .iter()
                .map(|d| self.eds.delete(&d.book, &d.seen))
                .collect();
            wait_for_all(sent, CLOSE_WAIT);
        }
        self.ed.writer.flush(Duration::from_secs(3));
        leave()
    }
}

/// Whether a closed surface ends the app. libcosmic reports every surface that closes, popup menus included, so
/// only the main window counts. With no main window known, any close does.
pub fn closing_ends_app(
    closed: cosmic::iced::window::Id,
    main: Option<cosmic::iced::window::Id>,
) -> bool {
    main.is_none_or(|m| m == closed)
}

/// How long closing the window waits for its deletes when no second process could be started.
const CLOSE_WAIT: Duration = Duration::from_secs(15);

/// Waits until each receiver has an answer or `limit` has passed since the call. Returns how many answered.
pub fn wait_for_all<T: Send + 'static>(receivers: Vec<eds::Receiver<T>>, limit: Duration) -> usize {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let n = receivers.len();
    for r in receivers {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _ = r.recv_blocking();
            let _ = tx.send(());
        });
    }
    drop(tx);
    let deadline = std::time::Instant::now() + limit;
    let mut answered = 0;
    while answered < n {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if rx.recv_timeout(left).is_err() {
            break;
        }
        answered += 1;
    }
    answered
}

fn delete_name(o: &DeleteOutcome) -> &'static str {
    match o {
        DeleteOutcome::Deleted => "deleted",
        DeleteOutcome::AlreadyGone => "already-gone",
        DeleteOutcome::Changed { .. } => "changed",
        DeleteOutcome::Offline => "offline",
        DeleteOutcome::Failed { .. } => "failed",
        DeleteOutcome::Interrupted => "interrupted",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::iced::window::Id;

    #[test]
    fn only_the_main_window_closing_ends_the_app() {
        let main = Id::unique();
        let popup = Id::unique();
        assert!(closing_ends_app(main, Some(main)));
        assert!(
            !closing_ends_app(popup, Some(main)),
            "a popup menu closing must not end the app"
        );
        assert!(closing_ends_app(popup, None));
    }

    #[test]
    fn waiting_returns_when_every_answer_is_in_and_gives_up_at_the_limit() {
        let (t1, r1) = async_channel::bounded::<u8>(1);
        let (t2, r2) = async_channel::bounded::<u8>(1);
        let (_t3, r3) = async_channel::bounded::<u8>(1);
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            t2.send_blocking(2).unwrap();
        });
        t1.send_blocking(1).unwrap();
        let start = std::time::Instant::now();
        assert_eq!(
            wait_for_all(vec![r1, r2.clone()], Duration::from_secs(5)),
            2
        );
        assert!(
            start.elapsed() >= Duration::from_millis(140),
            "waited for the slow one"
        );
        late.join().unwrap();
        let start = std::time::Instant::now();
        assert_eq!(wait_for_all(vec![r3], Duration::from_millis(200)), 0);
        let took = start.elapsed();
        assert!(
            took >= Duration::from_millis(190) && took < Duration::from_secs(2),
            "{took:?}"
        );
    }
}
