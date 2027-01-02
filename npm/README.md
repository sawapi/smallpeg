# smallpeg

[![npm](https://img.shields.io/npm/v/smallpeg.svg)](https://www.npmjs.com/package/smallpeg)
[![CI](https://github.com/sawapi/smallpeg/actions/workflows/ci.yml/badge.svg)](https://github.com/sawapi/smallpeg/actions/workflows/ci.yml)
[![license](https://img.shields.io/npm/l/smallpeg.svg)](#license)

A JPEG encoder, lossless optimizer and decoder for Node and the browser,
compiled to WebAssembly from a dependency-free Rust library, with
TypeScript types.

[Website](https://sawapi.github.io/smallpeg/) ·
[API](https://github.com/sawapi/smallpeg/blob/main/docs/npm-api.md) ·
[GitHub](https://github.com/sawapi/smallpeg) ·
[Changelog](https://github.com/sawapi/smallpeg/blob/main/CHANGELOG.md)

## When to use it

smallpeg does one job: making JPEG files small. It fits when you want to

- shrink JPEGs you already have without changing a pixel,
- store JPEGs as JPEG XL, smaller still, and be able to get the original
  files back,
- compress photos in the browser, before upload or without uploading them
  at all,
- write small JPEGs on a server without a native module: the package is
  WebAssembly with no dependencies.

Something else fits better when you

- work with many formats, such as PNG, WebP and AVIF: use a general image
  library,
- need the shortest encoding time: smallpeg spends extra time on making the
  file smaller,
- need to process an image in pieces: smallpeg holds the whole image in
  memory.

## Command line

Make a JPEG smaller without changing a pixel, with nothing to install:

```sh
npx smallpeg photo.jpg -o smaller.jpg
```

Or encode it again, reduced to fit:

```sh
npx smallpeg photo.jpg -o small.jpg --quality 80 --max-width 1600
```

Or convert it to JPEG XL, from which the original file can be had back:

```sh
npx smallpeg photo.jpg -o photo.jxl
npx smallpeg photo.jxl -o photo.jpg   # the original, byte for byte
```

## Install

```sh
npm install smallpeg
```

## Node

Make a JPEG smaller without changing a pixel:

```js
import { readFileSync, writeFileSync } from "node:fs";
import { optimize } from "smallpeg";

const input = readFileSync("photo.jpg");
const output = optimize(input); // undefined if it can't handle the file

if (output && output.length < input.length) {
  writeFileSync("photo.min.jpg", output);
  console.log(`${input.length} -> ${output.length} bytes`);
} else {
  console.log("photo.jpg can't be made smaller");
}
```

Encode pixels (gray and RGBA work too):

```js
import { writeFileSync } from "node:fs";
import { encode } from "smallpeg";

// Red, green and blue bytes for each pixel, row by row from the top.
const width = 256;
const height = 256;
const data = new Uint8Array(width * height * 3);
for (let y = 0; y < height; y++) {
  for (let x = 0; x < width; x++) {
    data.set([x, y, 128], (y * width + x) * 3);
  }
}

const jpeg = encode({ data, width, height }, { quality: 80 });
writeFileSync("gradient.jpg", jpeg);
```

Convert a JPEG to JPEG XL. The image is the same, a photo comes out about
10% smaller than the optimized JPEG, and `fromJxl` gives the original file
back byte for byte when `reconstruction` is true. Chrome 155,
Firefox 158 and Safari 17 and later display it.

```js
import { readFileSync, writeFileSync } from "node:fs";
import { toJxl } from "smallpeg/jxl";

const output = toJxl(readFileSync("photo.jpg")); // undefined if it can't convert the file

if (output) {
  writeFileSync("photo.jxl", output.data);
  console.log(`original can be rebuilt: ${output.reconstruction}`);
}
```

```js
import { fromJxl } from "smallpeg/from-jxl";

const original = fromJxl(readFileSync("photo.jxl")); // undefined if there is no JPEG to be had back
```

## Browser

```js
import { init, encode } from "smallpeg/web";

await init(); // loads the .wasm file once

// Save the drawing on the page's canvas as a JPEG file.
const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height);
const jpeg = encode(pixels, { quality: 80 }); // transparent parts turn white

const link = document.createElement("a");
link.href = URL.createObjectURL(new Blob([jpeg], { type: "image/jpeg" }));
link.download = "canvas.jpg";
link.click();
```

Encoding is synchronous. To keep the page responsive, run it in a Web
Worker that the package starts for you:

```js
import { createWorker } from "smallpeg/worker";

const smallpeg = createWorker(); // loads the .wasm file by itself

const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height);
const jpeg = await smallpeg.encode(pixels, { quality: 80 });
```

## Features

- **Encode** gray, RGB or RGBA pixels, such as a canvas `ImageData`.
- **Optimize** an existing JPEG losslessly: same pixels, fewer bytes.
- **Recompress as JPEG XL** (`smallpeg/jxl`): the same image in a smaller
  file, from which `smallpeg/from-jxl` gets the original JPEG back byte for
  byte.
- **Turn upright** a phone photo by its EXIF orientation, losslessly.
- **Strip metadata** such as EXIF and GPS position, keeping the color
  profile and orientation.
- **Decode**, read the header, fix EXIF orientation, crop and resize.
- **Handle untrusted input**: functions that read JPEG bytes return
  `undefined` for anything they cannot handle, and `whyNot` tells why.

| Function | Returns |
|---|---|
| `encode(image, { quality, fullColor, iccProfile })` | JPEG bytes |
| `optimize(jpeg, { baseline })` | Re-coded JPEG with identical pixels, or `undefined` |
| `upright(jpeg)` | JPEG turned upright losslessly, or `undefined` |
| `stripMetadata(jpeg)` | JPEG without metadata, or `undefined` |
| `iccProfile(jpeg)` | The embedded color profile, or `undefined` |
| `info(jpeg)` | `{ width, height, components, progressive, orientation }`, or `undefined` |
| `decode(jpeg)` | Image (gray or RGB), or `undefined` |
| `whyNot(jpeg, fn)` | Why `optimize`, `upright`, `stripMetadata`, `info` or `decode` returned `undefined`: `"not-jpeg"`, `"damaged"`, `"unsupported"` or `"too-large"` |
| `applyOrientation(image, orientation)` | Upright image |
| `resize(image, width, height, { linear })` | Resized image |
| `crop(image, { x, y, width, height })` | Cropped image, or `undefined` |
| `fitWithin(width, height, maxWidth, maxHeight)` | `[width, height]` that fits |
| `init(wasm?)`, `initSync(bytes)` | Load the WebAssembly module (browser build; no-ops in Node) |
| `createWorker({ wasm? })` (from `/worker`) | The functions above returning promises, run in a Web Worker; `ready`, `terminate()` |
| `toJxl(jpeg, { reconstruction, chromaFromLuma })` (from `/jxl`) | `{ data, reconstruction }`: the JPEG as JPEG XL with the same image, or `undefined` |
| `whyNot(jpeg, "toJxl")` (from `/jxl`) | Why `toJxl` returned `undefined`, as above |
| `fromJxl(jxl)` (from `/from-jxl`) | The original JPEG, byte for byte, from a file `toJxl` made, or `undefined` |
| `whyNot(jxl, "fromJxl")` (from `/from-jxl`) | Why `fromJxl` returned `undefined`, as above, with `"not-jxl"` for `"not-jpeg"` |
| `createWorker({ wasm? })` (from `/from-jxl/worker`) | `fromJxl` and `whyNot` returning promises, run in a Web Worker; `ready`, `terminate()` |
| `createWorker({ wasm? })` (from `/jxl/worker`) | `toJxl` and `whyNot` returning promises, run in a Web Worker; `ready`, `terminate()` |

Images are plain `{ data, width, height, channels }` objects, and every
image a function returns can be passed to the next. Details, options and
errors are in the [API documentation](https://github.com/sawapi/smallpeg/blob/main/docs/npm-api.md).

## Requirements

Node 22.12 or later, or a current browser (directly or through a bundler;
Safari 16.4 or later).
TypeScript types need TypeScript 5.7 or later.

## License

MIT OR Apache-2.0, at your option. The Rust library is
[`smallpeg` on crates.io](https://crates.io/crates/smallpeg).
