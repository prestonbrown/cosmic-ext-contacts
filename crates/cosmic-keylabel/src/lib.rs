//! Readable key names for menus and for a keyboard shortcuts view, both made from the key map the app answers.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

use std::collections::{BTreeMap, HashMap};

use cosmic::iced::keyboard::{Key, key::Named};
use cosmic::widget::menu::KeyBind;
use cosmic::widget::menu::key_bind::Modifier;

/// The key as people read it. libcosmic prints a named key with its Rust name and upper-cases a character key, so
/// the names here are spelled in capitals.
fn label(key: &Key) -> Key {
    let Key::Named(named) = key else {
        return key.clone();
    };
    let text = match named {
        Named::ArrowUp => "↑",
        Named::ArrowDown => "↓",
        Named::ArrowLeft => "←",
        Named::ArrowRight => "→",
        Named::PageUp => "PAGE UP",
        Named::PageDown => "PAGE DOWN",
        Named::Escape => "ESC",
        Named::PrintScreen => "PRINT SCREEN",
        Named::ContextMenu => "MENU",
        Named::MediaPlayPause => "PLAY/PAUSE",
        Named::AudioVolumeUp => "VOLUME UP",
        Named::AudioVolumeDown => "VOLUME DOWN",
        Named::AudioVolumeMute => "MUTE",
        _ => return key.clone(),
    };
    Key::Character(text.into())
}

fn relabeled(bind: &KeyBind) -> KeyBind {
    KeyBind {
        modifiers: bind.modifiers.clone(),
        key: label(&bind.key),
    }
}

/// The same bindings with keys relabeled for display. Never use it to match key presses.
pub fn for_menus<A: Clone>(binds: &HashMap<KeyBind, A>) -> HashMap<KeyBind, A> {
    binds
        .iter()
        .map(|(kb, a)| (relabeled(kb), a.clone()))
        .collect()
}

/// One binding as text, for example `Ctrl+Shift+↑`. The question mark is written `?` however it is typed.
pub fn text(bind: &KeyBind) -> String {
    let mut shown = relabeled(bind);
    let question = match &shown.key {
        Key::Character(c) if c.as_str() == "?" => true,
        Key::Character(c) if c.as_str() == "/" => shown.modifiers.contains(&Modifier::Shift),
        _ => false,
    };
    if question {
        shown.key = Key::Character("?".into());
        shown.modifiers.retain(|m| *m != Modifier::Shift);
    }
    // `KeyBind` prints a character key in capitals, and Esc is not written so.
    shown.to_string().replace(" + ", "+").replace("ESC", "Esc")
}

/// The bindings that open the shortcuts view. Which of them a press matches depends on whether the toolkit reports
/// the shifted or the unshifted character.
pub fn help_binds() -> [KeyBind; 3] {
    let bind = |modifiers: &[Modifier], key: &str| KeyBind {
        modifiers: modifiers.to_vec(),
        key: Key::Character(key.into()),
    };
    [
        bind(&[Modifier::Ctrl], "?"),
        bind(&[Modifier::Ctrl, Modifier::Shift], "?"),
        bind(&[Modifier::Ctrl, Modifier::Shift], "/"),
    ]
}

/// One action of the shortcuts view and every key that does it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub keys: Vec<String>,
}

/// The rows under one heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section<G> {
    pub group: G,
    pub rows: Vec<Row>,
}

/// The key map as grouped rows. `describe` names each action and its group; matching on the action there means a
/// new action cannot be left out. Groups come in the order of `G`, rows in the order of `A`, and the keys of a row
/// with fewer modifiers first.
pub fn sections<A: Clone + Ord, G: Clone + Ord>(
    binds: &HashMap<KeyBind, A>,
    describe: impl Fn(&A) -> (G, String),
) -> Vec<Section<G>> {
    let mut by_action: BTreeMap<&A, Vec<(usize, String)>> = BTreeMap::new();
    for (kb, a) in binds {
        let shown = text(kb);
        let mods = shown.matches('+').count();
        by_action.entry(a).or_default().push((mods, shown));
    }
    let mut groups: BTreeMap<G, Vec<Row>> = BTreeMap::new();
    for (a, mut keys) in by_action {
        keys.sort();
        keys.dedup();
        let (group, label) = describe(a);
        groups.entry(group).or_default().push(Row {
            label,
            keys: keys.into_iter().map(|(_, k)| k).collect(),
        });
    }
    groups
        .into_iter()
        .map(|(group, rows)| Section { group, rows })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::iced::keyboard::Modifiers;

    fn bind(modifiers: &[Modifier], key: Key) -> KeyBind {
        KeyBind {
            modifiers: modifiers.to_vec(),
            key,
        }
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn named_keys_print_as_people_read_them() {
        let shown = |n| text(&bind(&[], Key::Named(n)));
        assert_eq!(shown(Named::ArrowUp), "↑");
        assert_eq!(shown(Named::ArrowDown), "↓");
        assert_eq!(shown(Named::ArrowLeft), "←");
        assert_eq!(shown(Named::ArrowRight), "→");
        assert_eq!(shown(Named::PageUp), "PAGE UP");
        assert_eq!(shown(Named::PageDown), "PAGE DOWN");
        assert_eq!(shown(Named::Escape), "Esc");
        assert_eq!(shown(Named::PrintScreen), "PRINT SCREEN");
        assert_eq!(shown(Named::ContextMenu), "MENU");
        assert_eq!(shown(Named::Home), "Home");
        assert_eq!(shown(Named::Delete), "Delete");
        assert_eq!(shown(Named::F9), "F9");
    }

    #[test]
    fn modifiers_stay_and_letters_are_capitals() {
        let kb = bind(&[Modifier::Ctrl, Modifier::Shift], ch("c"));
        assert_eq!(text(&kb), "Ctrl+Shift+C");
    }

    #[test]
    fn the_menu_copy_keeps_every_action_and_prints_the_new_names() {
        let mut m = HashMap::new();
        m.insert(bind(&[], Key::Named(Named::Escape)), 1u8);
        m.insert(bind(&[Modifier::Ctrl], ch("f")), 2u8);
        let shown = for_menus(&m);
        let mut printed: Vec<(u8, String)> =
            shown.iter().map(|(k, a)| (*a, k.to_string())).collect();
        printed.sort();
        assert_eq!(printed, [(1, "ESC".into()), (2, "Ctrl + F".into())]);
    }

    #[test]
    fn each_help_bind_matches_its_press_and_reads_ctrl_question_mark() {
        let binds = help_binds();
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        let pressed = |mods, c: &str| binds.iter().any(|b| b.matches(mods, &ch(c), None));
        assert!(pressed(Modifiers::CTRL, "?"));
        assert!(pressed(ctrl_shift, "?"));
        assert!(pressed(ctrl_shift, "/"));
        assert!(!pressed(Modifiers::CTRL, "/"));
        for b in &binds {
            assert_eq!(text(b), "Ctrl+?");
        }
    }

    #[test]
    fn a_slash_without_shift_stays_a_slash() {
        assert_eq!(text(&bind(&[Modifier::Ctrl], ch("/"))), "Ctrl+/");
    }

    #[test]
    fn rows_are_grouped_ordered_and_hold_every_key_of_an_action() {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
        enum A {
            Open,
            Help,
            Quit,
        }
        let mut m = HashMap::new();
        m.insert(bind(&[Modifier::Ctrl], ch("q")), A::Quit);
        for b in help_binds() {
            m.insert(b, A::Help);
        }
        m.insert(bind(&[Modifier::Ctrl], ch("o")), A::Open);
        m.insert(bind(&[], Key::Named(Named::F3)), A::Open);
        let got = sections(&m, |a| match a {
            A::Open => (1u8, "Open".to_string()),
            A::Help => (2, "Shortcuts".to_string()),
            A::Quit => (1, "Quit".to_string()),
        });
        let row = |label: &str, keys: &[&str]| Row {
            label: label.into(),
            keys: keys.iter().map(|k| k.to_string()).collect(),
        };
        assert_eq!(
            got,
            [
                Section {
                    group: 1,
                    rows: vec![row("Open", &["F3", "Ctrl+O"]), row("Quit", &["Ctrl+Q"])],
                },
                Section {
                    group: 2,
                    rows: vec![row("Shortcuts", &["Ctrl+?"])],
                },
            ]
        );
    }
}
