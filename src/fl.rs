//! Looks up UI strings in the Fluent files under `i18n/`. English only.

use std::sync::LazyLock;

use i18n_embed::fluent::{FluentLanguageLoader, fluent_language_loader};
use i18n_embed::{DefaultLocalizer, LanguageLoader, Localizer};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "i18n/"]
struct Localizations;

pub static LANGUAGE_LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();
    loader
        .load_fallback_language(&Localizations)
        .expect("the fallback language loads");
    // Without this, every argument is wrapped in invisible direction marks.
    loader.set_use_isolating(false);
    loader
});

/// The text of a message, with optional `name = value` arguments.
#[macro_export]
macro_rules! fl {
    ($message_id:literal) => {{ i18n_embed_fl::fl!($crate::fl::LANGUAGE_LOADER, $message_id) }};
    ($message_id:literal, $($args:expr),*) => {{
        i18n_embed_fl::fl!($crate::fl::LANGUAGE_LOADER, $message_id, $($args), *)
    }};
}

/// Loads the requested languages; only English exists, so this keeps the fallback.
pub fn init() {
    let localizer: Box<dyn Localizer> =
        Box::from(DefaultLocalizer::new(&*LANGUAGE_LOADER, &Localizations));
    let requested = i18n_embed::DesktopLanguageRequester::requested_languages();
    if let Err(e) = localizer.select(&requested) {
        eprintln!("{} i18n: could not select a language: {e}", crate::clock());
    }
    LANGUAGE_LOADER.set_use_isolating(false);
}
