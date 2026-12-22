//! Shortcut text for menus. libcosmic prints a named key with its Rust name ("ArrowUp", "PageDown"); the menus get a
//! copy of the key map whose keys print the way people read them. Key handling keeps using the original map.

use std::collections::HashMap;

use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::widget::menu::KeyBind;

/// libcosmic upper-cases a character key when it prints it, so the page keys are spelled in capitals here.
fn label(key: &Key) -> Key {
    let text = match key {
        Key::Named(Named::ArrowUp) => "↑",
        Key::Named(Named::ArrowDown) => "↓",
        Key::Named(Named::ArrowLeft) => "←",
        Key::Named(Named::ArrowRight) => "→",
        Key::Named(Named::PageUp) => "PAGE UP",
        Key::Named(Named::PageDown) => "PAGE DOWN",
        other => return other.clone(),
    };
    Key::Character(text.into())
}

/// The same bindings with keys relabeled for display. Never use it to match key presses.
pub fn for_menus<A: Clone>(binds: &HashMap<KeyBind, A>) -> HashMap<KeyBind, A> {
    binds
        .iter()
        .map(|(kb, a)| {
            let shown = KeyBind {
                modifiers: kb.modifiers.clone(),
                key: label(&kb.key),
            };
            (shown, a.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::widget::menu::key_bind::Modifier;

    fn shown(mods: Vec<Modifier>, key: Key) -> String {
        let mut m = HashMap::new();
        m.insert(
            KeyBind {
                modifiers: mods,
                key,
            },
            1u8,
        );
        for_menus(&m).keys().next().unwrap().to_string()
    }

    #[test]
    fn arrows_print_as_symbols() {
        assert_eq!(shown(vec![], Key::Named(Named::ArrowUp)), "↑");
        assert_eq!(shown(vec![], Key::Named(Named::ArrowDown)), "↓");
        assert_eq!(shown(vec![], Key::Named(Named::ArrowLeft)), "←");
        assert_eq!(shown(vec![], Key::Named(Named::ArrowRight)), "→");
    }

    #[test]
    fn page_keys_print_with_a_space() {
        assert_eq!(shown(vec![], Key::Named(Named::PageUp)), "PAGE UP");
        assert_eq!(shown(vec![], Key::Named(Named::PageDown)), "PAGE DOWN");
    }

    #[test]
    fn modifiers_stay() {
        assert_eq!(
            shown(
                vec![Modifier::Ctrl, Modifier::Shift],
                Key::Named(Named::ArrowUp)
            ),
            "Ctrl + Shift + ↑"
        );
    }

    #[test]
    fn other_keys_print_as_before() {
        assert_eq!(shown(vec![], Key::Named(Named::Home)), "Home");
        assert_eq!(shown(vec![], Key::Named(Named::Delete)), "Delete");
        assert_eq!(shown(vec![], Key::Named(Named::F9)), "F9");
        assert_eq!(
            shown(vec![Modifier::Ctrl], Key::Character("f".into())),
            "Ctrl + F"
        );
    }

    #[test]
    fn every_binding_survives() {
        let m = crate::app::keybinds();
        let shown = for_menus(&m);
        assert_eq!(shown.len(), m.len());
        for a in m.values() {
            assert!(shown.values().any(|b| b == a));
        }
    }
}
