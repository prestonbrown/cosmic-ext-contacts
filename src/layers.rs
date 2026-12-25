//! What is on top of the window, and what Escape, Enter and the arrows do to it.

use std::sync::LazyLock;
use std::time::Duration;

use cosmic::Element;
use cosmic::app::Task;
use cosmic::iced::core::keyboard::{Key, key::Named};
use cosmic::widget::{self, button};

use crate::app::{App, Message};
use crate::edit_app::EditMsg;
use crate::import_app::ImportMsg;
use crate::named::alone;
use crate::picture::Msg;

/// The main button of the dialog that is up.
pub static DIALOG_PRIMARY: LazyLock<widget::Id> =
    LazyLock::new(|| widget::Id::new("dialog-primary"));

/// `b` as the main button of a dialog. The buttons beside it differ from step to step.
pub fn primary<'a>(b: button::TextButton<'a, Message>) -> Element<'a, Message> {
    alone(b.id(DIALOG_PRIMARY.clone()))
}

/// What is open over the list and card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Open {
    /// A list of choices under a button, of the form or of a dialog.
    pub menu: bool,
    pub accounts: bool,
    pub import: bool,
    pub picture: bool,
    pub drawer: bool,
    pub form: bool,
}

/// The one thing Escape closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Top {
    Menu,
    Accounts,
    Import,
    Picture,
    Drawer,
    Form,
    Window,
}

pub fn top(o: Open) -> Top {
    if o.menu {
        Top::Menu
    } else if o.accounts {
        Top::Accounts
    } else if o.import {
        Top::Import
    } else if o.picture {
        Top::Picture
    } else if o.drawer {
        Top::Drawer
    } else if o.form {
        Top::Form
    } else {
        Top::Window
    }
}

impl Top {
    /// A dialog takes the keyboard: nothing behind it answers a key.
    pub fn is_dialog(self) -> bool {
        matches!(self, Top::Accounts | Top::Import | Top::Picture)
    }
}

/// How far one arrow key moves the square on a picture.
const CROP_STEP: f32 = 0.05;

/// Puts the keyboard on the dialog's main button once the dialog is drawn. Operations skip what is behind a dialog,
/// so the control that had the focus there has it again when the dialog closes.
pub fn focus_primary() -> Task<Message> {
    Task::future(async {
        tokio::time::sleep(Duration::from_millis(60)).await;
        cosmic::Action::App(Message::FocusDialog)
    })
}

impl App {
    pub fn open_layers(&self) -> Open {
        Open {
            menu: self.ed.menu.is_some(),
            accounts: self.accounts_missing(),
            import: self.import.is_some(),
            picture: self
                .ed
                .session
                .as_ref()
                .is_some_and(|s| s.picture.is_some()),
            drawer: self.core_ref().window.show_context,
            form: self.ed.session.is_some(),
        }
    }

    pub(crate) fn top_layer(&self) -> Top {
        top(self.open_layers())
    }

    /// Escape closes the top thing only. `captured`: a widget used the key press, which matters only when
    /// nothing is open.
    pub(crate) fn escape(&mut self, captured: bool) -> Task<Message> {
        if self.menus.close() {
            return Task::none();
        }
        match self.top_layer() {
            Top::Menu => {
                self.ed.menu = None;
                Task::none()
            }
            Top::Accounts => self.update_inner(Message::CloseAccountsDialog),
            Top::Import => self.escape_import(),
            Top::Picture => self.picture_msg(Msg::Cancel),
            Top::Drawer => {
                self.set_drawer_shown(false);
                Task::none()
            }
            Top::Form => self.on_edit(EditMsg::Cancel),
            Top::Window if !captured => self.escape_window(),
            Top::Window => Task::none(),
        }
    }

    /// A key while a dialog is up. Enter and the arrows arrive here only when no widget took them.
    pub(crate) fn dialog_key(&mut self, top: Top, key: &Key, captured: bool) -> Task<Message> {
        let Key::Named(named) = key else {
            return Task::none();
        };
        match (top, named) {
            (Top::Accounts, Named::Enter) if !captured => {
                let command = eds::ACCOUNTS_INSTALL_COMMAND.to_string();
                self.launch(crate::actions::Launch::Copy(command))
            }
            (Top::Import, Named::Enter) if !captured => match self.import_primary() {
                Some(m) => self.import_msg(m),
                None => Task::none(),
            },
            (Top::Picture, Named::Enter) if !captured => self.picture_msg(Msg::Use),
            (Top::Picture, Named::ArrowLeft | Named::ArrowUp) if !captured => {
                self.picture_msg(Msg::Nudge(-CROP_STEP))
            }
            (Top::Picture, Named::ArrowRight | Named::ArrowDown) if !captured => {
                self.picture_msg(Msg::Nudge(CROP_STEP))
            }
            _ => Task::none(),
        }
    }

    /// The import dialog's main button, as it is now.
    fn import_primary(&self) -> Option<ImportMsg> {
        self.import.as_ref().and_then(|i| i.primary())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_closes_the_top_thing_only() {
        let mut o = Open {
            menu: true,
            accounts: true,
            import: true,
            picture: true,
            drawer: true,
            form: true,
        };
        let mut seen = Vec::new();
        loop {
            let t = top(o);
            seen.push(t);
            match t {
                Top::Menu => o.menu = false,
                Top::Accounts => o.accounts = false,
                Top::Import => o.import = false,
                Top::Picture => o.picture = false,
                Top::Drawer => o.drawer = false,
                Top::Form => o.form = false,
                Top::Window => break,
            }
        }
        use Top::*;
        assert_eq!(
            seen,
            [Menu, Accounts, Import, Picture, Drawer, Form, Window]
        );
    }

    #[test]
    fn only_dialogs_take_the_keyboard() {
        use Top::*;
        let dialogs: Vec<Top> = [Menu, Accounts, Import, Picture, Drawer, Form, Window]
            .into_iter()
            .filter(|t| t.is_dialog())
            .collect();
        assert_eq!(dialogs, [Accounts, Import, Picture]);
    }
}
