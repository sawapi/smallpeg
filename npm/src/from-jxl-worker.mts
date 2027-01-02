// Worker entry point for `smallpeg/from-jxl` (browsers and bundlers): its
// functions run in a Web Worker, which loads that entry point's wasm.

import type { FromJxlApi } from "./from-jxl-core.mjs";
import { fromJxlNames, type InWorker, jxlArgs } from "./protocol.mjs";
import { startWorker, type WorkerOptions } from "./worker-start.mjs";

export type { Bytes, Reason } from "./from-jxl-core.mjs";
export type { WorkerOptions } from "./worker-start.mjs";

/** `fromJxl` and `whyNot` run in a worker, with the worker's `ready` and `terminate`. */
export type FromJxlWorkerApi = InWorker<FromJxlApi>;

/**
 * Start a Web Worker that runs `fromJxl` and `whyNot`, and return them as
 * functions that take the same arguments and return a promise. The worker
 * loads the wasm of `smallpeg/from-jxl` by itself; there is no `init` to
 * call.
 *
 * The file is copied to the worker (your buffer stays usable), unless
 * `fromJxl` refuses it anyway for being over the 512 MB limit; the JPEG is
 * moved back without a copy. Calls on one worker run one at a time, in
 * order. Errors reject the promise with the same kind of error the
 * function throws. `wasm` in the options is the file of
 * `smallpeg/from-jxl` (`from-jxl-web/smallpeg_from_jxl_wasm_bg.wasm`).
 *
 * @throws {TypeError} where Web Workers are not available (such as Node).
 */
export function createWorker(options?: WorkerOptions): FromJxlWorkerApi {
  return startWorker<FromJxlApi>(
    options,
    fromJxlNames,
    // Written out in full so bundlers see the worker and bundle it.
    () => new Worker(new URL("./from-jxl-worker-main.mjs", import.meta.url), { type: "module" }),
    "./from-jxl-worker-main.mjs",
    jxlArgs,
  );
}
