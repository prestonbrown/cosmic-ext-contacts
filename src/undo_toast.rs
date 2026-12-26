//! Messages that offer Undo. Each stays only while what it speaks of can still be taken back.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use cosmic::widget::toaster::{Toast, ToastId, Toasts};

use contacts_core::ContactId;

/// What a message with Undo speaks of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    /// A contact waiting to be deleted.
    Delete(ContactId),
    /// A form closed with changes, by the number it was set aside under.
    Form(u64),
}

#[derive(Default)]
pub struct UndoToasts {
    /// The toaster names a message only when it draws it, so each one's name arrives here then.
    shown: Vec<(About, Rc<Cell<Option<ToastId>>>)>,
}

impl UndoToasts {
    /// A message about `about` whose Undo button sends `undo`.
    pub fn toast<M: Clone + 'static>(
        &mut self,
        about: About,
        text: String,
        label: String,
        undo: M,
        lasts: Duration,
    ) -> Toast<M> {
        let name = Rc::new(Cell::new(None));
        self.shown.push((about, name.clone()));
        Toast::new(text)
            .action(label, move |id| {
                name.set(Some(id));
                undo.clone()
            })
            .duration(lasts)
    }

    /// Takes down every message whose subject `live` no longer knows.
    pub fn retire<M: Clone + Send + 'static>(
        &mut self,
        toasts: &mut Toasts<M>,
        live: impl Fn(&About) -> bool,
    ) {
        self.shown.retain(|(about, name)| {
            if live(about) {
                return true;
            }
            match name.get() {
                Some(id) => {
                    toasts.remove(id);
                    false
                }
                // Not drawn yet: it goes the next time round.
                None => true,
            }
        });
    }
}
