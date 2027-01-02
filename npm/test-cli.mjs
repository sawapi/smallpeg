// The `smallpeg` command, run as npx does: through a symlink.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { decode, encode, iccProfile, info } from "smallpeg";
import { toJxl } from "smallpeg/jxl";

const dir = mkdtempSync(join(tmpdir(), "smallpeg-cli-"));
const at = (name) => join(dir, name);
try {
  const windows = process.platform === "win32";
  const script = fileURLToPath(new URL("bin/smallpeg.mjs", import.meta.url));
  const command = windows ? script : at("smallpeg");
  if (!windows) symlinkSync(script, command);
  const run = (...args) => spawnSync(process.execPath, [command, ...args], { cwd: dir, encoding: "utf8" });
  const works = (...args) => {
    const r = run(...args);
    assert.equal(r.status, 0, r.stderr);
    assert.equal(r.stderr, "");
    return r.stdout;
  };
  const fails = (pattern, ...args) => {
    const r = run(...args);
    assert.equal(r.status, 1, `${args}`);
    assert.match(r.stderr, pattern);
    assert.match(r.stderr, /^smallpeg: /);
    assert.doesNotMatch(r.stderr, /\n {4}at /, "no stack trace");
    assert.equal(r.stdout, "");
  };

  // A photo-like image, lying on its side by its EXIF orientation (6),
  // with a color profile.
  const [width, height] = [160, 96];
  const data = new Uint8Array(width * height * 3);
  for (let i = 0; i < data.length; i++) data[i] = 128 + 90 * Math.sin(i / 97) + ((i * 7919) % 23);
  const profile = new Uint8Array(300).fill(7);
  const plain = encode({ data, width, height }, { quality: 95, iccProfile: profile });
  const exif = [0xff, 0xe1, 0, 34, ...Buffer.from("Exif\0\0II*\0"), 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0];
  const input = Buffer.concat([plain.subarray(0, 2), Buffer.from(exif), plain.subarray(2)]);
  assert.equal(info(input).orientation, 6);
  writeFileSync(at("in.jpg"), input);

  // Without options: the same pixels and metadata.
  assert.match(works("in.jpg", "-o", "out.jpg"), /^\d+ -> \d+ bytes \(/);
  const same = readFileSync(at("out.jpg"));
  assert.ok(same.length <= input.length);
  assert.deepEqual(decode(same), decode(input));
  assert.equal(info(same).orientation, 6);
  // Again: nothing left to gain, so the file is copied.
  const twice = works("out.jpg", "-o", "again.jpg");
  assert.ok(readFileSync(at("again.jpg")).length <= same.length, twice);

  // Encoded again: upright, with the profile, inside the box.
  works("in.jpg", "--output", "small.jpg", "--quality", "50", "--max-width", "48");
  const small = readFileSync(at("small.jpg"));
  assert.deepEqual({ ...info(small), progressive: 0 }, { width: 48, height: 80, components: 3, progressive: 0, orientation: 1 });
  assert.deepEqual(iccProfile(small), profile);
  works("in.jpg", "-o", "low.jpg", "--max-height=40");
  assert.equal(info(readFileSync(at("low.jpg"))).height, 40);
  // Never enlarged.
  works("in.jpg", "-o", "wide.jpg", "--max-width", "5000");
  assert.equal(info(readFileSync(at("wide.jpg"))).width, 96);
  assert.match(works("small.jpg", "-o", "big.jpg", "--quality", "100"), /\(\+.*lower --quality/);

  // To JPEG XL, by the name of the output.
  for (const name of ["out.jxl", "OUT2.JXL", ".jxl"]) {
    assert.match(works("in.jpg", "-o", name), /^\d+ -> \d+ bytes \(-[\d.]+%\)\n$/);
    assert.ok(readFileSync(at(name)).equals(toJxl(input).data));
  }
  writeFileSync(at("tiny.jpg"), encode({ data: data.subarray(0, 8 * 8), width: 8, height: 8, channels: 1 }));
  assert.match(works("tiny.jpg", "-o", "tiny.jxl"), /\(\+.*; small JPEGs can come out larger as JPEG XL$/m);
  // Without what rebuilds the JPEG where the format cannot describe it:
  // here a grayscale frame header with sampling factors it does not have.
  const gray = Buffer.from(encode({ data: data.subarray(0, width * height), width, height, channels: 1 }));
  gray[gray.findIndex((b, i) => b === 0xff && (gray[i + 1] === 0xc0 || gray[i + 1] === 0xc2)) + 11] = 0x41;
  writeFileSync(at("gray.jpg"), gray);
  assert.match(works("gray.jpg", "-o", "gray.jxl"), /; the original JPEG cannot be had back from it, so keep that too$/m);

  // And back: by what the file is, whatever its name.
  assert.match(works("out.jxl", "-o", "back.jpg"), /^\d+ -> \d+ bytes \(\+[\d.]+%\); the original JPEG\n$/);
  assert.ok(readFileSync(at("back.jpg")).equals(input));
  writeFileSync(at("named.jpg"), readFileSync(at("out.jxl")));
  works("named.jpg", "-o", "named.jpg");
  assert.ok(readFileSync(at("named.jpg")).equals(input));
  // A JPEG by the name of .jxl is still one.
  writeFileSync(at("jpeg.jxl"), input);
  assert.doesNotMatch(works("jpeg.jxl", "-o", "jpeg.jpg"), /original/);

  // Over the input itself, keeping its permissions; no file left behind.
  writeFileSync(at("self.jpg"), input);
  if (!windows) chmodSync(at("self.jpg"), 0o600);
  works("self.jpg", "-o", "self.jpg", "--quality", "60");
  assert.ok(statSync(at("self.jpg")).size < input.length);
  if (!windows) assert.equal(statSync(at("self.jpg")).mode & 0o777, 0o600);

  // Through pipes: only the JPEG on standard output.
  const piped = (stdin, ...args) => spawnSync(process.execPath, [command, ...args], { cwd: dir, input: stdin });
  for (const args of [["in.jpg", "-o", "-"], ["-", "-o", "-"], ...(windows ? [] : [["in.jpg", "-o", "/dev/stdout"], ["in.jpg", "-o", "/dev/fd/1"]])]) {
    const r = piped(input, ...args);
    assert.equal(r.status, 0, `${r.stderr}`);
    assert.ok(r.stdout.equals(same), `${args}`);
    assert.match(`${r.stderr}`, /^\d+ -> \d+ bytes \(.*\n$/);
  }
  const restored = piped(readFileSync(at("out.jxl")), "-", "-o", "-");
  assert.ok(restored.stdout.equals(input), `${restored.stderr}`);
  assert.match(works("in.jpg", "-o", "out.jpg"), /bytes/);
  assert.ok(!existsSync(at("-")));
  const bad = piped("not a JPEG", "-", "-o", "-");
  assert.deepEqual([bad.status, bad.stdout.length], [1, 0]);

  // A name as long as file names can be, and a symlink to a file that is
  // not there yet.
  const long = `${"a".repeat(251)}.jpg`;
  if (!windows) {
    works("in.jpg", "-o", long);
    symlinkSync("later.jpg", at("link.jpg"));
    works("in.jpg", "-o", "link.jpg");
    assert.ok(readFileSync(at("later.jpg")).equals(same));
    assert.ok(readFileSync(at("link.jpg")).equals(same));
  }

  // Two processes with the same id (containers sharing a directory) do not
  // meet in a temporary file, one left behind included.
  const sameId = at("same-id.mjs");
  writeFileSync(sameId, `Object.defineProperty(process, "pid", { value: 7 });`);
  writeFileSync(at(".smallpeg-7.tmp"), "left behind");
  const seven = spawnSync(process.execPath, ["--import", pathToFileURL(sameId).href, command, "in.jpg", "-o", "seven.jpg"], { cwd: dir, encoding: "utf8" });
  assert.equal(seven.status, 0, seven.stderr);
  assert.ok(readFileSync(at("seven.jpg")).equals(same));
  assert.equal(readFileSync(at(".smallpeg-7.tmp"), "utf8"), "left behind");
  rmSync(at(".smallpeg-7.tmp"));

  // Mistakes: one line, and nothing written.
  writeFileSync(at("text.jpg"), "not a JPEG");
  fails(/say where to write/, "in.jpg");
  fails(/not a JPEG/, "text.jpg", "-o", "no.jpg");
  fails(/not a JPEG/, "text.jpg", "-o", "no.jpg", "--quality", "50");
  writeFileSync(at("cut.jpg"), readFileSync(at("in.jpg")).subarray(0, 300));
  fails(/cut\.jpg: the JPEG is damaged or incomplete$/m, "cut.jpg", "-o", "no.jpg");
  fails(/cut\.jpg: the JPEG is damaged or incomplete$/m, "cut.jpg", "-o", "no.jpg", "--quality", "50");
  writeFileSync(at("cmyk.jpg"), readFileSync(new URL("../fuzz/seeds/cmyk.jpg", import.meta.url)));
  fails(/CMYK JPEG cannot be encoded again; leave the options out/, "cmyk.jpg", "-o", "no.jpg", "--quality", "50");
  works("cmyk.jpg", "-o", "cmyk-small.jpg");
  fails(/cmyk\.jpg: a CMYK JPEG cannot be converted to JPEG XL$/m, "cmyk.jpg", "-o", "no.jxl");
  fails(/not a JPEG$/m, "text.jpg", "-o", "no.jxl");
  fails(/damaged or incomplete$/m, "cut.jpg", "-o", "no.jxl");
  // A zero in a quantization table: a whole JPEG that JPEG XL cannot store.
  const zero = readFileSync(at("in.jpg"));
  zero[zero.indexOf(Buffer.from([0xff, 0xdb])) + 5 + 63] = 0;
  writeFileSync(at("zero.jpg"), zero);
  works("zero.jpg", "-o", "zero-small.jpg");
  fails(/zero\.jpg: a kind of JPEG that cannot be converted to JPEG XL$/m, "zero.jpg", "-o", "no.jxl");
  fails(/gray\.jxl: no JPEG can be had back from this JPEG XL file/, "gray.jxl", "-o", "no.jpg");
  writeFileSync(at("cut.jxl"), readFileSync(at("out.jxl")).subarray(0, 900));
  fails(/cut\.jxl: the JPEG XL file is damaged or incomplete$/m, "cut.jxl", "-o", "no.jpg");
  writeFileSync(at("text.jxl"), "not a JPEG XL file");
  fails(/text\.jxl: not a JPEG XL file$/m, "text.jxl", "-o", "no.jpg");
  fails(/out\.jxl: already a JPEG XL file/, "out.jxl", "-o", "no.jxl");
  for (const option of ["--quality", "--max-width", "--max-height"]) {
    fails(/gives the original JPEG back as it was/, "out.jxl", "-o", "no.jpg", option, "50");
    fails(/a \.jxl file keeps the image as it is/, "in.jpg", "-o", "no.jxl", option, "50");
  }
  for (const name of ["no.png", "no.WebP", "no.avif", "no.ico", ".png"]) fails(/cannot write \.\w+ files, only \.jpg and \.jxl$/m, "in.jpg", "-o", name);
  const huge = readFileSync(at("in.jpg"));
  const sof = huge.findIndex((b, i) => b === 0xff && (huge[i + 1] === 0xc0 || huge[i + 1] === 0xc2));
  huge.fill(0xff, sof + 5, sof + 9);
  writeFileSync(at("huge.jpg"), huge);
  fails(/65535 x 65535 is over the limit of 100 megapixels/, "huge.jpg", "-o", "no.jpg");
  const arithmetic = readFileSync(at("in.jpg"));
  arithmetic[sof + 1] = 0xc9;
  writeFileSync(at("arithmetic.jpg"), arithmetic);
  fails(/a kind of JPEG smallpeg cannot handle/, "arithmetic.jpg", "-o", "no.jpg");
  fails(/a kind of JPEG smallpeg cannot handle/, "arithmetic.jpg", "-o", "no.jxl");
  fails(/65535 x 65535 is over the limit/, "huge.jpg", "-o", "no.jxl");
  fails(/ENOENT/, "missing.jpg", "-o", "no.jpg");
  fails(/^smallpeg: nowhere\/no\.jpg: there is no folder nowhere$/m, "in.jpg", "-o", "nowhere/no.jpg");
  fails(/^smallpeg: new\.jpg\/: cannot be written \(\w+\)$/m, "in.jpg", "-o", "new.jpg/");
  works("in.jpg", "-o", "q.jpg", "-q", "50");
  works("in.jpg", "-o", "quality.jpg", "--quality=50");
  assert.ok(readFileSync(at("q.jpg")).equals(readFileSync(at("quality.jpg"))));
  if (!windows && process.getuid() !== 0) {
    mkdirSync(at("locked"), { mode: 0o500 });
    fails(/^smallpeg: locked\/no\.jpg: cannot be written \(EACCES\)$/m, "in.jpg", "-o", "locked/no.jpg");
  }
  fails(/one input file/, "in.jpg", "small.jpg", "-o", "no.jpg");
  fails(/one input file/, "-o", "no.jpg");
  fails(/--help/, "in.jpg", "-o", "no.jpg", "--qualty", "50");
  for (const q of ["0", "101", "8.5", "x", ""]) fails(/whole number/, "in.jpg", "-o", "no.jpg", "--quality", q);
  fails(/whole number/, "in.jpg", "-o", "no.jpg", "--max-width", "0");
  assert.deepEqual(readdirSync(dir).filter((f) => /^no\./i.test(f)), []);
  assert.deepEqual(readdirSync(dir).filter((f) => f.endsWith(".tmp")), []);

  assert.match(works("--help"), /usage:/);
  assert.match(works(), /usage:/);
  const pkg = JSON.parse(readFileSync(new URL("package.json", import.meta.url), "utf8"));
  assert.equal(works("--version").trim(), pkg.version);
  assert.equal(pkg.bin.smallpeg, "bin/smallpeg.mjs");
} finally {
  rmSync(dir, { recursive: true, force: true });
}
console.log("command: ok");
