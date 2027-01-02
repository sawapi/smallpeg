//! The `smallpeg/from-jxl` entry point: the JPEG back from a JPEG XL file
//! that `smallpeg/jxl` made.

use wasm_bindgen::prelude::*;

/// The original JPEG, or `undefined` for a file it cannot be had from.
// The default limit of 100 megapixels stands, as in the other direction.
#[wasm_bindgen]
pub fn from_jxl(jxl: &[u8]) -> Option<Vec<u8>> {
    smallpeg::jxl_to_jpeg(jxl).ok()
}

/// Why `from_jxl` refuses a file (see `reason`), or 0 if it takes it.
#[wasm_bindgen]
pub fn why_not(jxl: &[u8]) -> u8 {
    crate::reason(smallpeg::jxl_to_jpeg(jxl).err())
}
