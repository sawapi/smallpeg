# JavaScript API

The npm package `smallpeg`. TypeScript types are included, and every
function's documentation shows up in editors.

## Command line

```sh
npx smallpeg <in.jpg> -o <out.jpg> [options]
npx smallpeg <in.jpg> -o <out.jxl>
npx smallpeg <in.jxl> -o <out.jpg>
```

Without options this is [`optimize`](#optimizejpeg-options): the pixels and
the metadata stay as they are, and a file that would not get smaller is
copied.

With any of these the image is encoded again. It is turned upright, and
keeps its color profile but no other metadata (EXIF, GPS position):

- `-q <n>`, `--quality <n>`: 1 to 100, default 80.
- `--max-width <n>`, `--max-height <n>`: reduce to fit, keeping the aspect
  ratio. Images are never enlarged.

When the name of the output ends in `.jxl`, the command writes JPEG XL
instead, as [`toJxl`](#tojxljpeg-options) does. The image stays as it is, so
the options above are refused. The names of other common image formats,
such as `.png`, are refused too; any other name gets a JPEG.

When the input is a JPEG XL file, whatever its name, the command writes the
original JPEG back byte for byte, as [`fromJxl`](#fromjxljxl) does. That
too takes none of the options, and only files that smallpeg made from a
JPEG.

`-` in place of a file is standard input or output; the line that reports
the sizes then goes to standard error. Standard output is always a JPEG.

The output is written only once it is complete, so it can be the input
file. The command exits with 1 and a message on standard error if it fails.

## Entry points

| Import | For |
|---|---|
| `"smallpeg"` | Node, and browsers through a bundler (resolves to the browser build there) |
| `"smallpeg/web"` | Browsers and bundlers, explicitly |
| `"smallpeg/worker"` | Browsers and bundlers: the same functions run in a Web Worker ([below](#in-a-web-worker)) |
| `"smallpeg/jxl"`, `"smallpeg/jxl/web"` | JPEG to JPEG XL ([below](#jpeg-xl)), with a `.wasm` file of its own |
| `"smallpeg/jxl/worker"` | That conversion run in a Web Worker ([below](#jpeg-xl-in-a-web-worker)), in browsers and bundlers |
| `"smallpeg/from-jxl"`, `"smallpeg/from-jxl/web"` | The original JPEG back from such a file ([below](#the-jpeg-back)), with a `.wasm` file of its own |
| `"smallpeg/from-jxl/worker"` | That run in a Web Worker, in browsers and bundlers |

The first two export the same functions. The browser build has to load its `.wasm`
file before use:

```js
import { init, initSync, encode } from "smallpeg/web";

await init();            // fetches web/smallpeg_wasm_bg.wasm from the package
await init(url);         // or a URL, a Response, a fetch() promise, bytes, a WebAssembly.Module
initSync(bytes);         // synchronously, from bytes or a WebAssembly.Module (workers)
```

`init` can be called again harmlessly; a failed load can be retried.
Calling another function before the module has loaded throws an `Error`.

In Node the module loads on import. `init` and `initSync` exist there too
and do nothing, so code shared between Node and the browser can always
call them.

`require("smallpeg")` works in Node 22.12 or later. The package is ES
modules, so TypeScript code compiled to CommonJS needs `"module":
"nodenext"` and TypeScript 5.8 or later.

## Images

Pixels are passed and returned as plain objects:

```ts
interface Image {
  data: Uint8Array;   // width * height * channels bytes, interleaved, top row first
  width: number;
  height: number;
  channels: 1 | 3 | 4; // gray, RGB, RGBA
}
```

When you pass an image in, `data` can also be a `Uint8ClampedArray`, so a
canvas `ImageData` fits as is, and `channels` can be left out: it is worked
out from the length of `data`.

Returned bytes are fresh copies backed by their own `ArrayBuffer`, so they
can go straight into a `Blob`, and 4-channel pixels can be viewed as the
`Uint8ClampedArray` that `new ImageData` takes.

## `encode(image, options?)`

Encode pixels as a JPEG. 4 channels are RGBA: alpha is flattened onto
white.

- `quality`: integer 1 to 100, default 80.
- `fullColor`: keep chroma at full resolution (4:4:4) instead of halving
  it (4:2:0). Default false. Worth turning on for screenshots, charts and
  pages with colored text or lines: they come out sharper, and from about
  quality 80 up often smaller than 4:2:0 files that look as good. At the
  same `quality` the file is larger. For most photos leave it off.
- `iccProfile`: the bytes of an ICC color profile to embed. Without one,
  the pixels are read as sRGB. When they come from `decode`, pass what
  [`iccProfile`](#iccprofilejpeg) returns for the same JPEG. Do not pass
  it with pixels read from a canvas, which the browser has already
  converted (to sRGB by default), or with color turned to gray. Empty, or over
  16,707,345 bytes (more than a JPEG holds), is a `RangeError`.

For a gray image pass 1 channel instead of the same value three times:
the file is 1 to 7% smaller and encoding takes less time and memory.

## `optimize(jpeg, options?)`

Re-code an existing JPEG with identical pixels. Returns `undefined` if the
file is not one that can be re-coded. An already optimized file can come
out larger; compare lengths.

Metadata is kept, and so is anything after the end of the image, such as
the HDR gain map or video some phones append. `stripMetadata` on the
result removes both.

- `baseline`: write baseline sequential output instead of progressive,
  for targets that do not accept progressive JPEGs (PDF embedding, for
  example). Default false. A file with 16-bit quantization tables, which
  some encoders write at very low quality, is marked extended sequential
  instead, as baseline has none.

## `upright(jpeg)`

Turn a JPEG upright without decoding it to pixels: the EXIF orientation is applied
to the image itself and the tag set to 1, with no loss of quality, so
viewers that ignore EXIF show it right too. The entropy coding is
optimized as in `optimize`, so the result may be progressive; pass it to
`optimize(..., { baseline: true })` for baseline output. Returns
`undefined` where `optimize` does, and when the image is smaller than one
MCU on an axis that is mirrored.

An axis that is mirrored must be a whole number of MCUs (8 or 16 pixels
in most files); otherwise the last partial row or column (up to 15 pixels
in most files) is cut off. `info` on the result gives the final size.

Turning drops anything after the end of the image, such as the HDR gain
map or video some phones append, since it would no longer match, and the
EXIF thumbnail, which shows the image as it was. Keep the original if you
need them.

## `stripMetadata(jpeg)`

Remove EXIF (including GPS position), XMP, thumbnails, comments, other
metadata and anything after the end of the image, without touching the
image data. Keeps the color profile and the orientation the EXIF gives; one
that only the XMP has, which some viewers use, is lost.
Returns `undefined` if the file cannot be parsed.

## `iccProfile(jpeg)`

Read the embedded ICC color profile, or `undefined` if there is none or
parts of it are missing. `decode` returns pixels in the file's own color
space, without the profile; pass it on to `encode`, or the colors of a
Display P3 photo (an iPhone's, for example) shift. The bytes are returned
as the file has them, without checking that they are a valid profile. A
CMYK file's profile is returned too, though `decode` does not take such
a file; it is of no use for RGB pixels.

## `info(jpeg)`

Read the header without decoding: `{ width, height, components,
progressive, orientation }`, or `undefined` if the bytes are not a JPEG
this library understands. `orientation` is the EXIF orientation, 1 to 8
(1 when the file has none).

## `decode(jpeg)`

Decode a grayscale or color JPEG to 1-channel gray or 3-channel RGB
pixels, as stored. Returns `undefined` for CMYK files, codings this
library does not decode, malformed input, or frames over 100 megapixels.

## `whyNot(jpeg, fn)`

Why a function returned `undefined` for a file. `fn` is its name:
`"optimize"`, `"upright"`, `"stripMetadata"`, `"info"` or `"decode"`.

```js
const image = decode(jpeg);
if (!image) console.log(whyNot(jpeg, "decode"));
```

| Result | The file |
|---|---|
| `"not-jpeg"` | does not start as a JPEG does |
| `"damaged"` | is cut short or contradicts itself |
| `"unsupported"` | is of a kind the function does not handle, such as CMYK for `decode` |
| `"too-large"` | has over 100 megapixels, or over 128 scans |
| `undefined` | is one the function takes |

It tries the function again to find out, so ask only after a file was
refused. Damage can look like another reason, so treat it as a hint for the
person with the file. More reasons may be added.

## `applyOrientation(image, orientation)`

Turn pixels upright for an EXIF orientation (`info(jpeg).orientation`).
Orientations 5 to 8 swap width and height; a number outside 1 to 8 leaves
the pixels as they are.

## `resize(image, width, height, options?)`

Resize with a Lanczos3 filter. 4 channels are RGBA: color is weighted by
alpha, so what a transparent pixel holds does not show.
The new width and height must be from 1 to 65535, as for a JPEG. Results
over 100 megapixels are refused, and so is a new width that, times the old
height, is over 100 megapixels (the most the filter may have to hold).

- `linear`: filter in linear light, which keeps fine light and dark
  detail from darkening when reducing. Assumes sRGB. With 4 channels it
  throws an `Error`.

## `crop(image, { x, y, width, height })`

Copy a rectangle out of an image. Returns `undefined` if the rectangle is
empty or not entirely inside the image.

## `fitWithin(width, height, maxWidth, maxHeight)`

The largest `[width, height]` that fits inside `maxWidth` x `maxHeight`
with the same aspect ratio. Never enlarges.

## Errors

- Functions that read JPEG bytes accept untrusted input and return
  `undefined` for anything they cannot handle; [`whyNot`](#whynotjpeg-fn)
  tells why.
- Arguments of the wrong kind throw a `TypeError`: JPEG bytes must be a
  `Uint8Array` (a Node `Buffer` is one), pixel data a `Uint8Array` or
  `Uint8ClampedArray`, options an object, flags booleans.
- Values out of range throw a `RangeError`: sizes, coordinates and
  `quality` must be integers in range, and `data` must have exactly
  `width * height * channels` bytes.
- Two limits of the format and filter throw a plain `Error`: `encode` with
  a width or height above 65535, and `resize` with `linear` on 4 channels.
- Messages start with `smallpeg:`.
- A `WebAssembly.RuntimeError` (a trap, such as running out of memory on
  a very large image) means the module may be left in an inconsistent
  state: in Node restart the process, and in the browser
  prefer the [worker](#in-a-web-worker), which stops itself and can be
  replaced.

## Memory

The module's memory grows to what its largest call took, and stays that
size for as long as the module is loaded. Per pixel of the image, besides
your own buffers, that is about:

| Call | Bytes per pixel | 12-megapixel photo |
|---|---|---|
| `decode` | 3 | 37 MB |
| `optimize` | 6 | 70 MB |
| `encode`, gray | 4 | 52 MB |
| `encode` | 6 | 78 MB |
| `encode` with `fullColor` | 13 | 155 MB |

`encode` takes more for noisy images at high quality: at most 8, 12 and 24
bytes, for noise at quality 100.

To give the memory back, run the call in a [worker](#in-a-web-worker) and
terminate it, or in Node in a process or worker thread of its own.

## Content security policy

On a page with a content security policy, the browser compiles
WebAssembly only if `script-src` allows `'wasm-unsafe-eval'`. Unlike
`'unsafe-eval'`, it does not allow JavaScript's `eval`.

## In a bundled server

On Node the package reads its `.wasm` from its own directory. A bundler
that copies the JavaScript into its output, but not the `.wasm`, leaves a
server that fails with `ENOENT ... smallpeg_wasm_bg.wasm`. Keep the
package out of the bundle, so that it is loaded from `node_modules`:

- Next.js, for route handlers and server components (`next build` fails
  without it); the worker and the browser build need no setting:

  ```js
  // next.config.js
  module.exports = { serverExternalPackages: ["smallpeg"] };
  ```
- esbuild: `--packages=external`, or `--external:smallpeg` for this one.
- Others: list `smallpeg` among the externals.

## In a Web Worker

The functions are synchronous, and encoding or decoding a large photo
takes long enough to freeze a page for a moment. `createWorker` starts a
Web Worker that loads the wasm by itself, and returns the same functions
taking the same arguments and returning promises:

```js
import { createWorker } from "smallpeg/worker";

const smallpeg = createWorker();
const jpeg = await smallpeg.encode(ctx.getImageData(0, 0, w, h), { quality: 80 });
const blob = new Blob([jpeg], { type: "image/jpeg" });
smallpeg.terminate(); // when done
```

- Arguments are copied to the worker, so your buffers stay usable. A
  `Uint8Array` that views only part of a larger buffer, passed directly or
  as the `data` of a plain image object, is copied on its own, not with
  the whole buffer. Returned bytes
  and image `data` are moved back without a copy.
- Calls on one worker run one at a time, in order. Create several workers
  to run in parallel. Each call sends its arguments and result across, so
  a chain such as decode, resize and encode copies the pixels on each
  step.
- Errors reject the promise with the same class and message the function
  throws: `TypeError`, `RangeError` or `Error`. An argument that cannot be
  sent to a worker (such as a function) is a `TypeError`.
- `ready` settles once the wasm has loaded, and rejects if the worker
  could not start or load it; every call then rejects with that error.
  Calls wait for it themselves, so awaiting it is optional.
- `terminate()` stops the worker at once, which is also the way to cancel
  a call: calls still running or waiting, and any made later, reject with
  `Error("smallpeg: worker terminated")`. There is no progress reporting.
- `createWorker({ wasm })` loads the `.wasm` from elsewhere: a URL (string
  or `URL`; a relative one resolves against the page), an `ArrayBuffer` or
  `Uint8Array`, or a `WebAssembly.Module`. Unlike `init`, it cannot take a
  `Response` or a promise, which cannot be sent to a worker; anything else
  makes `ready` and every call reject with a `TypeError`.
- Bundlers that understand `new Worker(new URL(..., import.meta.url))`
  bundle the worker script. A development server that pre-bundles
  dependencies (Vite's, for one) can break that relative URL, as it can the
  `.wasm` one; leaving the package out of pre-bundling
  (`optimizeDeps.exclude` in Vite) avoids it.
- Bundlers that leave those URLs alone (esbuild, for one) neither bundle
  the worker scripts nor copy the `.wasm` files, and the worker then
  fails to start. Build the worker scripts as entry points of their own,
  named exactly `worker-main.mjs` (and `jxl-worker-main.mjs` for
  `"smallpeg/jxl/worker"`, `from-jxl-worker-main.mjs` for
  `"smallpeg/from-jxl/worker"`), without a hash, and copy
  `web/smallpeg_wasm_bg.wasm` (and `jxl-web/smallpeg_jxl_wasm_bg.wasm`,
  `from-jxl-web/smallpeg_from_jxl_wasm_bg.wasm`) from the package. Each is looked up beside the output file that holds
  the package code naming it: your bundle, or with code splitting
  whichever chunk that code went into (search the output for the file
  name). Passing where the `.wasm` files are as `wasm` (and to `init` on
  the main thread) takes them out of that. For one page:

  ```sh
  esbuild app.js \
    worker-main=node_modules/smallpeg/dist/worker-main.mjs \
    jxl-worker-main=node_modules/smallpeg/dist/jxl-worker-main.mjs \
    from-jxl-worker-main=node_modules/smallpeg/dist/from-jxl-worker-main.mjs \
    --bundle --format=esm --out-extension:.js=.mjs --outdir=dist
  cp node_modules/smallpeg/web/smallpeg_wasm_bg.wasm \
     node_modules/smallpeg/jxl-web/smallpeg_jxl_wasm_bg.wasm \
     node_modules/smallpeg/from-jxl-web/smallpeg_from_jxl_wasm_bg.wasm dist/
  ```
- Loaded from another origin (a CDN), the package starts its worker
  through a same-origin script that imports it, which needs that origin
  to allow CORS. On a page with a content security policy, `worker-src`
  has to allow both `blob:` and that origin, such as
  `worker-src blob: https://cdn.example`; with either missing the worker
  fails to start. The `.wasm` is fetched from that origin too, on the main
  thread as well as in a worker: `connect-src`, or `default-src` where
  there is none, has to allow it.
- `createWorker` throws a `TypeError` where Web Workers are not available,
  such as in Node.
- A call that traps inside the wasm (running out of memory on a very
  large image, for example) rejects with a plain `Error` whose `name` is
  `"RuntimeError"`. The worker then stops, since the module may be left
  in an inconsistent state: later calls reject, and `terminate()` it and
  create a new one to go on.

## JPEG XL

`smallpeg/jxl` recompresses a JPEG as JPEG XL without changing the image.
Chrome 155, Firefox 158 and Safari 17 and later display the result, and
[`smallpeg/from-jxl`](#the-jpeg-back) gets the JPEG back from it. The bytes of the output may
change in any release; the image does not. (A JPEG coded as RGB instead of
the usual YCbCr can show slightly lighter or darker at low quality, clearly
so at the very lowest; the JPEG can be rebuilt all the same.)

```js
import { init, toJxl } from "smallpeg/jxl";

await init(); // in the browser; does nothing in Node
const out = toJxl(jpeg);
if (out) {
  // out.data is the JPEG XL file.
  if (out.reconstruction) {
    // fromJxl, or a JPEG XL decoder that can rebuild JPEG files, gets the
    // original JPEG back from it, byte for byte.
  }
}
```

### `toJxl(jpeg, options?)`

Returns `{ data, reconstruction }`, or `undefined` for a file it cannot
convert: CMYK JPEGs, chroma subsampling other than 4:4:4,
4:2:2, 4:4:0 and 4:2:0 (such as 4:1:1), or any in a JPEG that is coded as
RGB instead of the usual YCbCr, a quantization table with a zero in
it, or in an RGB one a DC step over 1024, over 100 megapixels or 128 scans, files over 512 MB, and input it
cannot read. Color and grayscale JPEGs,
baseline and progressive. The JPEG's coefficients are
stored as they are, so the image is the same; a photo's file comes out
about 10% smaller. A JPEG under about 3 KB can come out larger, unless
`reconstruction` is off. The color profile, Exif and XMP carry over
(`stripMetadata` first removes Exif and XMP). A color profile that is
damaged, for another kind of image or of a kind some decoders cannot use
stays only in the reconstruction data, as they would refuse the file for
it. So does one that comes after the first scan, where viewers seldom
look.

- `reconstruction` (option, default true): include what a decoder needs
  to rebuild the JPEG file itself. A few hundred bytes for most files,
  plus whatever the file holds beyond the image and that metadata, such
  as data after the end of the image.
- `chromaFromLuma` (option, default false): predict chroma from luma, for
  smaller files from full-color (4:4:4) JPEGs. Colored
  slides, screens and documents shrink by up to about a quarter, photos
  hardly change, other JPEGs not at all. The original JPEG can be rebuilt
  as without it, but the image a viewer shows is no longer exactly the
  JPEG's: colors change slightly, mostly along edges.
- `reconstruction` (in the result): whether that data is there. False
  when the option is off, and when the format cannot describe the file
  (for example one that changes its restart interval between scans); the
  image is converted all the same.

It takes about 4 to 12 bytes of memory per pixel besides the JPEG, more
for full-color (4:4:4), high-quality and noisy images: a 24-megapixel
photo needs about 100 to 300 MB. What the file holds besides
the image (comments, application segments) is held once more when
`reconstruction` is on, so a file that is mostly such data takes about
three times its size. At the limits, 100 megapixels and 512 MB, the worst
cases take over 2 GB of the 4 GB a WebAssembly module can address, and a
browser may refuse that much. Should the module
trap (a `WebAssembly.RuntimeError`), it may be left unusable: restart
the process in Node, reload the page in the browser. A module keeps the
memory its largest conversion took, for as long as it is loaded: to give
it back, run the conversion in a [worker](#jpeg-xl-in-a-web-worker) and
terminate it, or in Node in a process of its own.

### `whyNot(jpeg, "toJxl")`

Why `toJxl` returned `undefined` for a file, with the results of the main
entry points' [`whyNot`](#whynotjpeg-fn); a file over 512 MB is
`"too-large"`. It tries the conversion again to find out, so ask only
after a file was refused.

```js
import { toJxl, whyNot } from "smallpeg/jxl";

const out = toJxl(jpeg);
if (!out) console.log(whyNot(jpeg, "toJxl"));
```

### Loading

The entry point has a `.wasm` file of its own
(`jxl-web/smallpeg_jxl_wasm_bg.wasm`), about the size of the main one, so
pages that do not use it do not load it. `init` and `initSync` work as for
the main entry points, on that file: loading one does not load the other.
`"smallpeg/jxl"` resolves to the Node build in Node and to the browser
build elsewhere; `"smallpeg/jxl/web"` is the browser build explicitly.

### JPEG XL in a Web Worker

A conversion is among the longest calls in the package (a good part of a
second for a large photo) and the one that takes the most memory, so a
page does well to run it in a worker:

```js
import { createWorker } from "smallpeg/jxl/worker";

const jxl = createWorker();
const out = await jxl.toJxl(jpeg);
jxl.terminate(); // when done
```

It is a worker of its own, with `toJxl`, `whyNot`, `ready` and `terminate()`, which
loads this entry point's `.wasm` and not the main one; the worker of
`"smallpeg/worker"` does not have `toJxl`. Everything said of that one
[above](#in-a-web-worker) holds here: the JPEG is copied in and the file
moved back, calls run one at a time, `createWorker({ wasm })` takes the
same kinds of source (for `jxl-web/smallpeg_jxl_wasm_bg.wasm`), and a
call that traps stops the worker, which can then be replaced where a page
would have to be reloaded. `toJxl` refuses a JPEG over the 512 MB limit
without copying it to the worker.

### The JPEG back

`smallpeg/from-jxl` gets the original JPEG back from a JPEG XL file that
`toJxl` made, byte for byte:

```js
import { fromJxl, init, whyNot } from "smallpeg/from-jxl";

await init(); // in the browser; does nothing in Node
const jpeg = fromJxl(jxl);
if (!jpeg) console.log(whyNot(jxl, "fromJxl"));
```

It is an entry point of its own, with a smaller `.wasm` file
(`from-jxl-web/smallpeg_from_jxl_wasm_bg.wasm`), so a page that only makes
JPEG XL files does not load it, nor the other way round. To load it only
when someone asks for the JPEG, use `await import("smallpeg/from-jxl")`.

#### `fromJxl(jxl)`

Returns the JPEG's bytes, or `undefined` for a file it cannot get one from.
It reads files made by any version since 0.16.0 whose `reconstruction` was
true. It is not a general JPEG XL decoder: most files from other programs
are refused, even ones made from a JPEG, and so are files over 100
megapixels, 128 scans or 512 MB.

The file has no checksum for the JPEG. Most damage gives `undefined`, but
some changes the JPEG unnoticed; before deleting the only copy of a JPEG,
compare what `fromJxl` returns with it.

It takes about 3 bytes of memory per pixel, 6 for full-color (4:4:4)
images, besides the two files: a 24-megapixel photo needs about 100 MB,
and the worst cases at the limits about 2 GB. As with `toJxl`, a module
keeps the memory its largest call took.

#### `whyNot(jxl, "fromJxl")`

Why `fromJxl` returned `undefined`: `"not-jxl"`, `"damaged"`,
`"unsupported"` (it holds no JPEG, or another program made it) or
`"too-large"`. More may be added.

#### In a Web Worker

`createWorker` from `"smallpeg/from-jxl/worker"` returns `fromJxl` and
`whyNot` as functions that return promises, with `ready` and `terminate()`,
as [above](#jpeg-xl-in-a-web-worker).

## Example: shrink a photo for upload

```js
import { decode, info, iccProfile, applyOrientation, fitWithin, resize, encode } from "smallpeg";

function shrink(jpeg, maxSide = 1600) {
  const img = decode(jpeg);
  if (!img) return undefined;
  const upright = applyOrientation(img, info(jpeg).orientation);
  const [w, h] = fitWithin(upright.width, upright.height, maxSide, maxSide);
  return encode(resize(upright, w, h, { linear: true }), {
    quality: 80,
    iccProfile: iccProfile(jpeg), // keeps the colors of a Display P3 photo
  });
}
```
