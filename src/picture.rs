//! Choosing, cropping and shrinking a contact's picture.
//!
//! Decoding and encoding run on a blocking thread; the window only holds a small preview.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use contacts_core::PhotoEdit;
use cosmic::widget::image::Handle;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageFormat, imageops::FilterType};

/// The side of a saved picture. A smaller picture is kept as it is.
pub const SAVED_PX: u32 = 720;
use crate::photos::circle;

/// The side of the preview of the chosen square.
const PREVIEW_PX: u32 = 256;
/// The shorter side of the picture kept for cropping, and the longer one.
const KEEP_SHORT: u32 = 1024;
const KEEP_LONG: u32 = 4096;
/// The largest file that is read.
const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Msg {
    /// Open the file chooser.
    Choose,
    /// The chooser gave a file, or the person cancelled.
    Picked(Option<PathBuf>),
    /// The file was read and decoded, or could not be.
    Decoded(Option<Arc<DynamicImage>>),
    /// The square moved along the longer side: 0 to 1.
    Position(f32),
    /// The square moved by this much, from an arrow key.
    Nudge(f32),
    /// Use the chosen square.
    Use,
    /// The square was cut, shrunk and encoded.
    /// The number of the job that was asked for, and its picture.
    Encoded(u64, Option<(Vec<u8>, String)>),
    Cancel,
    Remove,
}

/// A picture being cropped.
#[derive(Clone, Debug)]
pub struct Pending {
    pub source: Arc<DynamicImage>,
    pub position: f32,
    pub preview: Handle,
    pub busy: bool,
}

impl Pending {
    pub fn new(source: Arc<DynamicImage>) -> Pending {
        let position = 0.5;
        Pending {
            preview: preview(&source, position),
            source,
            position,
            busy: false,
        }
    }

    pub fn is_square(&self) -> bool {
        let (w, h) = self.source.dimensions();
        w == h
    }

    pub fn set_position(&mut self, p: f32) {
        self.position = p.clamp(0.0, 1.0);
        self.preview = preview(&self.source, self.position);
    }
}

/// The square of `(w, h)` at `position` (0 to 1) along the longer side: `(x, y, side)`.
pub fn square(w: u32, h: u32, position: f32) -> (u32, u32, u32) {
    let side = w.min(h);
    let p = position.clamp(0.0, 1.0);
    let slack = (w.max(h) - side) as f32;
    let at = (slack * p).round() as u32;
    if w >= h { (at, 0, side) } else { (0, at, side) }
}

fn cut(img: &DynamicImage, position: f32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let (x, y, side) = square(w, h, position);
    img.crop_imm(x, y, side, side)
}

fn preview(img: &DynamicImage, position: f32) -> Handle {
    let small = cut(img, position)
        .resize_exact(PREVIEW_PX, PREVIEW_PX, FilterType::Triangle)
        .to_rgba8();
    // Round, as the picture is shown everywhere. The corners are cut in the pixels, so it stays a circle at any
    // display scale.
    Handle::from_rgba(PREVIEW_PX, PREVIEW_PX, circle(small, PREVIEW_PX))
}

/// Reads and decodes a picture file, shrunk so that cropping stays sharp without holding a huge bitmap.
pub fn decode_file(path: &std::path::Path) -> Option<DynamicImage> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    decode(&bytes)
}

pub fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    // Phone pictures are stored as the sensor saw them, with the way to turn them in the EXIF block.
    use crate::photos::{MAX_ALLOC, MAX_PIXELS, MAX_SIDE};
    // The size comes from the header first: a picture over the caps is never decoded.
    let (w, h) = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    // The decoded buffer counts against the memory limit before it is allocated.
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let (w, h) = img.dimensions();
    let short = w.min(h);
    let long = w.max(h);
    let scale = (KEEP_SHORT as f32 / short as f32)
        .min(KEEP_LONG as f32 / long as f32)
        .min(1.0);
    if scale < 1.0 {
        let nw = ((w as f32 * scale).round() as u32).max(1);
        let nh = ((h as f32 * scale).round() as u32).max(1);
        return Some(img.resize_exact(nw, nh, FilterType::Triangle));
    }
    Some(img)
}

/// Cuts the square, shrinks it to at most `SAVED_PX`, and encodes it: PNG when it has transparency, else JPEG.
pub fn finish(img: &DynamicImage, position: f32) -> Option<(Vec<u8>, String)> {
    let mut sq = cut(img, position);
    if sq.width() > SAVED_PX {
        sq = sq.resize_exact(SAVED_PX, SAVED_PX, FilterType::CatmullRom);
    }
    let mut out = Cursor::new(Vec::new());
    if sq.color().has_alpha() {
        sq.write_to(&mut out, ImageFormat::Png).ok()?;
        Some((out.into_inner(), "image/png".into()))
    } else {
        let rgb = DynamicImage::ImageRgb8(sq.to_rgb8());
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
        rgb.write_with_encoder(enc).ok()?;
        Some((out.into_inner(), "image/jpeg".into()))
    }
}

/// The edit that puts the encoded picture on the card.
pub fn replace((bytes, mime): (Vec<u8>, String)) -> PhotoEdit {
    PhotoEdit::Replace { bytes, mime }
}

/// A small handle for showing encoded picture bytes.
pub fn handle_of(bytes: &[u8]) -> Option<Handle> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img
        .resize_exact(PREVIEW_PX, PREVIEW_PX, FilterType::Triangle)
        .to_rgba8();
    Some(Handle::from_rgba(
        PREVIEW_PX,
        PREVIEW_PX,
        crate::photos::circle(small, PREVIEW_PX),
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_preview_is_cut_round_in_its_pixels() {
        let white = image::RgbaImage::from_pixel(600, 300, image::Rgba([255; 4]));
        let Handle::Rgba { pixels, .. } = preview(&DynamicImage::ImageRgba8(white), 0.5) else {
            panic!("the preview is not pixels");
        };
        let alpha = |x: u32, y: u32| pixels[((y * PREVIEW_PX + x) * 4 + 3) as usize];
        assert_eq!(alpha(4, 4), 0);
        assert_eq!(alpha(PREVIEW_PX / 2, PREVIEW_PX / 2), 255);
    }

    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    #[test]
    fn the_chosen_picture_shows_round_in_the_form() {
        let mut out = Cursor::new(Vec::new());
        RgbaImage::from_pixel(300, 300, Rgba([255; 4]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        let Some(Handle::Rgba { pixels, width, .. }) = handle_of(out.get_ref()) else {
            panic!("no preview pixels");
        };
        let alpha = |x: u32, y: u32| pixels[((y * width + x) * 4 + 3) as usize];
        assert_eq!(alpha(4, 4), 0);
        assert_eq!(alpha(width / 2, width / 2), 255);
    }

    #[test]
    fn a_picture_over_the_pixel_cap_is_not_decoded() {
        let mut out = Cursor::new(Vec::new());
        RgbImage::new(13_000, 4)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        assert!(decode(out.get_ref()).is_none());
        let mut small = Cursor::new(Vec::new());
        RgbImage::new(30, 20)
            .write_to(&mut small, ImageFormat::Png)
            .unwrap();
        assert_eq!(decode(small.get_ref()).unwrap().dimensions(), (30, 20));
    }

    #[test]
    fn the_square_slides_along_the_longer_side() {
        assert_eq!(square(400, 200, 0.0), (0, 0, 200));
        assert_eq!(square(400, 200, 0.5), (100, 0, 200));
        assert_eq!(square(400, 200, 1.0), (200, 0, 200));
        assert_eq!(square(200, 500, 1.0), (0, 300, 200));
        assert_eq!(square(300, 300, 0.7), (0, 0, 300));
        assert_eq!(
            square(400, 200, 9.0),
            (200, 0, 200),
            "out of range stays inside"
        );
    }

    /// Left half red, right half blue.
    fn two_tone(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        }))
    }

    #[test]
    fn the_chosen_square_decides_which_part_is_kept() {
        let img = two_tone(400, 100);
        let (bytes, mime) = finish(&img, 0.0).unwrap();
        assert_eq!(mime, "image/jpeg");
        let out = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(out.dimensions(), (100, 100));
        let p = out.get_pixel(50, 50);
        assert!(p[0] > 200 && p[2] < 60, "left end is red: {p:?}");
        let (bytes, _) = finish(&img, 1.0).unwrap();
        let out = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let p = out.get_pixel(50, 50);
        assert!(p[2] > 200 && p[0] < 60, "right end is blue: {p:?}");
    }

    #[test]
    fn a_large_picture_is_scaled_down_and_a_small_one_is_not_scaled_up() {
        let big = two_tone(2000, 1500);
        let (bytes, _) = finish(&big, 0.5).unwrap();
        let out = image::load_from_memory(&bytes).unwrap();
        assert_eq!(out.dimensions(), (SAVED_PX, SAVED_PX));
        assert!(bytes.len() < 100_000, "{} bytes", bytes.len());
        let small = two_tone(120, 120);
        let (bytes, _) = finish(&small, 0.5).unwrap();
        assert_eq!(
            image::load_from_memory(&bytes).unwrap().dimensions(),
            (120, 120)
        );
    }

    #[test]
    fn transparency_keeps_a_png() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 64, |x, _| {
            Rgba([10, 20, 30, if x < 32 { 0 } else { 255 }])
        }));
        let (bytes, mime) = finish(&img, 0.5).unwrap();
        assert_eq!(mime, "image/png");
        let out = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(out.get_pixel(5, 5)[3], 0);
        assert_eq!(out.get_pixel(60, 5)[3], 255);
    }

    #[test]
    fn a_phone_picture_is_decoded_the_way_up_it_was_taken() {
        // 60 x 20, red left and blue right, with the sensor turned a quarter: upright it is 20 x 60, red on top.
        let img = decode(&crate::photos::test_images::jpeg_with_orientation(6)).unwrap();
        assert_eq!(img.dimensions(), (20, 60));
        let rgb = img.to_rgb8();
        let (top, bottom) = (rgb.get_pixel(10, 10), rgb.get_pixel(10, 50));
        assert!(top[0] > 200 && top[2] < 60, "{top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");
    }

    #[test]
    fn decoding_keeps_the_shape_and_caps_the_size() {
        let wide = two_tone(6000, 1500);
        let mut buf = Cursor::new(Vec::new());
        wide.write_to(&mut buf, ImageFormat::Png).unwrap();
        let img = decode(buf.get_ref()).unwrap();
        let (w, h) = img.dimensions();
        assert!(w <= KEEP_LONG && h <= KEEP_SHORT, "{w}x{h}");
        assert_eq!(w / h, 4);
        assert!(decode(b"not a picture").is_none());
    }
}
