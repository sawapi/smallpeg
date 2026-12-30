//! wasm-bindgen bindings behind the npm package. They are an internal
//! layer: the package's TypeScript API (npm/src) is what users call, and
//! it converts these results into plain JavaScript values.
//!
//! Every entry point still validates its arguments and reports a mismatch
//! as a JavaScript `Error` instead of letting the library's assertions trap
//! the WebAssembly instance. Functions that take untrusted JPEG bytes
//! return `undefined` for input they cannot handle; `why_not` gives the
//! reason the Rust API has.
//!
//! The crate builds two WebAssembly modules, so that code only one entry
//! point needs is not loaded by the others: the default build is the main
//! API (`smallpeg`, `smallpeg/web`, `smallpeg/worker`), and the build with
//! the `jxl` feature holds only the JPEG XL functions (`smallpeg/jxl`).

#[cfg(not(feature = "jxl"))]
mod api;
#[cfg(feature = "jxl")]
mod jxl;

/// Why a file was refused, as its place in `REASONS` in npm/src/core.mts, or
/// 0 if it was not.
fn reason(refused: Option<smallpeg::Error>) -> u8 {
    use smallpeg::Error;
    match refused {
        None => 0,
        Some(Error::NotJpeg) => 1,
        Some(Error::Damaged) => 2,
        Some(Error::TooLarge) => 4,
        // Unsupported, and any reason added without a name here.
        Some(_) => 3,
    }
}
