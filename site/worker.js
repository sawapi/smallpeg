// Runs the npm package's browser entry off the main thread.
import { init, encode, optimize, stripMetadata, fitWithin, resize } from "./pkg/dist/web.mjs";
import { displayP3Profile } from "./p3.js";

let p3Profile;

// An answer about the file or the network, not a crash: the engine is
// still good, and the page keeps this worker.
class Refusal extends Error {}

// The JPEG XL converter is a wasm module of its own, loaded the first
// time it is asked for.
let jxl;
async function loadJxl() {
  jxl ??= import("./pkg/dist/jxl-web.mjs").then(async (m) => {
    await m.init();
    return m;
  });
  try {
    return await jxl;
  } catch (e) {
    jxl = undefined; // try again next time
    throw new Refusal("Couldn't load the JPEG XL converter: " + ((e && e.message) || e));
  }
}

init().then(
  () => postMessage({ ready: true }),
  (e) => postMessage({ ready: false, error: String((e && e.message) || e) }),
);

function compress({ input, width, height, quality, fullChroma, maxSide, p3 }) {
  // Canvas pixels are RGBA; encode() flattens alpha onto white itself.
  const rgba = new Uint8Array(input);
  let image = { data: rgba, width, height, channels: 4 };
  if (maxSide > 0) {
    const [w, h] = fitWithin(width, height, maxSide, maxSide);
    if (w !== width || h !== height) {
      // The linear-light filter takes no alpha: flatten first.
      const rgb = new Uint8Array(width * height * 3);
      for (let i = 0, j = 0; i < rgba.length; i += 4, j += 3) {
        const a = rgba[i + 3];
        for (let c = 0; c < 3; c++) rgb[j + c] = Math.round((rgba[i + c] * a + 255 * (255 - a)) / 255);
      }
      image = resize({ data: rgb, width, height, channels: 3 }, w, h, { linear: true });
    }
  }
  // Display P3 pixels need their profile, or they are read as sRGB.
  const iccProfile = p3 ? (p3Profile ??= displayP3Profile()) : undefined;
  return encode(image, { quality, fullColor: fullChroma, iccProfile });
}

onmessage = async ({ data }) => {
  try {
    const converter = data.jxl ? await loadJxl() : null;
    const t0 = performance.now(); // the work, not the download
    let out;
    let restorable = false;
    let kept = false;
    if (converter) {
      const res = converter.toJxl(new Uint8Array(data.input));
      if (!res && data.width * data.height > 100e6) throw new Refusal("This JPEG is over the 100 megapixels this page converts.");
      if (!res) throw new Refusal("This JPEG can't be converted to JPEG XL. Turn off JPEG XL to compress it as a JPEG.");
      out = res.data;
      restorable = res.reconstruction;
    } else if (data.lossless) {
      const input = new Uint8Array(data.input);
      const opt = optimize(input);
      if (!opt && data.width * data.height > 100e6) throw new Refusal("This JPEG is over the 100 megapixels this page re-codes.");
      if (!opt) throw new Refusal("This JPEG uses a coding that can't be re-coded losslessly. Turn off Lossless to re-encode it.");
      // Lossless promises the metadata is gone, so never fall back to a
      // copy that still has it: when re-coding does not pay, use the
      // original with its metadata removed instead.
      const clean = stripMetadata(opt);
      const plain = stripMetadata(input);
      if (!clean || !plain) throw new Refusal("Couldn't remove the metadata from this JPEG.");
      out = plain.byteLength < clean.byteLength ? plain : clean;
    } else {
      out = compress(data);
      // When the original image is no larger, it is the better one: hand
      // that back, without its metadata (as in any re-encoded file).
      const plain = data.original && stripMetadata(new Uint8Array(data.original));
      if (plain && plain.byteLength <= out.byteLength) {
        out = plain;
        kept = true;
      }
    }
    const buf = out.buffer.slice(out.byteOffset, out.byteOffset + out.byteLength);
    postMessage({ id: data.id, ok: true, output: buf, restorable, kept, ms: performance.now() - t0 }, [buf]);
  } catch (e) {
    postMessage({ id: data.id, ok: false, usable: e instanceof Refusal, error: String((e && e.message) || e) });
  }
};
