//! Large pictures decoded side by side must not add up to gigabytes (the goal is under 250 MB for four 4000 x 4000
//! pictures; one decoded picture of that size is 48 MB, so one at a time measured 91 MB, four at once 364 MB). This file holds one test so the process's
//! peak memory belongs to it alone.
use std::io::Cursor;
use std::time::Instant;

use cosmic_ext_contacts::photos::render;

fn peak_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    let l = s.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    l.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// Lets the peak start from the current use.
fn reset_peak() {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}

fn color_png(side: u32, seed: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(side, side, |x, y| {
        let v = ((x * 7 + y * 3 + seed) / 16 % 256) as u8;
        image::Rgb([v, v / 2, 255 - v])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

#[test]
fn four_large_pictures_at_once_stay_under_250_mb() {
    let pictures: Vec<Vec<u8>> = (0..4).map(|n| color_png(4000, n)).collect();
    reset_peak();
    let base = peak_kb();
    let start = Instant::now();
    std::thread::scope(|s| {
        for p in &pictures {
            s.spawn(|| {
                let out = render(p, 72).expect("decodes");
                assert_eq!(out.len(), 72 * 72 * 4);
            });
        }
    });
    let grew_mb = (peak_kb() - base) / 1024;
    eprintln!("peak growth {grew_mb} MB in {:?}", start.elapsed());
    assert!(grew_mb < 250, "grew {grew_mb} MB");
}

#[test]
fn a_picture_over_the_pixel_cap_is_refused_from_its_header() {
    // 8000 x 8000 is 64 million pixels, over the 50 million cap.
    let big = {
        let img = image::GrayImage::new(8000, 8000);
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    };
    reset_peak();
    let base = peak_kb();
    assert!(render(&big, 72).is_none());
    let grew_mb = (peak_kb() - base) / 1024;
    assert!(grew_mb < 50, "refusing grew {grew_mb} MB");
}
