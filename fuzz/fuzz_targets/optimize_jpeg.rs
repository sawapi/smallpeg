//! Coverage-guided fuzz of the hostile-input surface: no entry point that
//! takes JPEG bytes may panic, whatever the bytes, and the lossless ones
//! must keep the pixels and the color profile. Start it from `seeds/`: random bytes rarely get
//! past the headers.
#![no_main]
use libfuzzer_sys::fuzz_target;
use smallpeg::{Error, Limits};

/// Decoded pixels: gray or RGB, or the four stored channels.
fn pixels(data: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let rgb = smallpeg::decode_jpeg_with(data, limits).map(|i| i.pixels);
    rgb.or_else(|_| smallpeg::decode_cmyk_with(data, limits).map(|i| i.pixels))
}

fuzz_target!(|data: &[u8]| {
    let _ = smallpeg::jpeg_info(data);
    // A pixel budget keeps single runs fast and well inside the fuzzer's
    // memory limit.
    let limits = Limits::default().max_pixels(1 << 18);
    let before = pixels(data, &limits).ok();
    let icc = smallpeg::jpeg_icc_profile(data);
    if let Some(icc) = &icc {
        let j = smallpeg::Encoder::new(80)
            .icc_profile(icc)
            .encode_gray(&[90], 1, 1);
        assert!(smallpeg::jpeg_icc_profile(&j).as_ref() == Some(icc));
    }
    let stripped = smallpeg::strip_metadata(data);
    let optimized = smallpeg::optimize_jpeg_with(data, &limits);
    let baseline = smallpeg::optimize_jpeg_baseline_with(data, &limits);
    assert_eq!(optimized.as_ref().err(), baseline.as_ref().err());
    // (A file without quantization tables can be re-coded, not decoded.)
    for out in [stripped, optimized, baseline].into_iter().flatten() {
        assert!(pixels(&out, &limits).ok() == before, "pixels changed");
        assert!(smallpeg::jpeg_icc_profile(&out) == icc, "profile changed");
    }
    // Turned output must itself be a JPEG the parser accepts.
    if let Ok(up) = smallpeg::upright_jpeg_with(data, &limits) {
        assert!(smallpeg::optimize_jpeg_with(&up, &limits).is_ok());
        assert!(smallpeg::jpeg_icc_profile(&up) == icc, "profile changed");
    }
});
