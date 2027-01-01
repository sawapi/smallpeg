// The typed API of the `smallpeg/from-jxl` entry points, which have a wasm
// module of their own.

import { type Bytes, owned, show } from "./core.mjs";
import type { MAX_JXL_INPUT } from "./protocol.mjs";

export type { Bytes };

// By the number the wasm gives (`reason` in wasm/src/lib.rs).
const REASONS = [undefined, "not-jxl", "damaged", "unsupported", "too-large"] as const;

/**
 * Why `fromJxl` returned `undefined` for a file:
 *
 * - `"not-jxl"`: it does not start as a JPEG XL file does.
 * - `"damaged"`: it is cut short or contradicts itself.
 * - `"unsupported"`: it may be fine, but does not hold a JPEG this can get
 *   back: it was made without the reconstruction data, or by another
 *   program.
 * - `"too-large"`: it has over 100 megapixels or 128 scans, or is over
 *   512 MB.
 *
 * More may be added.
 */
export type Reason = NonNullable<(typeof REASONS)[number]>;

// Property (not method) syntax, so parameters are compared strictly.
export interface FromJxlBindings {
  from_jxl: (jxl: Uint8Array) => Uint8Array | undefined;
  why_not: (jxl: Uint8Array) => number;
}

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;

/**
 * For each glue function, whether its parameter list is exactly the one
 * in `FromJxlBindings`. The entry points assert it is all `true`.
 */
export type FromJxlParamsMatch<G extends Pick<FromJxlBindings, keyof FromJxlBindings>> = {
  [K in keyof FromJxlBindings]: Same<Parameters<G[K]>, Parameters<FromJxlBindings[K]>>;
};

/** The functions both entry points export. */
export interface FromJxlApi {
  fromJxl(jxl: Uint8Array): Bytes | undefined;
  whyNot(jxl: Uint8Array, fn: "fromJxl"): Reason | undefined;
}

/** The largest file `fromJxl` takes, in bytes: as much as `toJxl` does. */
const MAX_JXL_BYTES: typeof MAX_JXL_INPUT = 536_870_912; // 512 MiB

function jxlBytes(jxl: Uint8Array): Uint8Array {
  if (!(jxl instanceof Uint8Array)) {
    throw new TypeError("smallpeg: the JPEG XL file must be a Uint8Array (a Node Buffer is fine)");
  }
  return jxl;
}

export function makeFromJxlApi(glue: FromJxlBindings, ensureReady: () => void = () => {}): FromJxlApi {
  function fromJxl(jxl: Uint8Array): Bytes | undefined {
    ensureReady();
    const input = jxlBytes(jxl);
    if (input.length > MAX_JXL_BYTES) return undefined;
    const out = glue.from_jxl(input);
    return out && owned(out);
  }

  function whyNot(jxl: Uint8Array, fn: "fromJxl"): Reason | undefined {
    ensureReady();
    const input = jxlBytes(jxl);
    if (fn !== "fromJxl") throw new TypeError(`smallpeg: the function must be "fromJxl", got ${show(fn)}`);
    return input.length > MAX_JXL_BYTES ? "too-large" : REASONS[glue.why_not(input)];
  }

  return { fromJxl, whyNot };
}
