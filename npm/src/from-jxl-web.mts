// Browser (and bundler) entry point for `smallpeg/from-jxl`: its wasm has to
// be fetched and instantiated with `await init()` (or `initSync()`) before
// the first call. It is a module of its own, separate from the main one.

import initWasm, * as glue from "../from-jxl-web/smallpeg_from_jxl_wasm.js";
import { type FromJxlApi, type FromJxlParamsMatch, makeFromJxlApi } from "./from-jxl-core.mjs";
import { makeLoader } from "./load.mjs";

// Fails to compile if the glue's parameters drift from what from-jxl-core expects.
type Assert<T extends { [K in keyof T]: true }> = T;
type _Check = Assert<FromJxlParamsMatch<typeof glue>>;

/**
 * Where to load the `.wasm` from: a URL (string or `URL`), a `Request`, a
 * `Response` or a promise of one (e.g. `fetch(url)`), the bytes, or a
 * compiled `WebAssembly.Module`. Typed loosely so the declarations need no
 * DOM types.
 */
export type WasmSource = string | object;

/** What {@link initSync} takes: the bytes or a compiled `WebAssembly.Module`. */
export type WasmModuleSource = object;

// Says whose init, since the main entry points have another.
const loader = makeLoader(
  initWasm as never,
  glue.initSync as never,
  "smallpeg: call `await init()` from smallpeg/from-jxl before using it in the browser",
);

/**
 * Load the wasm. Call (and await) it once before `fromJxl`; later calls
 * return the same promise, and a failed load can be retried.
 *
 * By default the file is fetched from `from-jxl-web/smallpeg_from_jxl_wasm_bg.wasm`
 * inside the package (bundlers that understand
 * `new URL(..., import.meta.url)` copy it). Pass `wasm` to load it from
 * elsewhere. It is not the main entry points' file: each has its own.
 */
export function init(wasm?: WasmSource): Promise<void> {
  return loader.init(wasm);
}

/**
 * Load the wasm synchronously from bytes you already have (or a compiled
 * `WebAssembly.Module`). Browsers may refuse to compile a module
 * synchronously on the main thread; use it in workers, or prefer
 * {@link init}.
 */
export function initSync(wasm: WasmModuleSource): void {
  loader.initSync(wasm);
}

export default init;

const api = makeFromJxlApi(glue, loader.ensureReady);

export type { Bytes, Reason } from "./from-jxl-core.mjs";

/**
 * Get the original JPEG back, byte for byte, from a JPEG XL file that
 * `toJxl` of `smallpeg/jxl` made (any version since 0.16.0), or the
 * command. `undefined` for a file made without the reconstruction data
 * (`reconstruction` in the result of `toJxl` says whether it is there),
 * most JPEG XL files from other programs, files over 512 MB, and input
 * this cannot read ({@link whyNot} says which). It is not a general
 * JPEG XL decoder.
 *
 * The file has no checksum for the JPEG: most damage gives `undefined`,
 * but some changes the JPEG unnoticed.
 *
 * @throws {TypeError} for arguments of the wrong kind.
 */
export const fromJxl: FromJxlApi["fromJxl"] = api.fromJxl;

/**
 * Why `fromJxl` returned `undefined` for a file, or `undefined` for one it
 * takes. It tries the file again to find out, so ask only after it was
 * refused.
 *
 * ```js
 * const jpeg = fromJxl(jxl);
 * if (!jpeg) console.log(whyNot(jxl, "fromJxl"));
 * ```
 *
 * @throws {TypeError} for arguments of the wrong kind.
 */
export const whyNot: FromJxlApi["whyNot"] = api.whyNot;
