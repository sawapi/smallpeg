# Color profiles

The encoder takes raw RGB bytes and never sees the source file, so it
cannot know what color space those bytes are in. Output carries no ICC
profile unless you attach one, and decoders then read it as sRGB.

If the source is in another space, colors shift visibly unless you forward
the source's profile. Display P3 is the usual case: iPhone photos, macOS
screenshots and many renders.

```rust
let mut enc = smallpeg::Encoder::new(85);
if let Some(icc) = smallpeg::jpeg_icc_profile(&source_jpeg) {
    enc = enc.icc_profile(&icc);
}
let jpeg = enc.encode_rgb(&rgb, width, height);
```

In JavaScript:

```js
const image = decode(sourceJpeg);
const jpeg = encode(image, { iccProfile: iccProfile(sourceJpeg) });
```

The profile belongs to the pixels as they were decoded. It no longer fits
after a conversion to another color space, to gray, or from CMYK to RGB.

For a source that is not a JPEG, pass the profile your image decoder read
from it.

Alternatively, convert the pixels to sRGB before encoding and omit the
profile.

`decode_jpeg`, like many image decoders, hands back raw pixels and leaves
the profile aside, so it is easy to drop by accident.

Two operations are not affected:

- `optimize_jpeg` and `strip_metadata` keep the input's ICC profile as it
  is.
- In the browser, pixels read from a canvas are already in the canvas's
  color space (sRGB by default), so encoding them without a profile is
  correct, and attaching the source's profile would shift the colors.
