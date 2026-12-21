//! The user's settings, kept with cosmic-config.

use contacts_core::SortOrder;
use cosmic::cosmic_config::{self, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry};
use serde::{Deserialize, Serialize};

use crate::actions::MapChoice;

/// Which name the list is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    First,
    Last,
}

impl From<SortBy> for SortOrder {
    fn from(s: SortBy) -> SortOrder {
        match s {
            SortBy::First => SortOrder::First,
            SortBy::Last => SortOrder::Last,
        }
    }
}

/// How a person's name is written in the list and on the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameOrder {
    /// Ann Placeholder
    #[default]
    FirstLast,
    /// Placeholder, Ann
    LastFirst,
}

#[derive(Clone, Debug, PartialEq, Eq, CosmicConfigEntry)]
#[version = 1]
pub struct Config {
    pub sort: SortBy,
    pub name_order: NameOrder,
    pub map: MapChoice,
    /// The book new contacts go to; empty means the one on this computer.
    pub default_book: String,
    /// The sidebar's width in pixels; 0 means the default.
    pub sidebar_w: u32,
    /// The list's width in pixels; 0 means the default.
    pub list_w: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            sort: SortBy::First,
            name_order: NameOrder::FirstLast,
            map: MapChoice::Automatic,
            default_book: String::new(),
            sidebar_w: 0,
            list_w: 0,
        }
    }
}

impl Config {
    /// The saved settings, or the defaults when none are saved or the store cannot be opened.
    pub fn load() -> Config {
        match cosmic_config::Config::new(crate::APP_ID, Config::VERSION) {
            Ok(c) => Config::get_entry(&c).unwrap_or_else(|(_, partial)| partial),
            Err(_) => Config::default(),
        }
    }
}

pub fn handle() -> Option<cosmic_config::Config> {
    cosmic_config::Config::new(crate::APP_ID, Config::VERSION).ok()
}
