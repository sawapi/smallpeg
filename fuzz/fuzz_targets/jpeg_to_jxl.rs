//! `jpeg_to_jxl` may not panic, whatever the bytes, and whether it takes a
//! file may not depend on the reconstruction data being asked for.
#![no_main]
use libfuzzer_sys::fuzz_target;
use smallpeg::{JxlOptions, Limits, jpeg_to_jxl_with};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default().max_pixels(1 << 18);
    let options = JxlOptions::default().limits(limits);
    let with = jpeg_to_jxl_with(data, &options);
    let without = jpeg_to_jxl_with(data, &options.reconstruction(false));
    assert_eq!(with.is_some(), without.is_some());
    assert!(without.is_none_or(|o| !o.reconstruction));
});
