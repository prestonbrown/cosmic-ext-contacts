//! Contact photos: found in EDS's folders, decoded on worker threads at display size, cut to a circle, and kept
//! in a cache with a memory limit. Only the photos of visible rows are asked for. A web link is never fetched.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::{Arc, Condvar, Mutex};

use contacts_core::{Card, ContactId, Photo};
use cosmic::iced::Subscription;
use cosmic::widget::image::Handle;
use futures::StreamExt;
use futures::channel::mpsc;
use image::metadata::Orientation;
use image::{DynamicImage, GenericImageView, ImageDecoder, ImageReader, Limits, imageops};

/// The largest photo file read.
pub const MAX_FILE: usize = 16 * 1024 * 1024;
/// The decoded size limit for one photo, in pixels on a side.
pub(crate) const MAX_SIDE: u32 = 12_000;
/// The decoded size limit for one photo, in pixels in all.
pub(crate) const MAX_PIXELS: u64 = 50_000_000;
/// Pictures with more pixels than this decode one at a time.
const LARGE_PIXELS: u64 = 2_000_000;
/// The decoder's memory limit for one picture, in bytes.
pub(crate) const MAX_ALLOC: u64 = 256 * 1024 * 1024;
static LARGE_DECODE: Mutex<()> = Mutex::new(());
/// Bytes of decoded pictures kept for the rows.
pub const CACHE_BUDGET: usize = 24 * 1024 * 1024;

/// What the cache decides to load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub id: ContactId,
    /// Side in device pixels.
    pub px: u32,
}

struct Slot<H> {
    handle: H,
    bytes: usize,
    px: u32,
    stamp: u64,
}

/// Decoded pictures by contact, least recently wanted dropped first once over the budget.
pub struct Cache<H> {
    slots: HashMap<ContactId, Slot<H>>,
    /// Contacts whose photo could not be read or decoded; not tried again until the card changes.
    failed: HashSet<ContactId>,
    bytes: usize,
    budget: usize,
    clock: u64,
}

impl<H: Clone> Cache<H> {
    pub fn new(budget: usize) -> Self {
        Cache {
            slots: HashMap::new(),
            failed: HashSet::new(),
            bytes: 0,
            budget,
            clock: 0,
        }
    }

    pub fn get(&self, id: &ContactId) -> Option<&H> {
        self.slots.get(id).map(|s| &s.handle)
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// From the contacts in view that have a photo: marks the cached ones as in use and returns what is missing.
    /// A cached picture of another size counts as missing; one that failed to load does not.
    pub fn plan<'a>(
        &mut self,
        visible: impl IntoIterator<Item = &'a ContactId>,
        px: u32,
    ) -> Vec<Want> {
        self.clock += 1;
        let mut wants = Vec::new();
        for id in visible {
            if let Some(s) = self.slots.get_mut(id)
                && s.px == px
            {
                s.stamp = self.clock;
                continue;
            }
            if self.failed.contains(id) {
                continue;
            }
            wants.push(Want { id: id.clone(), px });
        }
        wants
    }

    /// A picture arrived. `None` marks the photo as unreadable. Evicts the oldest pictures over the budget, never
    /// the ones just planned for.
    pub fn store(&mut self, id: ContactId, px: u32, picture: Option<(H, usize)>) {
        match picture {
            Some((handle, bytes)) => {
                if let Some(old) = self.slots.remove(&id) {
                    self.bytes -= old.bytes;
                }
                self.bytes += bytes;
                self.slots.insert(
                    id,
                    Slot {
                        handle,
                        bytes,
                        px,
                        stamp: self.clock,
                    },
                );
                self.evict();
            }
            None => {
                self.failed.insert(id);
            }
        }
    }

    fn evict(&mut self) {
        while self.bytes > self.budget && self.slots.len() > 1 {
            let oldest = self
                .slots
                .iter()
                .filter(|(_, s)| s.stamp < self.clock)
                .min_by_key(|(_, s)| s.stamp)
                .map(|(id, _)| id.clone());
            let Some(id) = oldest else { break };
            if let Some(s) = self.slots.remove(&id) {
                self.bytes -= s.bytes;
            }
        }
    }

    /// The card changed or went away: its picture is stale.
    pub fn invalidate(&mut self, id: &ContactId) {
        if let Some(s) = self.slots.remove(id) {
            self.bytes -= s.bytes;
        }
        self.failed.remove(id);
    }
}

/// Where a photo's bytes come from.
pub enum Source {
    /// A location in a card: a file in EDS's folders, or a web link that is not fetched.
    Location(String),
    /// Image data inside the card.
    Embedded(Box<Card>),
}

impl Source {
    pub fn of(card: &Card) -> Option<Source> {
        match card.contact().photo.as_ref()? {
            Photo::Location(l) => Some(Source::Location(l.clone())),
            Photo::Embedded { .. } => Some(Source::Embedded(Box::new(card.clone()))),
        }
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Source::Location(l) => eds::read_photo(l, MAX_FILE).ok(),
            Source::Embedded(card) => card.photo_bytes().filter(|b| b.len() <= MAX_FILE),
        }
    }
}

/// Decodes image bytes to a `px` by `px` RGBA circle: the centered square of the picture, scaled down.
///
/// The size is read from the header first, so a picture over the pixel cap is never decoded. A large picture
/// holds `LARGE_DECODE` while it decodes, so large pictures decode one at a time whatever the thread count.
pub fn render(bytes: &[u8], px: u32) -> Option<Vec<u8>> {
    if px == 0 {
        return None;
    }
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return None;
    }
    let _one_at_a_time = (u64::from(w) * u64::from(h) > LARGE_PIXELS)
        .then(|| LARGE_DECODE.lock().unwrap_or_else(|e| e.into_inner()));
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    // The decoded buffer counts against the memory limit before it is allocated.
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    // Phone pictures are stored as the sensor saw them with the way to turn them in the EXIF block.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).ok()?;
    img.apply_orientation(orientation);
    let (w, h) = img.dimensions();
    let side = w.min(h);
    // The conversion to RGBA happens on the scaled picture, never on the full-size one.
    let square = img.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let small = imageops::thumbnail(&square, px, px);
    Some(circle(small, px))
}

/// Makes the corners transparent, with a soft edge.
pub(crate) fn circle(img: image::RgbaImage, px: u32) -> Vec<u8> {
    let c = px as f32 / 2.0;
    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for (x, y, p) in img.enumerate_pixels() {
        let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
        let a = ((c - d + 0.5).clamp(0.0, 1.0) * f32::from(p[3])) as u8;
        out.extend([p[0], p[1], p[2], a]);
    }
    out
}

/// A finished decode.
#[derive(Clone, Debug)]
pub struct Done {
    pub id: ContactId,
    pub px: u32,
    pub big: bool,
    pub handle: Option<Handle>,
    pub bytes: usize,
}

struct Job {
    id: ContactId,
    source: Source,
    px: u32,
    /// Identifies the picture's source, so a changed card is told from a repeated request.
    print: u64,
    /// For the big photo: which request this is.
    seq: u64,
}

impl Job {
    fn new(id: ContactId, source: Source, px: u32) -> Job {
        let print = source.print();
        Job {
            id,
            source,
            px,
            print,
            seq: 0,
        }
    }
}

#[derive(Default)]
struct Queue {
    big: Option<Job>,
    small: Vec<Job>,
    /// Rows being decoded, with the print of the source they decode.
    busy: HashMap<ContactId, u64>,
    /// A row asked for again with another source while its old picture decodes.
    again: HashMap<ContactId, Job>,
    /// The number of the latest big request.
    big_seq: u64,
}

impl Queue {
    /// Replaces the waiting rows. A row that is decoding is not queued twice, unless its source has changed.
    fn want(&mut self, jobs: Vec<(ContactId, Source, u32)>) {
        self.small.clear();
        for (id, source, px) in jobs.into_iter().rev() {
            let job = Job::new(id, source, px);
            match self.busy.get(&job.id) {
                Some(&print) if print == job.print => {}
                Some(_) => {
                    self.again.insert(job.id.clone(), job);
                }
                None => self.small.push(job),
            }
        }
    }

    fn want_big(&mut self, id: ContactId, source: Source, px: u32) {
        self.big_seq += 1;
        let mut job = Job::new(id, source, px);
        job.seq = self.big_seq;
        self.big = Some(job);
    }

    fn take(&mut self) -> Option<(Job, bool)> {
        if let Some(j) = self.big.take() {
            return Some((j, true));
        }
        let j = self.small.pop()?;
        self.busy.insert(j.id.clone(), j.print);
        Some((j, false))
    }

    /// A job ended. Returns whether its picture is still wanted; a row whose source changed meanwhile is queued
    /// again and its old picture dropped, and a big picture that a later request replaced is dropped.
    fn finish(&mut self, job: &Job, big: bool) -> bool {
        if big {
            return job.seq == self.big_seq;
        }
        self.busy.remove(&job.id);
        match self.again.remove(&job.id) {
            Some(next) => {
                self.small.push(next);
                false
            }
            None => true,
        }
    }
}

impl Source {
    fn print(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match self {
            Source::Location(l) => l.hash(&mut h),
            Source::Embedded(card) => card.bytes().hash(&mut h),
        }
        h.finish()
    }
}

/// Runs `f`; a panic inside it becomes `None`, so one bad picture does not end its thread.
fn guarded<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .ok()
        .flatten()
}

/// The decoding threads and their queue.
pub struct Loader(Arc<(Mutex<Queue>, Condvar)>);

static RESULTS: Mutex<Option<mpsc::UnboundedReceiver<Vec<Done>>>> = Mutex::new(None);

impl Loader {
    pub fn start(threads: usize) -> Loader {
        let (tx, rx) = mpsc::unbounded();
        *RESULTS.lock().expect("results lock") = Some(rx);
        let q = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for n in 0..threads {
            let (q, tx) = (q.clone(), tx.clone());
            std::thread::Builder::new()
                .name(format!("photo-{n}"))
                .spawn(move || {
                    loop {
                        let (job, big) = {
                            let mut g = q.0.lock().expect("queue lock");
                            loop {
                                if let Some(taken) = g.take() {
                                    break taken;
                                }
                                g = q.1.wait(g).expect("queue wait");
                            }
                        };
                        let picture = guarded(|| {
                            let rgba = render(&job.source.bytes()?, job.px)?;
                            let n = rgba.len();
                            Some((Handle::from_rgba(job.px, job.px, rgba), n))
                        });
                        let (handle, bytes) = match picture {
                            Some((h, n)) => (Some(h), n),
                            None => (None, 0),
                        };
                        let wanted = {
                            let mut g = q.0.lock().expect("queue lock");
                            let wanted = g.finish(&job, big);
                            if !g.small.is_empty() {
                                q.1.notify_one();
                            }
                            wanted
                        };
                        if wanted {
                            let _ = tx.unbounded_send(vec![Done {
                                id: job.id,
                                px: job.px,
                                big,
                                handle,
                                bytes,
                            }]);
                        }
                    }
                })
                .expect("a photo thread starts");
        }
        Loader(q)
    }

    /// Replaces the waiting rows: rows that have scrolled away are not decoded.
    pub fn want(&self, jobs: Vec<(ContactId, Source, u32)>) {
        let mut g = self.0.0.lock().expect("queue lock");
        g.want(jobs);
        if !g.small.is_empty() {
            self.0.1.notify_all();
        }
    }

    /// The photo for the card; it replaces any big photo still waiting or decoding.
    pub fn want_big(&self, id: ContactId, source: Source, px: u32) {
        self.0
            .0
            .lock()
            .expect("queue lock")
            .want_big(id, source, px);
        self.0.1.notify_one();
    }
}

pub fn results() -> Subscription<Vec<Done>> {
    Subscription::run_with(1u8, |_| {
        let rx = RESULTS
            .lock()
            .expect("results lock")
            .take()
            .expect("the loader started");
        rx.map(|v| v)
    })
}

/// Pictures for tests.
#[cfg(test)]
pub(crate) mod test_images {
    /// A 60 x 20 picture, left half red and right half blue, with the EXIF orientation `orientation`.
    pub fn jpeg_with_orientation(orientation: u8) -> Vec<u8> {
        use image::ImageEncoder;
        let img = image::RgbImage::from_fn(60, 20, |x, _| {
            if x < 30 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        // A TIFF block with one entry: tag 0x0112 (orientation), type short, count 1.
        let exif = vec![
            b'I',
            b'I',
            42,
            0,
            8,
            0,
            0,
            0,
            1,
            0,
            0x12,
            0x01,
            3,
            0,
            1,
            0,
            0,
            0,
            orientation,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
        enc.set_exif_metadata(exif).unwrap();
        enc.write_image(img.as_raw(), 60, 20, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> ContactId {
        ContactId::new("b", &format!("u{n}"))
    }

    fn ids(r: std::ops::Range<u32>) -> Vec<ContactId> {
        r.map(id).collect()
    }

    #[test]
    fn plan_asks_only_for_what_is_missing() {
        let mut c: Cache<u8> = Cache::new(1000);
        let v = ids(0..3);
        let w = c.plan(&v, 72);
        assert_eq!(w.iter().map(|w| w.id.clone()).collect::<Vec<_>>(), v);
        c.store(id(0), 72, Some((1, 100)));
        let w = c.plan(&v, 72);
        assert_eq!(
            w.iter().map(|w| w.id.clone()).collect::<Vec<_>>(),
            ids(1..3)
        );
        assert_eq!(c.get(&id(0)), Some(&1));
        assert_eq!(c.get(&id(1)), None);
    }

    #[test]
    fn a_picture_of_another_size_is_loaded_again() {
        let mut c: Cache<u8> = Cache::new(1000);
        let v = ids(0..1);
        c.plan(&v, 36);
        c.store(id(0), 36, Some((1, 100)));
        let w = c.plan(&v, 72);
        assert_eq!(w, vec![Want { id: id(0), px: 72 }]);
        c.store(id(0), 72, Some((2, 300)));
        assert_eq!(c.bytes(), 300);
        assert_eq!(c.get(&id(0)), Some(&2));
    }

    #[test]
    fn a_failed_photo_is_not_retried_until_the_card_changes() {
        let mut c: Cache<u8> = Cache::new(1000);
        let v = ids(0..1);
        c.plan(&v, 72);
        c.store(id(0), 72, None);
        assert!(c.plan(&v, 72).is_empty());
        c.invalidate(&id(0));
        assert_eq!(c.plan(&v, 72).len(), 1);
    }

    #[test]
    fn the_memory_limit_drops_the_oldest_pictures_that_are_out_of_view() {
        let mut c: Cache<u8> = Cache::new(250);
        for n in 0..3 {
            let v = ids(n..n + 1);
            c.plan(&v, 72);
            c.store(id(n), 72, Some((n as u8, 100)));
        }
        // 300 bytes held against a budget of 250: the oldest, contact 0, goes.
        assert_eq!(c.bytes(), 200);
        assert_eq!(c.get(&id(0)), None);
        assert!(c.get(&id(1)).is_some() && c.get(&id(2)).is_some());
    }

    #[test]
    fn pictures_in_view_are_never_dropped_for_the_limit() {
        let mut c: Cache<u8> = Cache::new(150);
        let v = ids(0..3);
        c.plan(&v, 72);
        for n in 0..3 {
            c.store(id(n), 72, Some((n as u8, 100)));
        }
        assert_eq!(c.len(), 3);
        assert_eq!(c.bytes(), 300);
        // Scrolling on frees them.
        let v = ids(5..6);
        c.plan(&v, 72);
        c.store(id(5), 72, Some((5, 100)));
        assert_eq!(c.len(), 1);
        assert!(c.bytes() <= 150);
    }

    #[test]
    fn invalidate_frees_the_bytes() {
        let mut c: Cache<u8> = Cache::new(1000);
        c.plan(&ids(0..1), 72);
        c.store(id(0), 72, Some((1, 100)));
        c.invalidate(&id(0));
        assert_eq!(c.bytes(), 0);
        assert!(c.is_empty());
    }

    fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn render_makes_a_square_circle_of_the_asked_size() {
        let out = render(&png(200, 100, [200, 10, 10]), 40).unwrap();
        assert_eq!(out.len(), 40 * 40 * 4);
        let px = |x: usize, y: usize| &out[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
        // Center: the picture's color, opaque. Corner: transparent.
        assert_eq!(px(20, 20), [200, 10, 10, 255]);
        assert_eq!(px(0, 0)[3], 0);
        assert_eq!(px(39, 39)[3], 0);
    }

    #[test]
    fn render_refuses_what_is_not_an_image_and_absurd_sizes() {
        assert!(render(b"not an image", 40).is_none());
        assert!(render(&[], 40).is_none());
        assert!(render(&png(8, 8, [1, 2, 3]), 0).is_none());
    }

    #[test]
    fn the_side_limit_is_exact() {
        let wide = |w| {
            let img = image::GrayImage::new(w, 1);
            let mut out = Vec::new();
            img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        assert!(render(&wide(MAX_SIDE), 8).is_some());
        assert!(render(&wide(MAX_SIDE + 1), 8).is_none());
    }

    #[test]
    fn a_picture_whose_decoded_size_passes_the_memory_limit_is_refused() {
        // 16 bits a channel, 4 channels: 8 bytes a pixel, 288 MB for 6000 x 6000, which is under the pixel cap.
        let img = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::new(6000, 6000);
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        assert!(out.len() < MAX_FILE);
        assert!(render(&out, 8).is_none());
    }

    #[test]
    fn an_embedded_picture_over_the_file_limit_is_not_read() {
        let card = |n: usize| {
            let data = "A".repeat(n / 3 * 4);
            Card::parse(&format!(
                "BEGIN:VCARD\r\nFN:Ann Test\r\nPHOTO;ENCODING=b;TYPE=PNG:{data}\r\nEND:VCARD\r\n"
            ))
        };
        let small = Source::of(&card(MAX_FILE - 1)).unwrap().bytes();
        assert_eq!(small.map(|b| b.len()), Some(MAX_FILE - 1));
        let over = Source::of(&card(MAX_FILE + 2)).unwrap().bytes();
        assert!(over.is_none());
    }

    fn loc(n: u32, what: &str) -> (ContactId, Source, u32) {
        (id(n), Source::Location(what.into()), 72)
    }

    #[test]
    fn a_repeated_request_for_a_decoding_row_is_not_queued_twice() {
        let mut q = Queue::default();
        q.want(vec![loc(1, "a")]);
        let (job, big) = q.take().unwrap();
        assert!(!big);
        q.want(vec![loc(1, "a")]);
        assert!(q.small.is_empty() && q.again.is_empty());
        assert!(q.finish(&job, false));
        assert!(q.small.is_empty());
    }

    #[test]
    fn a_changed_source_is_decoded_again_and_the_old_picture_dropped() {
        let mut q = Queue::default();
        q.want(vec![loc(1, "old")]);
        let (job, _) = q.take().unwrap();
        q.want(vec![loc(1, "new")]);
        assert!(q.small.is_empty());
        assert!(!q.finish(&job, false));
        let (next, _) = q.take().unwrap();
        assert_eq!(next.print, Source::Location("new".into()).print());
        assert!(q.finish(&next, false));
    }

    #[test]
    fn rows_go_out_in_the_order_asked() {
        let mut q = Queue::default();
        q.want(vec![loc(1, "a"), loc(2, "b"), loc(3, "c")]);
        let order: Vec<_> = std::iter::from_fn(|| q.take().map(|(j, _)| j.id)).collect();
        assert_eq!(order, ids(1..4));
    }

    #[test]
    fn a_big_picture_replaced_while_decoding_is_dropped() {
        let mut q = Queue::default();
        q.want_big(id(1), Source::Location("a".into()), 300);
        let (first, big) = q.take().unwrap();
        assert!(big);
        q.want_big(id(2), Source::Location("b".into()), 300);
        let (second, _) = q.take().unwrap();
        // The second finishes first, then the first: only the second is kept.
        assert!(q.finish(&second, true));
        assert!(!q.finish(&first, true));
    }

    #[test]
    fn a_panic_in_a_decoder_is_a_failed_picture() {
        std::panic::set_hook(Box::new(|_| {}));
        let r: Option<u8> = guarded(|| panic!("decoder"));
        let _ = std::panic::take_hook();
        assert!(r.is_none());
        assert_eq!(guarded(|| Some(3)), Some(3));
    }

    #[test]
    fn a_picture_is_turned_by_its_exif_orientation() {
        let px = 40;
        let at = |out: &[u8], x: usize, y: usize| {
            let i = (y * px + x) * 4;
            [out[i], out[i + 1], out[i + 2]]
        };
        let upright = render(&test_images::jpeg_with_orientation(1), px as u32).unwrap();
        // Left red, right blue: the middle column is one color from top to bottom.
        assert_eq!(at(&upright, 20, 10)[0] > 200, at(&upright, 20, 30)[0] > 200);
        // Rotated a quarter turn clockwise, the red half is on top.
        let turned = render(&test_images::jpeg_with_orientation(6), px as u32).unwrap();
        let (top, bottom) = (at(&turned, 20, 10), at(&turned, 20, 30));
        assert!(top[0] > 200 && top[2] < 60, "{top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "{bottom:?}");
    }
}
