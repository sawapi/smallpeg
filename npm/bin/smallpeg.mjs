#!/usr/bin/env node
import { randomUUID } from "node:crypto";
import { chmodSync, existsSync, lstatSync, readFileSync, realpathSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { buffer } from "node:stream/consumers";
import { parseArgs } from "node:util";
import { applyOrientation, decode, encode, fitWithin, iccProfile, info, optimize, resize, whyNot } from "../dist/node.mjs";

const usage = `smallpeg - make a JPEG smaller

usage:
  smallpeg <in.jpg> -o <out.jpg> [options]
  smallpeg <in.jpg> -o <out.jxl>
  smallpeg <in.jxl> -o <out.jpg>

A - in place of a file is standard input or output (always a JPEG).

Without options, not a pixel changes and the metadata is kept. With any of
these the image is encoded again, upright, without its metadata except the
color profile:
  -q, --quality <n>  JPEG quality, 1 to 100 (default: 80)
  --max-width <n>    reduce to at most this many pixels wide
  --max-height <n>   reduce to at most this many pixels high

A name that ends in .jxl makes a JPEG XL file: the same image, smaller
still, from which the original JPEG can be had back: give that file as the
input. (Files of other programs are seldom taken.)

other options:
  -o, --output <file>
  -h, --help
  -v, --version`;

/** Ends the program with a one-line message. */
class Failure extends Error {}

function parse(argv) {
  try {
    return parseArgs({
      args: argv,
      allowPositionals: true,
      options: {
        output: { type: "string", short: "o" },
        quality: { type: "string", short: "q" },
        "max-width": { type: "string" },
        "max-height": { type: "string" },
        help: { type: "boolean", short: "h" },
        version: { type: "boolean", short: "v" },
      },
    });
  } catch (e) {
    throw new Failure(`${e.message.split("\n")[0]}\nSee smallpeg --help.`);
  }
}

function integer(values, name, max) {
  const text = values[name];
  if (text === undefined) return undefined;
  const n = Number(text);
  if (!/^\d+$/.test(text) || n < 1 || n > max) {
    throw new Failure(`--${name} must be a whole number from 1 to ${max}`);
  }
  return n;
}

// Write through a temporary file in the same directory, renamed over the
// target once complete, so that a failed write never leaves half a file,
// even when the output is the input. A symlink is followed, and a file
// that is there keeps its permissions.
function writeReplacing(path, data) {
  let target = path;
  try {
    target = realpathSync(path);
  } catch {
    // A symlink to a file that is not there yet: nothing to protect.
    if (lstatSync(path, { throwIfNoEntry: false })?.isSymbolicLink()) return writeFileSync(path, data);
  }
  let mode;
  try {
    const stat = statSync(target);
    // Renaming over a device such as /dev/null is not what was asked for.
    if (!stat.isFile()) return writeFileSync(target, data);
    mode = stat.mode & 0o7777;
  } catch (e) {
    if (e.code !== "ENOENT") throw e;
  }
  // Not the process id: containers that share a directory can have the same.
  const tmp = join(dirname(target), `.smallpeg-${randomUUID()}.tmp`);
  try {
    writeFileSync(tmp, data, { flag: "wx", flush: true });
    if (mode !== undefined) chmodSync(tmp, mode);
    renameSync(tmp, target);
  } catch (e) {
    rmSync(tmp, { force: true });
    // Not the name of the temporary file, which says nothing to anyone.
    if (e.code === "ENOENT" && !existsSync(dirname(target))) throw new Failure(`${path}: there is no folder ${dirname(target)}`);
    if (e.syscall) throw new Failure(`${path}: cannot be written (${e.code})`);
    throw e;
  }
}

function writeStdout(data) {
  return new Promise((resolve, reject) => {
    process.stdout.on("error", reject);
    process.stdout.write(data, (e) => (e ? reject(e) : resolve()));
  });
}

function encodeAgain(jpeg, quality = 80, maxWidth = 65535, maxHeight = 65535) {
  const decoded = decode(jpeg);
  if (!decoded) return undefined;
  let image = applyOrientation(decoded, info(jpeg)?.orientation ?? 1);
  const [width, height] = fitWithin(image.width, image.height, maxWidth, maxHeight);
  image = resize(image, width, height);
  return encode(image, { quality, iccProfile: iccProfile(jpeg) });
}

// Names that promise a format this does not write. (Any other name gets a
// JPEG.)
const OTHER_FORMATS = (
  ".apng .avif .avifs .bmp .dng .eps .exr .gif .heic .heics .heif .ico .j2k .jls .jp2 .jpx .jxr " +
  ".pam .pbm .pdf .pgm .png .pnm .ppm .psd .qoi .svg .tga .tif .tiff .webp"
).split(" ");

// Why `input` was refused, for the person who gave it: `why` as `whyNot`
// has it.
function refusal(input, why, again, toJxl) {
  switch (why) {
    case "not-jpeg":
      return "not a JPEG";
    case "damaged":
      return "the JPEG is damaged or incomplete";
    case "too-large": {
      const { width, height } = info(input) ?? {};
      if (width * height > 100_000_000) return `${width} x ${height} is over the limit of 100 megapixels`;
      return "the JPEG is over the limits of what smallpeg takes";
    }
    default:
      if (toJxl && !whyNot(input, "optimize")) {
        if (info(input)?.components === 4) return "a CMYK JPEG cannot be converted to JPEG XL";
        return "a kind of JPEG that cannot be converted to JPEG XL";
      }
      if (again && info(input)?.components === 4 && !whyNot(input, "optimize")) {
        return "a CMYK JPEG cannot be encoded again; leave the options out to make it smaller as it is";
      }
      return "a kind of JPEG smallpeg cannot handle";
  }
}

// Whether to get a JPEG back from `input`: by what it is, or for a file
// that is neither, by its name.
function isJxl(input, name) {
  const starts = (...bytes) => bytes.every((b, i) => input[i] === b);
  if (starts(0xff, 0x0a) || starts(0, 0, 0, 12, 0x4a, 0x58, 0x4c, 0x20)) return true;
  return /\.jxl$/i.test(name) && !starts(0xff, 0xd8);
}

// Why there is no JPEG to be had back: `why` as `whyNot` of from-jxl has it.
function noJpeg(why) {
  switch (why) {
    case "not-jxl":
      return "not a JPEG XL file";
    case "damaged":
      return "the JPEG XL file is damaged or incomplete";
    case "too-large":
      return "the JPEG XL file is over the limits of what smallpeg takes";
    default:
      return "no JPEG can be had back from this JPEG XL file; smallpeg reads only those it made from a JPEG";
  }
}

async function main() {
  const { values, positionals } = parse(process.argv.slice(2));
  if (values.help || process.argv.length === 2) {
    console.log(usage);
    return;
  }
  if (values.version) {
    console.log(JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version);
    return;
  }
  if (positionals.length !== 1) {
    throw new Failure(`give one input file, not ${positionals.length}\nSee smallpeg --help.`);
  }
  if (!values.output) throw new Failure("say where to write the result: -o <out.jpg>");
  const quality = integer(values, "quality", 100);
  const maxWidth = integer(values, "max-width", 65535);
  const maxHeight = integer(values, "max-height", 65535);
  const again = (quality ?? maxWidth ?? maxHeight) !== undefined;

  // Of the whole name, so that `.jxl` alone counts too (not for `extname`).
  const extension = /\.[^.]*$/.exec(basename(values.output).toLowerCase())?.[0];
  if (OTHER_FORMATS.includes(extension)) {
    throw new Failure(`cannot write ${extension} files, only .jpg and .jxl`);
  }
  const toJxl = extension === ".jxl";
  if (toJxl && again) {
    throw new Failure("a .jxl file keeps the image as it is: leave out --quality, --max-width and --max-height");
  }

  const input = positionals[0] === "-" ? await buffer(process.stdin) : readFileSync(positionals[0]);
  const back = isJxl(input, positionals[0]);
  if (back && toJxl) throw new Failure(`${positionals[0]}: already a JPEG XL file; give the output a .jpg name to get the JPEG back`);
  if (back && again) {
    throw new Failure("a .jxl file gives the original JPEG back as it was: leave out --quality, --max-width and --max-height");
  }
  // Their wasm is a module of its own each, loaded only when needed.
  const fromJxl = back ? await import("../dist/from-jxl-node.mjs") : undefined;
  const jxl = toJxl ? await import("../dist/jxl-node.mjs") : undefined;
  const converted = jxl?.toJxl(input);
  let output = back ? fromJxl.fromJxl(input) : toJxl ? converted?.data : again ? encodeAgain(input, quality, maxWidth, maxHeight) : optimize(input);
  if (!output && back) throw new Failure(`${positionals[0]}: ${noJpeg(fromJxl.whyNot(input, "fromJxl"))}`);
  if (!output) {
    const why = toJxl ? jxl.whyNot(input, "toJxl") : whyNot(input, again ? "decode" : "optimize");
    throw new Failure(`${positionals[0]}: ${refusal(input, why, again, toJxl)}`);
  }
  let note = "";
  if (back) {
    note = "; the original JPEG";
  } else if (toJxl) {
    if (!converted.reconstruction) note = "; the original JPEG cannot be had back from it, so keep that too";
    else if (output.length >= input.length) note = "; small JPEGs can come out larger as JPEG XL";
  } else if (output.length >= input.length) {
    if (again) {
      note = "; to make it smaller, lower --quality or leave the options out";
    } else {
      output = input;
      note = "; already as small as it gets, copied as it is";
    }
  }
  // The result on standard output leaves the line below to standard error.
  const toStdout = ["-", "/dev/stdout", "/dev/fd/1", "/proc/self/fd/1"].includes(values.output);
  if (toStdout) await writeStdout(output);
  else writeReplacing(values.output, output);
  const change = (output.length / input.length - 1) * 100;
  const percent = `${change > 0 ? "+" : ""}${change.toFixed(1).replace(/^-0\.0$/, "0.0")}%`;
  (toStdout ? console.error : console.log)(`${input.length} -> ${output.length} bytes (${percent})${note}`);
}

try {
  await main();
} catch (e) {
  // A file that cannot be read or written, too, takes one line.
  const file = typeof e?.code === "string" && (e.syscall || e.code === "ERR_FS_FILE_TOO_LARGE");
  if (!(e instanceof Failure) && !file) throw e;
  console.error(`smallpeg: ${e.message}`);
  process.exitCode = 1;
}
