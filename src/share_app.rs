//! Copy as vCard and export, for the selected card.

use std::path::PathBuf;
use std::time::Duration;

use cosmic::app::Task;
use cosmic::widget::toaster::Toast;

use crate::app::{App, Message};
use crate::fl;
use crate::share::{VcardClip, card_text, file_name, write_whole};

#[derive(Clone, Debug)]
pub enum ShareMsg {
    /// The export finished: the file name written, or `None` when the write failed.
    Exported(Option<String>),
}

impl App {
    /// The selected card's text and display name. The app selects one card at a time. While a card is being
    /// edited this is the saved card: unsaved changes in the form are not shared.
    fn share_subject(&self) -> Option<(Vec<u8>, String)> {
        let e = self.state.selected_entry()?;
        Some((
            card_text(e.card(), &crate::edit_app::read_link),
            e.contact().display_name.clone(),
        ))
    }

    pub(crate) fn copy_vcard(&mut self) -> Task<Message> {
        let Some((text, name)) = self.share_subject() else {
            return Task::none();
        };
        let toast = self.toast(fl!("share-copied", name = name), 2);
        Task::batch([cosmic::iced::clipboard::write_data(VcardClip(text)), toast])
    }

    pub(crate) fn export_vcard(&mut self) -> Task<Message> {
        let Some((text, name)) = self.share_subject() else {
            return Task::none();
        };
        let suggested = file_name(&[name.as_str()]);
        cosmic::task::future(async move {
            let path = choose_path(&suggested).await;
            let done = match path {
                None => return Message::None,
                Some(p) => {
                    let shown = p
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    tokio::task::spawn_blocking(move || write_whole(&p, &text).ok().map(|_| shown))
                        .await
                        .ok()
                        .flatten()
                }
            };
            Message::Share(ShareMsg::Exported(done))
        })
    }

    pub(crate) fn share_msg(&mut self, m: ShareMsg) -> Task<Message> {
        match m {
            ShareMsg::Exported(Some(file)) => self.toast(fl!("share-exported", file = file), 3),
            ShareMsg::Exported(None) => self.toasts_error(),
        }
    }

    fn toasts_error(&mut self) -> Task<Message> {
        self.toasts
            .push(Toast::new(fl!("share-export-failed")).duration(Duration::from_secs(5)))
            .map(cosmic::Action::App)
    }
}

async fn choose_path(suggested: &str) -> Option<PathBuf> {
    // The tests have no file chooser portal: they name the file.
    if std::env::var("CONTACTS_TEST_MODE").as_deref() == Ok("1")
        && let Some(p) = std::env::var_os("CONTACTS_TEST_EXPORT")
    {
        return Some(PathBuf::from(p));
    }
    use cosmic::dialog::file_chooser;
    let r = file_chooser::save::Dialog::new()
        .title(fl!("share-export-title"))
        .file_name(suggested.to_string())
        .save_file()
        .await;
    r.ok()?.url()?.to_file_path().ok()
}
