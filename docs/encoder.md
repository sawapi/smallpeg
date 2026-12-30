# How the encoder works

What `Encoder` does to make files small, and how its settings were
chosen.

## Trellis quantization

The simplest way to quantize is to round each DCT coefficient to the
nearest step. smallpeg instead chooses each block's coefficients by
weighing the error of each candidate value against its actual cost in
bits, using a first pass's symbol statistics as the price list.
Coefficients whose bits buy little quality are dropped. With the `Photo`
preset on RGB input, errors are also weighted by step size: an error of
one step costs more pixel error where the step is coarse. The DC
coefficients, which are coded as differences
between neighboring blocks, get the same treatment along each component's
chain.

## Huffman tables and scans

Every file gets its own optimal Huffman tables. For progressive output the
encoder measures the exact coded size of several scan layouts per
component (where to split the frequency bands, how many bits to send in
the first pass) and keeps the smallest. It then also computes the size of
baseline output and keeps whichever of the two is smaller; very smooth
images often come out smaller as baseline.

## Quantization presets

- `QuantPreset::Photo` (default): tables chosen by measurement, for
  photographs, documents and scans alike.
- `QuantPreset::AnnexK`: the example tables from the JPEG standard. In the
  project's measurements `Photo` was smaller at equal quality on every kind
  of image: by 4 to 18% on photographs, 10 to 14% on rendered documents and
  6 to 18% on simulated scans, depending on the metric.

With 4:4:4 sampling and the `Photo` preset, chroma steps are coarsened
automatically, since full-resolution chroma otherwise spends bits the eye
does not see.

## Chroma subsampling

`Sampling::S420` (default) halves the color resolution, `Sampling::S444`
keeps it. At the same quality setting 4:4:4 files are larger, but they
also look better, so compare sizes at equal quality. Measured that way
with SSIMULACRA2:

- Screenshots, charts and pages with colored text or thin colored lines:
  4:4:4 is often the smaller one from about quality 80 up. At 90, 23 of 35
  such pages were smaller, by up to 40%; pages with little color were up to
  13% larger.
- Photographs and scans: 4:2:0 is usually the smaller one, and so it is for
  nearly everything at quality 60 and below.

Gray images belong in `encode_gray`: passed as RGB, documents came out 1
to 7% larger.

## Deringing

JPEG compression makes the pixels around sharp edges overshoot (ringing),
which shows as halos around text and line art. Where luma is at full
white, smallpeg raises those pixels past 255 along the neighboring edge's
slope before the transform, by up to about a third of the block's
contrast: strong edges ring the most, and paper noise or pale lines need
little. The block then needs fewer bits, and the extra
brightness is clamped away when a decoder shows the image at its full
size. A decoder that makes a smaller image straight from the coefficients,
as some do for thumbnails, averages the extra brightness in, and thin dark
text on white comes out a little lighter there. In the project's
measurements on rendered documents (Latin and Japanese text, tables,
charts), this made files 17 to 19% smaller at the same SSIMULACRA2 score;
photographs came out the same size (within 0.2%). It is on by default and
can be turned off with `Encoder::deringing(false)`, which saves encoding
time when re-compressing images that were already JPEGs.

## How settings were chosen

Encoder settings were chosen by measuring file size at equal quality on
documents, scans, gradients and photographs, with several metrics: PSNR,
SSIMULACRA2, DSSIM and butteraugli. A change was kept only when it reduced size at
equal quality without making individual images notably worse.

## Speed and memory

Encoding is single-threaded unless the `parallel` feature is on. On one
core of an Apple M6 (native build), an 8-megapixel phone photo
(3264 x 2448) encodes in about 0.16 s at quality 80, and a lossless
re-code of the same file takes about 0.1 s. WebAssembly is somewhat
slower than native.

Besides the pixels passed in, encoding takes about 7 bytes of memory
per pixel with the default 4:2:0 chroma subsampling and 13 with
full-resolution color (4:4:4), up to 11 and 22 for noise at quality 100. With
the `parallel` feature, add up to the size of the output.

Sources of the techniques and tables are listed in
[THIRD_PARTY.md](../THIRD_PARTY.md).
