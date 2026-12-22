//! The context drawer: settings, the keyboard shortcuts and the About page.

use std::collections::HashMap;

use cosmic::app::context_drawer::{self, ContextDrawer, context_drawer};
use cosmic::widget::about::About;
use cosmic::widget::menu::KeyBind;
use cosmic::widget::menu::key_bind::Modifier;
use cosmic::{Element, widget};
use cosmic_keylabel::{Row, Section};

use crate::actions::Launch;
use crate::app::{App, MenuAction, Message, keybinds};
use crate::fl;
use crate::view;

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const AUTHOR: &str = "Preston Brown";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawer {
    Settings,
    Shortcuts,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Contacts,
    Moving,
    Window,
}

/// The group and name each action has in the shortcuts view.
fn describe(a: &MenuAction) -> (Group, String) {
    use Group::{Contacts, Moving, Window};
    use MenuAction as A;
    match a {
        A::Edit => (Contacts, fl!("menu-edit")),
        A::NewContact => (Contacts, fl!("menu-new")),
        A::Save => (Contacts, fl!("menu-save")),
        A::Delete => (Contacts, fl!("menu-delete")),
        A::Undo => (Contacts, fl!("menu-undo")),
        A::Redo => (Contacts, fl!("menu-redo")),
        A::Unsaved => (Contacts, fl!("menu-unsaved")),
        A::CopyVcard => (Contacts, fl!("menu-copy-vcard")),
        A::Export => (Contacts, fl!("menu-export")),
        A::Import => (Contacts, fl!("menu-import")),
        A::Find => (Moving, fl!("menu-find")),
        A::NextPane => (Moving, fl!("menu-next-pane")),
        A::Previous => (Moving, fl!("menu-previous-contact")),
        A::Next => (Moving, fl!("menu-next-contact")),
        A::First => (Moving, fl!("menu-first-contact")),
        A::Last => (Moving, fl!("menu-last-contact")),
        A::PageUp => (Moving, fl!("menu-page-up")),
        A::PageDown => (Moving, fl!("menu-page-down")),
        A::ToggleSidebar => (Window, fl!("menu-sidebar")),
        A::Settings => (Window, fl!("menu-settings")),
        A::Accounts => (Window, fl!("menu-accounts")),
        A::Shortcuts => (Window, fl!("menu-shortcuts")),
        A::About => (Window, fl!("menu-about")),
        A::CloseWindow => (Window, fl!("menu-close")),
        A::Quit => (Window, fl!("menu-quit")),
    }
}

/// The key map as the menus print it. A menu has room for one key, so the shifted forms of Ctrl+? are left out.
pub fn menu_keys(binds: &HashMap<KeyBind, MenuAction>) -> HashMap<KeyBind, MenuAction> {
    let mut shown = cosmic_keylabel::for_menus(binds);
    shown.retain(|kb, a| *a != MenuAction::Shortcuts || !kb.modifiers.contains(&Modifier::Shift));
    shown
}

/// Every key the window answers: the key map, and the keys handled outside it.
pub fn shortcuts() -> Vec<Section<Group>> {
    let mut sections = cosmic_keylabel::sections(&keybinds(), describe);
    let row = |label: String, key: String| Row {
        label,
        keys: vec![key],
    };
    let outside = [
        (
            Group::Contacts,
            row(fl!("shortcuts-enter"), fl!("shortcuts-enter-key")),
        ),
        (
            Group::Moving,
            row(fl!("shortcuts-type"), fl!("shortcuts-type-key")),
        ),
        (
            Group::Moving,
            row(fl!("shortcuts-tab"), "Tab, Shift + Tab".to_string()),
        ),
        (
            Group::Window,
            row(fl!("shortcuts-escape"), "ESC".to_string()),
        ),
    ];
    for (group, r) in outside {
        if let Some(s) = sections.iter_mut().find(|s| s.group == group) {
            s.rows.push(r);
        }
    }
    sections
}

fn shortcuts_view<'a>() -> Element<'a, Message> {
    let sections = shortcuts()
        .into_iter()
        .map(|s| {
            let title = match s.group {
                Group::Contacts => fl!("shortcuts-contacts"),
                Group::Moving => fl!("shortcuts-moving"),
                Group::Window => fl!("shortcuts-window"),
            };
            s.rows
                .into_iter()
                .fold(widget::settings::section().title(title), |section, r| {
                    section.add(widget::settings::item(
                        r.label,
                        widget::text::body(r.keys.join(", ")),
                    ))
                })
                .into()
        })
        .collect();
    widget::settings::view_column(sections).into()
}

pub fn about() -> About {
    About::default()
        .name(fl!("app-title"))
        .icon(widget::icon::from_name(crate::APP_ID))
        .version(env!("CARGO_PKG_VERSION"))
        .author(AUTHOR)
        .comments(fl!("about-comments"))
        .license("GPL-3.0-or-later")
        .license_url("https://spdx.org/licenses/GPL-3.0-or-later.html")
        .links([
            (fl!("repository"), REPOSITORY.to_string()),
            (fl!("support"), format!("{REPOSITORY}/issues")),
        ])
}

pub fn drawer(app: &App, which: Drawer) -> ContextDrawer<'_, Message> {
    let close = Message::CloseDrawer;
    match which {
        Drawer::Settings => context_drawer(view::settings(app), close).title(fl!("settings-title")),
        Drawer::Shortcuts => context_drawer(shortcuts_view(), close).title(fl!("shortcuts-title")),
        Drawer::About => context_drawer::about(
            app.about_ref(),
            |url| Message::Launch(Launch::Open(url.to_string())),
            close,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_lists_the_keys_the_window_answers() {
        let sections = shortcuts();
        let keys: Vec<&str> = sections
            .iter()
            .flat_map(|s| &s.rows)
            .flat_map(|r| r.keys.iter().map(String::as_str))
            .collect();
        for k in ["Ctrl + N", "Delete", "F9", "PAGE DOWN", "Ctrl + ?", "ESC"] {
            assert!(keys.contains(&k), "{k} missing from {keys:?}");
        }
        assert_eq!(keys.iter().filter(|k| **k == "Ctrl + ?").count(), 1);
    }

    #[test]
    fn a_menu_shows_ctrl_question_mark_without_shift() {
        let shown: Vec<String> = menu_keys(&keybinds())
            .iter()
            .filter(|(_, a)| **a == MenuAction::Shortcuts)
            .map(|(kb, _)| kb.to_string())
            .collect();
        assert_eq!(shown, ["Ctrl + ?"]);
    }

    #[test]
    fn about_says_what_the_metainfo_file_says() {
        let meta = include_str!("../res/io.github.prestonbrown.cosmic_ext_contacts.metainfo.xml");
        for (tag, text) in [
            ("name", fl!("app-title")),
            ("summary", fl!("about-comments")),
            ("name", AUTHOR.to_string()),
        ] {
            assert!(meta.contains(&format!("<{tag}>{text}</{tag}>")), "{text}");
        }
    }

    #[test]
    fn the_about_entry_names_the_app() {
        assert_eq!(fl!("menu-about"), "About Contacts…");
    }
}
