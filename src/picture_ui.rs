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
use crate::editor::{Op, Session};
use crate::fl;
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
    column::with_capacity(3)
        .spacing(sp.space_xxs)
        .align_x(Alignment::Center)
        .width(Length::Fixed(CARD_PHOTO + 40.0))
        .push(pic)
        .push(
            button::text(label)
                .on_press(msg(Msg::Choose))
                .class(theme::Button::Link),
        )
        .push_maybe(has.then(|| {
            button::text(fl!("edit-photo-remove"))
                .on_press(msg(Msg::Remove))
                .class(theme::Button::Link)
        }))
        .into()
}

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
                    .width(Length::Fixed(256.0))
                    .height(Length::Fixed(256.0)),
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
        .control(container(body).width(Length::Fixed(320.0)))
        .primary_action(
            button::suggested(fl!("crop-use")).on_press_maybe((!p.busy).then(|| msg(Msg::Use))),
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
                    return self.encode(p);
                }
                if let Some(s) = self.ed.session.as_mut() {
                    s.picture = Some(p);
                }
                Task::none()
            }
            Msg::Position(v) => {
                if let Some(p) = self.ed.session.as_mut().and_then(|s| s.picture.as_mut()) {
                    p.set_position(v);
                }
                Task::none()
            }
            Msg::Use => {
                let Some(p) = self.ed.session.as_mut().and_then(|s| s.picture.as_mut()) else {
                    return Task::none();
                };
                p.busy = true;
                let p = p.clone();
                self.encode(p)
            }
            Msg::Encoded(None) => {
                if let Some(s) = self.ed.session.as_mut() {
                    s.picture = None;
                }
                self.toast(fl!("edit-photo-unreadable"), 5)
            }
            Msg::Encoded(Some((bytes, mime))) => {
                let Some(s) = self.ed.session.as_mut() else {
                    return Task::none();
                };
                s.picture = None;
                let preview = picture::handle_of(&bytes);
                let was_pending = s.timer.pending();
                s.apply(Op::Photo(picture::replace((bytes, mime))), Instant::now());
                s.photo_preview = preview;
                if was_pending {
                    Task::none()
                } else {
                    self.draft_timer_pub()
                }
            }
            Msg::Cancel => {
                if let Some(s) = self.ed.session.as_mut() {
                    s.picture = None;
                }
                Task::none()
            }
            Msg::Remove => {
                let Some(s) = self.ed.session.as_mut() else {
                    return Task::none();
                };
                let was_pending = s.timer.pending();
                s.apply(Op::Photo(PhotoEdit::Remove), Instant::now());
                s.photo_preview = None;
                if was_pending {
                    Task::none()
                } else {
                    self.draft_timer_pub()
                }
            }
        }
    }

    fn encode(&self, p: Pending) -> Task<Message> {
        cosmic::task::future(async move {
            let out = tokio::task::spawn_blocking(move || picture::finish(&p.source, p.position))
                .await
                .ok()
                .flatten();
            msg(Msg::Encoded(out))
        })
    }
}
