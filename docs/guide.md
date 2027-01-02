# Guide

Common tasks with the Rust API. Every function is documented on
[docs.rs](https://docs.rs/smallpeg); the JavaScript equivalents are in
[npm-api.md](npm-api.md).

## Encoding

```rust
use smallpeg::{Encoder, QuantPreset, Sampling};

let jpeg = Encoder::new(85)                // quality 1..=100
    .sampling(Sampling::S420)              // or S444: full-resolution chroma
    .quant_preset(QuantPreset::Photo)      // default
    .progressive(true)                     // default; the smaller of progressive and
                                           // baseline is kept
    .encode_rgb(&rgb, width, height);

let gray = Encoder::new(85).encode_gray(&luma, width, height);
```

For screenshots, charts and colored text at quality 80 and up, try
`Sampling::S444`
([why](encoder.md#chroma-subsampling)). Pass gray images to `encode_gray`,
not as RGB with three equal values.

`encode_rgb` takes `width * height * 3` bytes, `encode_gray` one byte per
pixel. A buffer whose length does not match, or a width or height of 0 or
above 65535, panics.

## Resizing and cropping

Reducing before encoding is usually the biggest saving. `fit_within`
computes the largest size inside a box, keeping the aspect ratio and never
enlarging.

```rust
// Crop, then reduce to fit 1600x1600.
let rect = smallpeg::CropRect { x: 100, y: 50, width: 3000, height: 2000 };
if let Some(cut) = smallpeg::crop(&rgb, width, height, 3, rect) {
    let (w, h) = smallpeg::fit_within(rect.width, rect.height, 1600, 1600);
    let small = smallpeg::resize_rgb_linear(&cut, rect.width, rect.height, w, h);
    let jpeg = smallpeg::Encoder::new(80).encode_rgb(&small, w, h);
}
```

Resizing uses a Lanczos3 filter: `resize_rgb`, `resize_gray` and
`resize_cmyk`. The `_linear` variants (`resize_rgb_linear`,
`resize_gray_linear`) filter in linear light, which keeps fine light and
dark detail, such as text or foliage, from darkening when reduced. They
assume sRGB input.

## Orientation

Phone photos are usually stored sideways with an EXIF orientation that
tells viewers how to turn them. `upright_jpeg` turns the JPEG itself
without decoding it to pixels, so there is no loss of quality, and sets the tag to
1, for viewers that ignore EXIF:

```rust
if let Ok(up) = smallpeg::upright_jpeg(&jpeg) {
    // same pixels, upright; the entropy coding is optimized too
}
```

The result may be progressive; `optimize_jpeg_baseline` on it gives
baseline output, also without loss.

It moves whole blocks of the compressed image, so an axis it mirrors must
be a whole number of MCUs (8 or 16 pixels in most files). Otherwise the
last partial row or column (up to 15 pixels in most files) is cut off: a
5712 x 4284 photo with orientation 6 comes out 4272 x 5712. An image
smaller than one MCU on such an axis is refused (`Error::Unsupported`).

Turning drops anything after the end of the image, such as the HDR gain
map or video some phones append, since it would no longer match. Keep the
original if you need it. The EXIF thumbnail is left out as well, as it
would show the image the way it lay before.

Decoders return pixels as stored. To turn decoded pixels instead:

```rust
if let (Ok(info), Ok(img)) = (smallpeg::jpeg_info(&jpeg), smallpeg::decode_jpeg(&jpeg)) {
    let (pixels, w, h) = smallpeg::apply_orientation(
        &img.pixels, img.width, img.height, img.channels as usize, info.orientation,
    );
}
```

## Optimizing an existing JPEG

`optimize_jpeg` re-codes a baseline or progressive JPEG with bit-identical
pixels, keeping its quantization tables, sampling, metadata and anything
after the end of the image, such as the HDR gain map or video some phones
append. An already optimized file can come out larger, so compare lengths.

```rust
if let Ok(opt) = smallpeg::optimize_jpeg(&input) {
    if opt.len() < input.len() {
        // same pixels, fewer bytes
    }
}
```

`optimize_jpeg_baseline` always writes baseline sequential output, for
targets that do not accept progressive JPEGs (PDF embedding, for example);
a progressive input is converted losslessly.

## Metadata

`strip_metadata` removes EXIF (including GPS position), XMP, comments and
data after the image, without touching the image data. It keeps the ICC
profile and the orientation the EXIF gives; one that only the XMP has, which
some viewers use, is lost. To add metadata to new output, use
`Encoder::icc_profile` (`jpeg_icc_profile` reads one from a JPEG) and
`Encoder::exif`; see [color-profiles.md](color-profiles.md) for why forwarding the profile
matters.

## CMYK

CMYK and YCCK JPEGs (Adobe APP14) are decoded to their stored values and
re-encoded without an RGB round trip:

```rust
if let Ok(img) = smallpeg::decode_cmyk(&cmyk_jpeg) {
    let (w, h) = (img.width / 2, img.height / 2);
    let small = smallpeg::resize_cmyk(&img.pixels, img.width, img.height, w, h);
    let mut enc = smallpeg::Encoder::new(85);
    if let Some(icc) = smallpeg::jpeg_icc_profile(&cmyk_jpeg) {
        enc = enc.icc_profile(&icc);
    }
    let jpeg = enc.encode_cmyk(&small, w, h, img.adobe);
}
```

## Untrusted input

The decoders and `optimize_jpeg` take bytes from anywhere and never panic:
they return an `Error` for anything they cannot handle safely. Memory follows
the frame size declared in the header, not the file size, so for input you
do not control, check `jpeg_info` first or pass a `Limits` to the `_with`
variants (`decode_jpeg_with`, `optimize_jpeg_with`, `upright_jpeg_with`, ...). `Limits` caps the
frame's pixel count (100 megapixels by default) and the number of
progressive scans. All of them, and `jpeg_to_jxl` and
`jxl_to_jpeg`, are fuzzed weekly in CI.

`Error` says why a file was refused:

| `Error` | The file |
|---|---|
| `NotJpeg` | does not start as a JPEG does |
| `Damaged` | is cut short or contradicts itself |
| `Unsupported` | is of a kind the function does not handle, such as arithmetic coding |
| `TooLarge` | has more pixels or scans than the `Limits` allow |
| `NotJxl` | does not start as a JPEG XL file does (only from `jxl_to_jpeg`) |

Damage can look like another reason, so treat it as a hint for the person
with the file. More reasons may be added.

## JPEG XL

With the `jxl` feature, `jpeg_to_jxl` recompresses a JPEG as JPEG XL. The
JPEG's coefficients are stored as they are, so the image is the same and
only the entropy coding changes; a photo comes out about 10% smaller than
the optimized JPEG. Unless turned off with
`JxlOptions::reconstruction(false)`, the file also holds what it takes to
write the original JPEG back byte for byte. With that, a
JPEG under about 3 KB can come out larger.

```toml
smallpeg = { version = "0.23", features = ["jxl"] }
```

```rust
if let Ok(out) = smallpeg::jpeg_to_jxl(&jpeg) {
    std::fs::write("photo.jxl", &out.data)?;
    if out.reconstruction {
        // the original JPEG can be had back from photo.jxl:
        assert_eq!(smallpeg::jxl_to_jpeg(&out.data).unwrap(), jpeg);
    }
}
```

`jxl_to_jpeg` reads files that any version since 0.16.0 wrote, if
`reconstruction` was true. It is not a general JPEG XL decoder: a file
without that data, and most files from other programs, even ones made from
a JPEG, are `Error::Unsupported`. `jxl_to_jpeg_with` takes `Limits` for
files from anywhere. The file has no checksum for the JPEG: most damage
gives an error, but some changes the JPEG unnoticed, so before deleting the
only copy of a JPEG, compare as above. Other JPEG XL decoders that can
rebuild JPEG files get it back too.

JPEGs without chroma subsampling (4:4:4) can come out smaller still with
`JxlOptions::chroma_from_luma(true)`, which predicts chroma from luma:
colored slides, screens and documents by up to about a quarter, photos
hardly at all. The original JPEG can be rebuilt as without it, but the
image a viewer shows is then no longer exactly the JPEG's: colors change
slightly, mostly along edges. So it is off by default.

Not converted:

- CMYK JPEGs, 4:1:1 and other chroma subsampling than 4:4:4, 4:2:2, 4:4:0
  and 4:2:0, and any subsampling in a JPEG that is coded as RGB instead of
  the usual YCbCr (`Error::Unsupported`)
- kinds of JPEG the rest of the crate does not read either, such as
  arithmetic-coded and lossless ones (`Error::Unsupported`)
- a quantization table with a zero in it, which JPEG XL has no way to
  store (`Error::Unsupported`)
- a DC quantization step over 1024 in a JPEG coded as RGB, which no usual
  encoder writes (`Error::Unsupported`)
- over 100 megapixels or 128 scans, unless `JxlOptions::limits` allows
  more (`Error::TooLarge`)

Chrome 155, Firefox 158 and Safari 17 and later display JPEG XL. The bytes of the output may change in
any release; the image does not. (A JPEG coded as RGB can show slightly
lighter or darker at low quality, clearly so at the very lowest, as JPEG XL
rounds its middle level to a whole step; the JPEG can be rebuilt all the
same.) From JavaScript they are
`smallpeg/jxl` and `smallpeg/from-jxl` ([npm-api.md](npm-api.md#jpeg-xl)).

## Threads

The optional `parallel` feature spreads encoding across cores with
`std::thread` (no extra dependencies): color conversion and DCT, trellis
quantization, and the progressive scan search and output. `Encoder::threads`
sets the number of threads (by default the available cores, up to 8; at
most 64). Small images use fewer, where threads would not pay off. The
output is byte-identical for any thread count. `optimize_jpeg` and
`upright_jpeg` use threads too where they write progressive output, with
the default number, and `jpeg_to_jxl` for most of its work, with
`JxlOptions::threads` to set how many. It is not available on `wasm32-unknown-unknown`.

```toml
smallpeg = { version = "0.23", features = ["parallel"] }
```
