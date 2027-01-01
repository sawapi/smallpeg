//! `jxl_to_jpeg` may not panic, whatever the bytes, and a JPEG that
//! `jpeg_to_jxl` says can be rebuilt has to come back.
#![no_main]
use libfuzzer_sys::fuzz_target;
use smallpeg::{Error, JxlOptions, Limits, jpeg_to_jxl_with, jxl_to_jpeg_with};

fuzz_target!(|data: &[u8]| {
    let limits = Limits::default().max_pixels(1 << 18);
    let _ = jxl_to_jpeg_with(data, &limits);
    let options = JxlOptions::default().limits(limits).chroma_from_luma(data.len() % 2 == 0);
    if let Ok(jxl) = jpeg_to_jxl_with(data, &options)
        && jxl.reconstruction
    {
        match jxl_to_jpeg_with(&jxl.data, &limits) {
            Ok(back) => assert!(back == data),
            // (A sequential file that codes a component twice.)
            Err(e) => assert_eq!(e, Error::Unsupported),
        }
    }
});
