// The typed API of the `smallpeg/jxl` entry points, which have a wasm
// module of their own.

import type { MAX_JXL_INPUT } from "./protocol.mjs";
import { type Bytes, jpegBytes, opts, owned, REASONS, type Reason, show } from "./core.mjs";

export type { Bytes, Reason };

/** Options for `toJxl`. */
export interface JxlOptions {
  /**
   * Include what a JPEG XL decoder needs to write the original JPEG file
   * back byte for byte: a few hundred bytes for most files, plus any
   * segments and trailing data the file has beyond the image, its color
   * profile, Exif and XMP. Default true. Without it the image is the
   * same, but the file it came from cannot be had back.
   */
  reconstruction?: boolean | undefined;
  /**
   * Predict chroma from luma, for smaller files from JPEGs without chroma
   * subsampling (4:4:4): colored slides, screens and documents shrink by
   * up to about a quarter, photos hardly change, other JPEGs not at all.
   * Default false. The original JPEG can be rebuilt as without it, but
   * the image a viewer shows gets slightly different colors, mostly
   * along edges.
   */
  chromaFromLuma?: boolean | undefined;
}

/** What `toJxl` returns. */
export interface JxlOutput {
  /** The JPEG XL file. */
  data: Bytes;
  /**
   * Whether the file holds what rebuilds the original JPEG byte for
   * byte. False when the option is off, and when the format cannot
   * describe the JPEG (the image is carried over all the same).
   */
  reconstruction: boolean;
}

interface GlueJxl {
  free(): void;
  readonly reconstruction: boolean;
  take_data(): Uint8Array;
}
// Property (not method) syntax, so parameters are compared strictly.
export interface JxlBindings {
  to_jxl: (jpeg: Uint8Array, reconstruction: boolean, chroma_from_luma: boolean) => GlueJxl | undefined;
  why_not: (jpeg: Uint8Array) => number;
}

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;

/**
 * For each glue function, whether its parameter list is exactly the one
 * in `JxlBindings`. The entry points assert it is all `true`.
 */
export type JxlParamsMatch<G extends Pick<JxlBindings, keyof JxlBindings>> = {
  [K in keyof JxlBindings]: Same<Parameters<G[K]>, Parameters<JxlBindings[K]>>;
};

/** The functions both entry points export. */
export interface JxlApi {
  toJxl(jpeg: Uint8Array, options?: JxlOptions): JxlOutput | undefined;
  whyNot(jpeg: Uint8Array, fn: "toJxl"): Reason | undefined;
}

/**
 * The largest JPEG `toJxl` takes, in bytes. A conversion holds the file,
 * the result and, for what the file has besides the image, the
 * reconstruction data: about three times a file that is mostly comments
 * or other segments. That and the 100 megapixels of the frame keep it
 * within the 4 GB a WebAssembly module can address.
 */
const MAX_JPEG_BYTES: typeof MAX_JXL_INPUT = 536_870_912; // 512 MiB

/** A boolean option, or its default when it is left out. */
function flag(name: string, value: unknown, fallback: boolean): boolean {
  if (value === undefined) return fallback;
  if (typeof value !== "boolean") throw new TypeError(`smallpeg: ${name} must be a boolean, got ${show(value)}`);
  return value;
}

export function makeJxlApi(glue: JxlBindings, ensureReady: () => void = () => {}): JxlApi {
  function toJxl(jpeg: Uint8Array, options?: JxlOptions): JxlOutput | undefined {
    ensureReady();
    const input = jpegBytes(jpeg);
    const { reconstruction, chromaFromLuma } = opts(options);
    const rebuild = flag("reconstruction", reconstruction, true);
    const predict = flag("chromaFromLuma", chromaFromLuma, false);
    if (input.length > MAX_JPEG_BYTES) return undefined;
    const out = glue.to_jxl(input, rebuild, predict);
    if (!out) return undefined;
    let result: JxlOutput;
    try {
      result = { data: owned(out.take_data()), reconstruction: out.reconstruction };
    } catch (e) {
      // Whatever freeing does now, this is the error to report.
      try {
        out.free();
      } catch {}
      throw e;
    }
    out.free();
    return result;
  }

  function whyNot(jpeg: Uint8Array, fn: "toJxl"): Reason | undefined {
    ensureReady();
    const input = jpegBytes(jpeg);
    if (fn !== "toJxl") throw new TypeError(`smallpeg: the function must be "toJxl", got ${show(fn)}`);
    return input.length > MAX_JPEG_BYTES ? "too-large" : REASONS[glue.why_not(input)];
  }

  return { toJxl, whyNot };
}
