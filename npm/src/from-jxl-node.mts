// Node entry point for `smallpeg/from-jxl`: the wasm is loaded synchronously
// when this module is imported. `init`, `initSync` and the default export
// mirror the browser build; their arguments are ignored.

import * as glue from "../from-jxl-node/smallpeg_from_jxl_wasm.js";
import { type FromJxlApi, type FromJxlParamsMatch, makeFromJxlApi } from "./from-jxl-core.mjs";

// Fails to compile if the glue's parameters drift from what from-jxl-core expects.
type Assert<T extends { [K in keyof T]: true }> = T;
type _Check = Assert<FromJxlParamsMatch<typeof glue>>;

const api = makeFromJxlApi(glue);

/** Does nothing in Node; present so code shared with the browser build can always `await init()`. */
export async function init(_wasm?: unknown): Promise<void> {}

/** Does nothing in Node; present so code shared with the browser build can call `initSync(bytes)`. */
export function initSync(_module?: unknown): void {}

export default init;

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
