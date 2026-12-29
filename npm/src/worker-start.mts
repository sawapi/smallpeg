// What the worker entry points share: checking the options, starting the
// worker script, and wiring it to the protocol. Not an entry point.

import { connectFns, transferables, type InWorker, type Port } from "./protocol.mjs";

/** Options for `createWorker`. */
export interface WorkerOptions {
  /**
   * Where the worker loads the `.wasm` from: a URL (string or `URL`,
   * relative ones resolved against the page), the bytes (`ArrayBuffer` or
   * `Uint8Array`, copied), or a compiled `WebAssembly.Module`. Unlike
   * `init`, a `Response` or a promise cannot be sent to a worker. By
   * default, the file inside the package. Typed loosely so the
   * declarations need no DOM types.
   */
  wasm?: string | object | undefined;
}

// What can be sent to the worker for init(), with URLs made absolute (a
// relative one would resolve against the worker's script, and a URL
// object cannot be cloned). undefined when `wasm` is none of those.
function wasmSource(wasm: unknown): { value: unknown } | undefined {
  if (wasm === undefined) return { value: undefined };
  if (typeof wasm === "string" || (typeof URL !== "undefined" && wasm instanceof URL)) {
    // As the page resolves it (a <base> element included); in a worker,
    // against the worker's own location.
    const g = globalThis as { document?: { baseURI: string }; location?: { href: string } };
    const base = g.document?.baseURI ?? g.location?.href;
    try {
      return { value: new URL(wasm, base).href };
    } catch {
      return undefined; // not a URL
    }
  }
  if (
    wasm instanceof ArrayBuffer ||
    wasm instanceof Uint8Array ||
    (typeof WebAssembly !== "undefined" && wasm instanceof WebAssembly.Module)
  ) {
    return { value: wasm };
  }
  return undefined;
}

// The part of a `Worker` used here: the declarations need no DOM types.
interface Started extends Port {
  terminate(): void;
  onerror: ((event: { message?: string; preventDefault(): void }) => void) | null;
}

/**
 * Start a worker and return its client for the functions named in `fns`.
 * `spawn` starts the script from this package's origin (each entry point
 * writes its `new Worker(new URL(...))` out, for bundlers to see);
 * `script` is that script's name beside this file, for the other way
 * below. `prepare` is `connectFns`'s.
 */
export function startWorker<A>(
  options: WorkerOptions | undefined,
  fns: readonly (keyof A & string)[],
  spawn: () => object,
  script: string,
  prepare?: (fn: string, args: unknown[]) => unknown[],
): InWorker<A> {
  // A client with no worker, whose `ready` and every call reject with `e`.
  const failed = (e: Error): InWorker<A> => {
    const none: Port = { postMessage() {}, onmessage: null, onmessageerror: null };
    const c = connectFns<A>(none, undefined, () => {}, fns);
    c.fail(e);
    return c.api;
  };
  if (typeof Worker === "undefined") throw new TypeError("smallpeg: createWorker needs Web Workers");
  if (options !== undefined && (typeof options !== "object" || options === null || Array.isArray(options))) {
    return failed(new TypeError("smallpeg: options must be an object"));
  }
  let source: { value: unknown } | undefined;
  try {
    source = wasmSource(options?.wasm);
  } catch (e) {
    // A getter or proxy that throws: a rejection like any other failure.
    return failed(e instanceof Error ? e : new TypeError(String(e)));
  }
  if (!source) {
    return failed(
      new TypeError("smallpeg: wasm must be a URL, an ArrayBuffer, a Uint8Array or a WebAssembly.Module"),
    );
  }
  // A worker script must come from the page's origin. Loaded from another
  // one (a CDN), start a same-origin worker that imports it; module
  // imports may cross origins (with CORS). Whether that is needed cannot
  // be told beforehand (bundlers put the script where they like), so the
  // direct way is tried first. Some browsers throw where it is not
  // allowed; others report an error on the worker, before it said anything.
  const throughBlob = (): Started => {
    // Not a literal in `new URL`: bundlers would copy the file unbundled.
    // The comment keeps webpack from warning that it cannot tell the file.
    const href = new URL(/* webpackIgnore: true */ script, import.meta.url).href;
    const blob = new Blob([`import ${JSON.stringify(href)};`], { type: "text/javascript" });
    const url = URL.createObjectURL(blob);
    try {
      return new Worker(url, { type: "module" }) as unknown as Started;
    } finally {
      // The worker has its own reference to the script once created.
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
  };
  let worker: Started;
  let direct = true;
  let heard = false; // the worker has answered: it runs
  let over = false; // terminated by the caller
  let reason = ""; // what the first error said, if anything
  // Until it answers, what a second worker would need again: the init
  // message, and the calls, copied when made as postMessage would.
  let opened = false;
  let init: { wasm: unknown } | undefined;
  let held: { id: number; args: unknown[] }[] = [];
  const port: Port = {
    onmessage: null,
    onmessageerror: null,
    postMessage(message, transfer) {
      if (!opened) {
        opened = true;
        const { wasm } = message as { wasm: unknown };
        try {
          worker.postMessage(message, []); // not moved: it may be sent again
          // The caller may change its bytes meanwhile.
          const copy =
            wasm instanceof ArrayBuffer ? wasm.slice(0) : wasm instanceof Uint8Array ? new Uint8Array(wasm) : wasm;
          if (direct) init = { ...(message as object), wasm: copy };
        } catch (e) {
          stop(); // it cannot be opened, here or in a second worker
          throw e;
        }
      } else if (heard) {
        worker.postMessage(message, transfer);
      } else {
        held.push(structuredClone(message, { transfer }) as { id: number; args: unknown[] });
      }
    },
  };
  const attach = (w: Started): void => {
    worker = w;
    w.onmessage = (e) => {
      if (!heard) {
        heard = true;
        init = undefined;
        const calls = held;
        held = [];
        for (const m of calls) {
          try {
            w.postMessage(m, [...new Set(m.args.flatMap(transferables))]);
          } catch (x) {
            // Out of memory, say. That call fails; the others go on.
            const error = { name: "Error", message: `smallpeg: a call could not be sent: ${String(x)}` };
            port.onmessage?.({ data: { type: "error", id: m.id, error } });
          }
        }
      }
      port.onmessage?.(e);
    };
    w.onmessageerror = (e) => port.onmessageerror?.(e);
    w.onerror = (e) => {
      e.preventDefault();
      if (over) return;
      // The second worker may fail without a word where the first gave one.
      reason = e.message || reason;
      const error = new Error("smallpeg: the worker failed" + (reason ? `: ${reason}` : " to start"));
      if (direct && !heard) {
        direct = false;
        w.onmessage = w.onmessageerror = null;
        w.onerror = (late) => late.preventDefault();
        w.terminate();
        try {
          attach(throughBlob());
          worker.postMessage(init, []);
          return;
        } catch {
          // the first reason is the one to give
        }
      }
      held = [];
      worker.terminate(); // nothing uses it any more
      c.fail(error);
    };
  };
  try {
    attach(spawn() as Started);
  } catch (e) {
    direct = false;
    try {
      attach(throughBlob());
    } catch {
      return failed(
        new Error("smallpeg: the worker failed to start" + (e instanceof Error ? `: ${e.message}` : "")),
      );
    }
  }
  const stop = (): void => {
    over = true;
    held = [];
    worker.terminate();
  };
  const c = connectFns<A>(port, source.value, stop, fns, prepare);
  return c.api;
}
