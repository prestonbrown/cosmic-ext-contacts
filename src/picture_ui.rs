//! The picture control of the form and the crop dialog.

use std::sync::Arc;
use std::time::Instant;

use contacts_core::{ContactId, PhotoEdit};
use cosmic::app::Task;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, container, row, text};
use cosmic::{Element, theme};

use crate::app::{App, CARD_PHOTO, Message};
use crate::edit_app::EditMsg;
use crate::editor::Session;
use crate::fl;
use crate::layers::{DIALOG_PRIMARY, focus_primary};
use crate::picture::{self, Msg, Pending};

fn msg(m: Msg) -> Message {
    Message::Edit(EditMsg::Picture(m))
}

/// The picture of the form, with its buttons.
pub fn editor<'a>(app: &'a App, s: &'a Session) -> Element<'a, Message> {
    let sp = theme::spacing();
    let id = ContactId::new(&s.book, &s.uid);
    let card = s.edit.card();
    let contact = card.contact();
    let initials = if contact.name_source == contacts_core::NameSource::Unnamed {
        String::new()
    } else {
        crate::names::contact_initials(contact)
    };
    let pic: Element<'a, Message> = match (&s.edit.form.photo, &s.photo_preview) {
        (PhotoEdit::Replace { .. }, Some(h)) => widget::image(h.clone())
            .width(Length::Fixed(CARD_PHOTO))
            .height(Length::Fixed(CARD_PHOTO))
            .into(),
        (PhotoEdit::Keep, _) => {
            crate::view::avatar(app, &id, &initials, contact.kind, CARD_PHOTO, true)
        }
        _ => crate::view::avatar(
            app,
            &ContactId::new("", ""),
            &initials,
            contact.kind,
            CARD_PHOTO,
            true,
        ),
    };
    let has = match s.edit.form.photo {
        PhotoEdit::Replace { .. } => true,
        PhotoEdit::Remove => false,
        PhotoEdit::Keep => s.edit.original().contact().photo.is_some(),
    };
    let label = if has {
        fl!("edit-photo-change")
    } else {
        fl!("edit-photo-choose")
    };
    column::with_capacity(2)
        .spacing(sp.space_xxs)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .push(pic)
        .push(
            row::with_capacity(2)
                .spacing(sp.space_m)
                .push(
                    button::text(label)
                        .on_press(msg(Msg::Choose))
                        .height(Length::Fixed(24.0))
                        .class(theme::Button::Link),
                )
                .push_maybe(has.then(|| {
                    button::text(fl!("edit-photo-remove"))
                        .on_press(msg(Msg::Remove))
                        .height(Length::Fixed(24.0))
                        .class(theme::Button::Link)
                })),
        )
        .into()
}

/// The side of the picture in the crop dialog, and the dialog's width.
const CROP_PX: f32 = 256.0;
const CROP_DIALOG_W: f32 = 384.0;

/// The dialog for placing the square on a picture that is not square.
pub fn crop_dialog<'a>(p: &'a Pending) -> Element<'a, Message> {
    let sp = theme::spacing();
    let long_side = p.source.width() >= p.source.height();
    let body = column::with_capacity(3)
        .spacing(sp.space_s)
        .align_x(Alignment::Center)
        .push(
            container(
                widget::image(p.preview.clone())
                    .width(Length::Fixed(CROP_PX))
                    .height(Length::Fixed(CROP_PX)),
            )
            .center_x(Length::Fill),
        )
        .push(
            row::with_capacity(2)
                .spacing(sp.space_xs)
                .align_y(Alignment::Center)
                .push(text::caption(if long_side {
                    fl!("crop-left")
                } else {
                    fl!("crop-top")
                }))
                .push(
                    widget::slider(0.0..=1.0, p.position, |v| msg(Msg::Position(v)))
                        .step(0.01)
                        .width(Length::Fill),
                )
                .push(text::caption(if long_side {
                    fl!("crop-right")
                } else {
                    fl!("crop-bottom")
                })),
        );
    widget::dialog()
        .title(fl!("crop-title"))
        .control(container(body).width(Length::Fill))
        .width(Length::Fixed(CROP_DIALOG_W))
        .primary_action(
            button::suggested(fl!("crop-use"))
                .id(DIALOG_PRIMARY.clone())
                .on_press_maybe((!p.busy).then(|| msg(Msg::Use))),
        )
        .secondary_action(button::standard(fl!("edit-cancel")).on_press(msg(Msg::Cancel)))
        .into()
}

impl App {
    pub(crate) fn picture_msg(&mut self, m: Msg) -> Task<Message> {
        match m {
            Msg::Choose => {
                if self.ed.session.is_none() {
                    return Task::none();
                }
                // The tests have no file chooser portal: they name the file.
                if std::env::var("CONTACTS_TEST_MODE").as_deref() == Ok("1")
                    && let Some(p) = std::env::var_os("CONTACTS_TEST_PICTURE")
                {
                    let path = std::path::PathBuf::from(p);
                    return Task::done(cosmic::Action::App(msg(Msg::Picked(Some(path)))));
                }
                cosmic::task::future(async {
                    use cosmic::dialog::file_chooser;
                    let r = file_chooser::open::Dialog::new()
                        .title(fl!("edit-photo-choose"))
                        .open_file()
                        .await;
                    let path = match r {
                        Ok(resp) => resp.url().to_file_path().ok(),
                        Err(_) => None,
                    };
                    msg(Msg::Picked(path))
                })
            }
            Msg::Picked(None) => Task::none(),
            Msg::Picked(Some(path)) => cosmic::task::future(async move {
                let img = tokio::task::spawn_blocking(move || picture::decode_file(&path))
                    .await
                    .ok()
                    .flatten();
                msg(Msg::Decoded(img.map(Arc::new)))
            }),
            Msg::Decoded(None) => self.toast(fl!("edit-photo-unreadable"), 5),
            Msg::Decoded(Some(img)) => {
                let p = Pending::new(img);
                if p.is_square() {
                    if self.ed.session.is_none() {
                        return Task::none();
                    }
                    return self.encode(p);
                }
                if let Some(s) = self.ed.session.as_mut() {
                    s.picture = Some(p);
                    self.ed.menu = None;
                    return focus_primary();
                }
                Task::none()
            }
            Msg::Position(v) => {
                if let Some(p) = self.ed.session.as_mut().and_then(|s| s.picture.as_mut()) {
                    p.set_position(v);
                }
                Task::none()
            }
            Msg::Nudge(by) => {
                if let Some(p) = self.ed.session.as_mut().and_then(|s| s.picture.as_mut()) {
                    p.set_position(p.position + by);
                }
                Task::none()
            }
            Msg::Use => {
                let Some(p) = self.ed.session.as_mut().and_then(|s| s.picture.as_mut()) else {
                    return Task::none();
                };
                if p.busy {
                    return Task::none();
                }
                p.busy = true;
                let p = p.clone();
                self.encode(p)
            }
            Msg::Encoded(job, None) => {
                if let Some(s) = self.ed.session.as_mut().filter(|s| s.encoding == Some(job)) {
                    s.picture = None;
                    s.encoding = None;
                    return self.toast(fl!("edit-photo-unreadable"), 5);
                }
                Task::none()
            }
            Msg::Encoded(job, Some((bytes, mime))) => {
                let preview = picture::handle_of(&bytes);
                let due = self.ed.change_photo(
                    picture::replace((bytes, mime)),
                    preview,
                    job,
                    Instant::now(),
                );
                self.tick_task(due)
            }
            Msg::Cancel => {
                if let Some(s) = self.ed.session.as_mut() {
                    s.picture = None;
                    s.encoding = None;
                }
                Task::none()
            }
            Msg::Remove => {
                let due = self
                    .ed
                    .change_photo(PhotoEdit::Remove, None, 0, Instant::now());
                self.tick_task(due)
            }
        }
    }

    fn encode(&mut self, p: Pending) -> Task<Message> {
        self.ed.seq += 1;
        let job = self.ed.seq;
        if let Some(s) = self.ed.session.as_mut() {
            s.encoding = Some(job);
        }
        cosmic::task::future(async move {
            let out = tokio::task::spawn_blocking(move || picture::finish(&p.source, p.position))
                .await
                .ok()
                .flatten();
            msg(Msg::Encoded(job, out))
        })
    }
}
