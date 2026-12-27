//! Peak heap use of decoding and resizing, against the figures the `Limits` docs and
//! the CHANGELOG give. The output says nothing about it, so keeping more
//! than the rows being worked on would otherwise go unnoticed.
//!
//! An integration test because the counting allocator needs `unsafe`,
//! which the library forbids, and a process of its own. Keep it to one
//! `#[test]`: tests of one file run at the same time and would be counted
//! together.

use smallpeg::{
    AdobeTransform, Encoder, Sampling, decode_cmyk, decode_jpeg, resize_rgb, resize_rgb_linear,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(n: usize) {
    PEAK.fetch_max(CURRENT.fetch_add(n, Relaxed) + n, Relaxed);
}

// SAFETY: every call goes to `System` unchanged; only sizes are counted.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        grow(l.size());
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CURRENT.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        // The new block beside the old one, as when it has to move.
        grow(n);
        let q = unsafe { System.realloc(p, l, n) };
        CURRENT.fetch_sub(l.size(), Relaxed);
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Peak heap bytes per pixel while `f` runs, its result included and what
/// was already allocated left out.
fn peak_per_pixel<T>(pixels: u32, f: impl FnOnce() -> T) -> f64 {
    let before = CURRENT.load(Relaxed);
    PEAK.store(before, Relaxed);
    let result = f();
    let peak = PEAK.load(Relaxed) - before;
    drop(result);
    peak as f64 / pixels as f64
}

#[test]
fn decoding_and_resizing_stay_within_the_documented_memory() {
    // Whole MCUs at every sampling, and large enough that tables and row
    // buffers are a small part of the total.
    let (w, h) = (1024u32, 1024u32);
    let px = w * h;
    let samples: Vec<u8> = (0..px * 4)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let rgb = &samples[..px as usize * 3];
    let gray = &samples[..px as usize];

    let color = |s, p| {
        Encoder::new(85)
            .sampling(s)
            .progressive(p)
            .encode_rgb(rgb, w, h)
    };
    // The output's bytes per pixel, and what may come on top: the rows
    // being decoded, and the tables of each scan.
    let cases = [
        ("RGB 4:4:4", color(Sampling::S444, false), 3.0),
        ("RGB 4:2:0", color(Sampling::S420, false), 3.0),
        ("RGB 4:4:4 progressive", color(Sampling::S444, true), 3.0),
        ("RGB 4:2:0 progressive", color(Sampling::S420, true), 3.0),
        ("grayscale", Encoder::new(85).encode_gray(gray, w, h), 1.0),
    ];
    let mut measured: Vec<(&str, f64, f64)> = Vec::new();
    for (name, jpeg, output) in &cases {
        let peak = peak_per_pixel(px, || decode_jpeg(jpeg).expect(name));
        measured.push((name, peak, *output));
    }
    let cmyk = Encoder::new(85).encode_cmyk(&samples, w, h, Some(AdobeTransform::Cmyk));
    let peak = peak_per_pixel(px, || decode_cmyk(&cmyk).expect("CMYK"));
    measured.push(("CMYK", peak, 4.0));

    // Halving: 3/4 byte per source pixel for the result, and 13 filtered
    // rows. Holding the whole filtered image would take 6 more.
    let half = peak_per_pixel(px, || resize_rgb(rgb, w, h, w / 2, h / 2));
    measured.push(("resize", half, 0.75));
    let half = peak_per_pixel(px, || resize_rgb_linear(rgb, w, h, w / 2, h / 2));
    measured.push(("resize, linear", half, 0.75));

    for (name, peak, output) in measured {
        println!("{name}: {peak:.3} bytes per pixel, output {output}");
        // The lower bound catches an allocator that is not counting.
        assert!(
            peak >= output && peak < output + 0.25,
            "{name}: {peak:.3} bytes per pixel, output {output}"
        );
    }
}
