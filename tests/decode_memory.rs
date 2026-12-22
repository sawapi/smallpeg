//! Peak heap use of decoding, against the figures the `Limits` docs and
//! the CHANGELOG give. The output says nothing about it, so holding on to
//! the coefficients for longer would otherwise go unnoticed.
//!
//! An integration test because the counting allocator needs `unsafe`,
//! which the library forbids, and a process of its own. Keep it to one
//! `#[test]`: tests of one file run at the same time and would be counted
//! together.

use smallpeg::{AdobeTransform, Encoder, Sampling, decode_cmyk, decode_jpeg};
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
fn decoding_stays_within_the_documented_memory() {
    // Whole MCUs at every sampling, and large enough that tables and row
    // buffers are a small part of the total.
    let (w, h) = (1024u32, 1024u32);
    let px = w * h;
    let samples: Vec<u8> = (0..px * 4)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let rgb = &samples[..px as usize * 3];
    let gray = &samples[..px as usize];

    let color = |s| Encoder::new(85).sampling(s).encode_rgb(rgb, w, h);
    let cases = [
        ("RGB 4:4:4", color(Sampling::S444), 7.0),
        ("RGB 4:2:0", color(Sampling::S420), 4.5),
        ("grayscale", Encoder::new(85).encode_gray(gray, w, h), 3.0),
    ];
    let mut measured: Vec<(&str, f64, f64)> = Vec::new();
    for (name, jpeg, documented) in &cases {
        let peak = peak_per_pixel(px, || decode_jpeg(jpeg).expect(name));
        measured.push((name, peak, *documented));
    }
    let cmyk = Encoder::new(85).encode_cmyk(&samples, w, h, Some(AdobeTransform::Cmyk));
    let peak = peak_per_pixel(px, || decode_cmyk(&cmyk).expect("CMYK"));
    measured.push(("CMYK", peak, 9.0));

    for (name, peak, documented) in measured {
        println!("{name}: {peak:.3} bytes per pixel, documented {documented}");
        // The lower bound catches an allocator that is not counting.
        assert!(
            peak > documented * 0.5 && peak < documented + 0.2,
            "{name}: {peak:.3} bytes per pixel, documented as {documented}"
        );
    }
}
