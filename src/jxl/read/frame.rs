//! The codestream: its headers, and the frame with the JPEG's
//! coefficients.

use super::bits::{BitReader, unpack_signed};
use super::entropy::{Codes, Symbols, read_context_map};
use super::modular::{read_stream, read_tree};
use crate::Error;
use crate::Limits;
use crate::jxl::bits::{ceil_log2, f16_bits};
use crate::jxl::cfl::{Scales, TILE, part, scale};
use crate::jxl::frame::{
    COEFF_FREQ_CONTEXT, COEFF_NUM_NONZERO_CONTEXT, NON_ZERO_BUCKETS, NUM_ORDERS, SIZE_DIST,
    THRESHOLD_DIST, TOC_DIST, ZERO_DENSITY_CONTEXTS, jxl_to_zigzag, natural_order, nonzero_context,
    perm_context,
};
use crate::jxl::icc;
use crate::quant::ZIGZAG;

/// The longest byte stream a color profile can have: what a JPEG can hold,
/// and what coding it may add.
const MAX_ICC: u64 = (255 << 16) + (1 << 17);
/// The coefficients a decoder that rebuilds JPEGs takes.
const MAX_COEFFICIENT: i32 = 4095;

/// What a codestream holds of a JPEG.
pub(in crate::jxl) struct Image {
    pub(in crate::jxl) width: usize,
    pub(in crate::jxl) height: usize,
    pub(in crate::jxl) orientation: u8,
    pub(in crate::jxl) icc: Option<Vec<u8>>,
    /// The components are R, G and B.
    pub(in crate::jxl) rgb: bool,
    /// The components in the JPEG's order: one, or three.
    pub(in crate::jxl) comps: Vec<Plane>,
}

/// A component.
pub(in crate::jxl) struct Plane {
    /// Sampling factors.
    pub(in crate::jxl) h: usize,
    pub(in crate::jxl) v: usize,
    /// Quantizers in zigzag order.
    pub(in crate::jxl) q: [u16; 64],
    /// Coefficients in zigzag order, for whole MCUs.
    pub(in crate::jxl) blocks: Vec<[i16; 64]>,
    /// Blocks in a row of them.
    pub(in crate::jxl) bw: usize,
}

/// The image in the codestream `d`.
pub(in crate::jxl) fn read_codestream(d: &[u8], limits: &Limits) -> Result<Image, Error> {
    let mut r = BitReader::new(d);
    let head = Header::read(&mut r, limits)?;
    let orientation = head.orientation;
    let icc = if head.icc {
        Some(read_icc(&mut r)?)
    } else {
        None
    };
    r.pad()?;
    let frame = Frame::read_header(&mut r, &head)?;
    let sections = frame.read_toc(&mut r)?;
    let planes = frame.read(sections)?;
    let comps = planes
        .into_iter()
        .zip(&frame.ch)
        .map(|((blocks, q), ch)| Plane {
            h: ch.h,
            v: ch.v,
            q: ZIGZAG.map(|n| q[n]),
            blocks,
            bw: ch.bw,
        });
    // From JPEG XL's order.
    let [a, b, c] = <[Plane; 3]>::try_from(comps.collect::<Vec<_>>())
        .unwrap_or_else(|_| unreachable!("a frame has three channels"));
    let comps = match (head.gray, frame.rgb) {
        (true, _) => vec![b],
        (_, true) => vec![a, b, c],
        _ => vec![b, a, c],
    };
    Ok(Image {
        width: head.width,
        height: head.height,
        orientation,
        icc,
        rgb: frame.rgb,
        comps,
    })
}

struct Header {
    width: usize,
    height: usize,
    orientation: u8,
    gray: bool,
    icc: bool,
}

impl Header {
    fn read(r: &mut BitReader, limits: &Limits) -> Result<Header, Error> {
        r.expect(16, 0x0AFF)?;
        r.expect(1, 0)?; // not a small size
        let height = r.u32(SIZE_DIST)? as usize;
        r.expect(3, 0)?; // no aspect ratio shortcut
        let width = r.u32(SIZE_DIST)? as usize;
        r.check()?;
        if width.max(height) > u16::MAX as usize {
            return Err(Error::Unsupported);
        }
        if (width * height) as u64 > limits.max_pixels {
            return Err(Error::TooLarge);
        }
        r.expect(1, 0)?; // metadata not all default
        let extra = r.bit();
        let mut orientation = 1;
        if extra {
            orientation = 1 + r.bits(3) as u8;
            r.expect(3, 0)?; // no intrinsic size, preview, animation
        }
        r.expect(3, 0)?; // integer samples of 8 bits
        r.expect(1, 1)?; // 16-bit buffers suffice
        r.expect(2, 0)?; // no extra channels
        r.expect(1, 0)?; // not XYB
        let (mut gray, mut icc) = (false, false);
        if !r.bit() {
            icc = r.bit();
            gray = match r.bits(2) {
                0 if icc => false,
                1 => true,
                _ => return Err(Error::Unsupported),
            };
            if !icc {
                r.expect(2, 1)?; // white point D65
                r.expect(1, 0)?; // a named transfer function,
                r.expect(2, 2)?;
                r.expect(4, 13 - 2)?; // sRGB's
                r.expect(2, 1)?; // rendering intent: relative
            }
        }
        if extra {
            r.expect(1, 1)?; // default tone mapping
        }
        r.expect(2, 0)?; // extensions
        r.expect(1, 1)?; // default transform data
        Ok(Header {
            width,
            height,
            orientation,
            gray,
            icc,
        })
    }
}

fn read_icc(r: &mut BitReader) -> Result<Vec<u8>, Error> {
    let size = r.u64();
    if size > MAX_ICC {
        return Err(Error::Unsupported);
    }
    let codes = Codes::read(r, 41)?;
    let mut symbols = Symbols::new(&codes, r);
    let mut stream = Vec::new();
    for _ in 0..size {
        let b = symbols.next(r, icc::context(&stream) as usize);
        stream.push(u8::try_from(b).map_err(|_| Error::Damaged)?);
        if stream.len() % 4096 == 0 {
            r.check()?;
        }
    }
    symbols.finish(r)?;
    icc::from_stream(&stream)
}

/// A channel's place in the frame.
struct Channel {
    /// Sampling factors.
    h: usize,
    v: usize,
    /// Fewer blocks than the frame has, as a power of two.
    hs: usize,
    vs: usize,
    /// Blocks across and down.
    bw: usize,
    bh: usize,
}

struct Frame {
    width: usize,
    height: usize,
    gray: bool,
    rgb: bool,
    /// Blocks across and down.
    xblocks: usize,
    yblocks: usize,
    /// In JPEG XL order: Cb, Y, Cr, or R, G, B.
    ch: [Channel; 3],
}

/// What the groups of the frame share.
struct Shared {
    /// Quantizers by channel in natural order.
    q: [[u16; 64]; 3],
    /// What is added to a channel's DC values.
    dc_add: [i32; 3],
    /// Stored DC values by channel.
    dc: [Vec<i16>; 3],
    /// Chroma from luma: the factors of Cb and Cr by tile, if any is not 0,
    /// and the scales of each factor plus 128 that occurs.
    factors: Option<[Vec<i8>; 2]>,
    scales: [Vec<Option<Box<Scales>>>; 2],
    thresholds: Vec<i32>,
    block_ctx: Vec<u8>,
    num_ctx: u32,
    /// By channel, the zigzag index of each coefficient as coded.
    orders: [[u8; 64]; 3],
    codes: Codes,
}

impl Frame {
    fn read_header(r: &mut BitReader, head: &Header) -> Result<Frame, Error> {
        r.expect(1, 0)?; // not all default
        r.expect(2, 0)?; // regular frame
        r.expect(1, 0)?; // VarDCT
        // Whether a viewer smooths the DC image.
        if ![0, 0x80].contains(&r.u64()) {
            return Err(Error::Unsupported);
        }
        let rgb = !r.bit();
        if rgb && head.gray {
            return Err(Error::Unsupported);
        }
        let mut sampling = [(1, 1); 3];
        if !rgb {
            sampling = [(); 3].map(|_| [(1, 1), (2, 2), (2, 1), (1, 2)][r.bits(2) as usize]);
        }
        r.expect(2, 0)?; // no upsampling
        r.expect(2, 0)?; // one pass
        r.expect(1, 0)?; // no crop
        r.expect(2, 0)?; // blend mode: replace
        r.expect(1, 1)?; // last frame
        r.expect(2, 0)?; // no name
        r.expect(1, 0)?; // restoration filter not all default
        r.expect(1, 0)?; // no Gabor-like smoothing
        r.expect(2, 0)?; // no edge-preserving filter
        r.expect(2, 0)?; // restoration filter extensions
        r.expect(2, 0)?; // frame header extensions
        // (All the same for a grayscale image, whatever they are.)
        if head.gray && sampling != [sampling[0]; 3] {
            return Err(Error::Unsupported);
        }
        let hmax = sampling.iter().map(|s| s.0).max().unwrap();
        let vmax = sampling.iter().map(|s| s.1).max().unwrap();
        let xblocks = head.width.div_ceil(8 * hmax) * hmax;
        let yblocks = head.height.div_ceil(8 * vmax) * vmax;
        Ok(Frame {
            width: head.width,
            height: head.height,
            gray: head.gray,
            rgb,
            xblocks,
            yblocks,
            ch: sampling.map(|(h, v)| {
                let (hs, vs) = (hmax / h / 2, vmax / v / 2);
                Channel {
                    h,
                    v,
                    hs,
                    vs,
                    bw: xblocks >> hs,
                    bh: yblocks >> vs,
                }
            }),
        })
    }

    /// Groups of 256 pixels across and down.
    fn groups(&self) -> (usize, usize) {
        (self.width.div_ceil(256), self.height.div_ceil(256))
    }

    /// Groups of 256 blocks, for DC.
    fn lf_groups(&self) -> (usize, usize) {
        (self.xblocks.div_ceil(256), self.yblocks.div_ceil(256))
    }

    /// The sections, which have to be all the rest of the data.
    fn read_toc<'a>(&self, r: &mut BitReader<'a>) -> Result<Vec<&'a [u8]>, Error> {
        let ((gx, gy), (lx, ly)) = (self.groups(), self.lf_groups());
        let count = match gx * gy {
            1 => 1,
            n => 2 + lx * ly + n,
        };
        r.expect(1, 0)?; // not permuted
        r.pad()?;
        let mut sizes = Vec::new();
        for _ in 0..count {
            sizes.push(r.u32(TOC_DIST)? as usize);
            r.check()?;
        }
        r.pad()?;
        let mut d = r.rest();
        let mut sections = Vec::with_capacity(count);
        for n in sizes {
            let (section, rest) = d.split_at_checked(n).ok_or(Error::Damaged)?;
            sections.push(section);
            d = rest;
        }
        if d.is_empty() {
            Ok(sections)
        } else {
            Err(Error::Damaged)
        }
    }

    /// The blocks and quantizers of each channel. Those of a grayscale
    /// image's chroma are left out.
    #[allow(clippy::type_complexity)]
    fn read<'a>(&self, sections: Vec<&'a [u8]>) -> Result<[(Vec<[i16; 64]>, [u16; 64]); 3], Error> {
        let mut sections = sections.into_iter();
        let mut r = BitReader::new(sections.next().unwrap_or(&[]));
        // A section ends with its last byte, and the next follows. Of a
        // small frame there is but one, with everything in a row.
        let end = |r: &mut BitReader| {
            r.pad()?;
            r.check()?;
            match r.rest() {
                [] => Ok(()),
                _ => Err(Error::Damaged),
            }
        };
        let mut turn = |r: &mut BitReader<'a>| {
            if let Some(next) = sections.next() {
                end(r)?;
                *r = BitReader::new(next);
            }
            Ok::<(), Error>(())
        };

        // ---- LfGlobal
        r.expect(1, 0)?; // LF dequantization: custom
        // (Steps of the DC for showing the image; the JPEG has its own.)
        for _ in 0..3 {
            r.bits(16);
        }
        r.expect(2, 3)?; // global scale 65536: unit quantizer
        r.expect(16, 65536 - 8193)?;
        r.expect(2, 1)?; // quant_lf 1
        r.expect(5, 0)?;
        r.expect(1, 0)?; // not the default block contexts
        let mut thresholds = Vec::new();
        for c in 0..3 {
            let n = r.bits(4);
            if c != 1 && n > 0 {
                return Err(Error::Unsupported);
            }
            for _ in 0..n {
                thresholds.push(unpack_signed(r.u32(THRESHOLD_DIST)?));
            }
        }
        r.expect(4, 0)?; // no quant field thresholds
        let block_ctx = read_context_map(&mut r, 3 * NUM_ORDERS * (thresholds.len() + 1))?;
        let num_ctx = *block_ctx.iter().max().unwrap() as u32 + 1;
        if num_ctx > 16 {
            return Err(Error::Damaged);
        }
        r.expect(1, 0)?; // color correlation: none for the whole frame
        r.expect(2, 0)?;
        r.expect(32, 0)?;
        r.expect(8, 128)?;
        r.expect(8, 128)?;
        r.expect(1, 1)?; // global tree
        let tree = read_tree(&mut r)?;
        let codes = Codes::read(&mut r, tree.leaves)?;

        // ---- LF groups
        let (lf_x, lf_y) = self.lf_groups();
        let num_lf = lf_x * lf_y;
        let mut dc = [0, 1, 2].map(|c| vec![0i16; self.ch[c].bw * self.ch[c].bh]);
        let (tiles_x, tiles_y) = (self.xblocks.div_ceil(TILE), self.yblocks.div_ceil(TILE));
        let mut factors = [(); 2].map(|_| vec![0i8; tiles_x * tiles_y]);
        for g in 0..num_lf {
            turn(&mut r)?;
            let (ox, oy) = ((g % lf_x) * 256, (g / lf_x) * 256);
            let (bw, bh) = ((self.xblocks - ox).min(256), (self.yblocks - oy).min(256));
            r.expect(2, 0)?; // no extra precision
            let order = [1usize, 0, 2];
            let sizes = order.map(|c| (bw >> self.ch[c].hs, bh >> self.ch[c].vs));
            let planes = read_stream(&mut r, &tree, &codes, 1 + g, &sizes)?;
            for ((c, (w, _)), plane) in order.into_iter().zip(sizes).zip(planes) {
                let ch = &self.ch[c];
                let (x0, y0) = (ox >> ch.hs, oy >> ch.vs);
                for (y, row) in plane.chunks_exact(w).enumerate() {
                    let to = &mut dc[c][(y0 + y) * ch.bw + x0..][..w];
                    for (to, &v) in to.iter_mut().zip(row) {
                        *to = i16::try_from(v).map_err(|_| Error::Damaged)?;
                    }
                }
            }
            r.expect(ceil_log2(bw * bh), (bw * bh - 1) as u32)?;
            let (cw, chh) = (bw.div_ceil(TILE), bh.div_ceil(TILE));
            let sizes = [(cw, chh), (cw, chh), (bw * bh, 2), (bw, bh)];
            let meta = read_stream(&mut r, &tree, &codes, 1 + 2 * num_lf + g, &sizes)?;
            // Blocks of 8x8 DCT with the unit quantizer, no smoothing.
            if meta[2..].iter().flatten().any(|&v| v != 0) {
                return Err(Error::Unsupported);
            }
            for (to, from) in factors.iter_mut().zip(&meta) {
                for (y, row) in from.chunks_exact(cw).enumerate() {
                    let to = &mut to[(oy / TILE + y) * tiles_x + ox / TILE..][..cw];
                    for (to, &v) in to.iter_mut().zip(row) {
                        *to = i8::try_from(v).map_err(|_| Error::Damaged)?;
                    }
                }
            }
        }

        // ---- HfGlobal
        turn(&mut r)?;
        r.expect(1, 0)?; // custom dequantization matrices
        r.expect(3, 7)?; // a raw table for DCT8: the JPEG's own
        r.expect(16, f16_bits(1.0f32 / (8.0 * 255.0)) as u32)?;
        let tables = read_stream(&mut r, &tree, &codes, 1 + 3 * num_lf, &[(8, 8); 3])?;
        for _ in 1..17 {
            r.expect(3, 0)?; // the library's for the others
        }
        let mut q = [[0u16; 64]; 3];
        for (q, table) in q.iter_mut().zip(&tables) {
            for (i, &v) in table.iter().enumerate() {
                // JPEG XL's DCT is the transpose of JPEG's.
                q[i % 8 * 8 + i / 8] = match u16::try_from(v) {
                    Ok(v) if v > 0 => v,
                    _ => return Err(Error::Damaged),
                };
            }
        }
        let (groups_x, groups_y) = self.groups();
        let num_groups = groups_x * groups_y;
        r.expect(ceil_log2(num_groups), 0)?; // one histogram set
        let orders = read_orders(&mut r)?;
        let contexts = num_ctx * (NON_ZERO_BUCKETS + ZERO_DENSITY_CONTEXTS);
        let codes = Codes::read(&mut r, contexts as usize)?;

        // An RGB image has its middle level added.
        let dc_add = q.map(|q| if self.rgb { 1024 / q[0] as i32 } else { 0 });
        let mut scales = [(); 2].map(|_| vec![None; 256]);
        let from_luma = factors.iter().flatten().any(|&f| f != 0);
        if from_luma {
            if self.gray || self.ch.iter().any(|c| (c.hs, c.vs) != (0, 0)) {
                return Err(Error::Unsupported);
            }
            for (c, (factors, scales)) in factors.iter().zip(&mut scales).enumerate() {
                for &f in factors {
                    let to: &mut Option<Box<Scales>> = &mut scales[(f as i32 + 128) as usize];
                    if to.is_none() {
                        let s = scale(&q[1], &q[2 * c], f as i32).ok_or(Error::Unsupported)?;
                        *to = Some(Box::new(s));
                    }
                }
            }
        }
        let shared = Shared {
            q,
            dc_add,
            dc,
            factors: from_luma.then_some(factors),
            scales,
            thresholds,
            block_ctx,
            num_ctx,
            orders,
            codes,
        };
        if self.gray && [0, 2].iter().any(|&c| shared.dc[c].iter().any(|&v| v != 0)) {
            return Err(Error::Unsupported);
        }

        // ---- pass groups
        let mut blocks = [0, 1, 2].map(|c| {
            if self.gray && c != 1 {
                return Vec::new();
            }
            vec![[0i16; 64]; self.ch[c].bw * self.ch[c].bh]
        });
        for g in 0..num_groups {
            turn(&mut r)?;
            let at = ((g % groups_x) * 32, (g / groups_x) * 32);
            self.read_group(&mut r, &shared, at, &mut blocks)?;
        }
        end(&mut r)?;
        let [a, b, c] = blocks;
        Ok([(a, shared.q[0]), (b, shared.q[1]), (c, shared.q[2])])
    }

    /// The coefficients of the group whose first block is (`ox`, `oy`).
    fn read_group(
        &self,
        r: &mut BitReader,
        s: &Shared,
        (ox, oy): (usize, usize),
        blocks: &mut [Vec<[i16; 64]>; 3],
    ) -> Result<(), Error> {
        let mut symbols = Symbols::new(&s.codes, r);
        let (gw, gh) = ((self.xblocks - ox).min(32), (self.yblocks - oy).min(32));
        let buckets = s.thresholds.len() + 1;
        let mut nz = [[0u8; 32]; 3];
        for by in 0..gh {
            for bx in 0..gw {
                // The block of Y, for what the others take from it.
                let mut luma = [0i16; 64];
                for c in [1usize, 0, 2] {
                    let ch = &self.ch[c];
                    let (sbx, sby) = (bx >> ch.hs, by >> ch.vs);
                    if sbx << ch.hs != bx || sby << ch.vs != by {
                        continue;
                    }
                    let predicted = if sbx == 0 {
                        if sby == 0 { 32 } else { nz[c][0] as usize }
                    } else if sby == 0 {
                        nz[c][sbx - 1] as usize
                    } else {
                        (nz[c][sbx] as usize + nz[c][sbx - 1] as usize).div_ceil(2)
                    };
                    let y = &self.ch[1];
                    let dc = s.dc[1][((oy + by) >> y.vs) * y.bw + ((ox + bx) >> y.hs)] as i32;
                    let bucket = s.thresholds.iter().filter(|&&t| dc > t).count();
                    let channel = if c < 2 { c ^ 1 } else { 2 };
                    let block_ctx = s.block_ctx[channel * NUM_ORDERS * buckets + bucket] as u32;
                    let ctx = nonzero_context(predicted, block_ctx, s.num_ctx);
                    let mut left = symbols.next(r, ctx as usize) as usize;
                    if left > 63 {
                        return Err(Error::Damaged);
                    }
                    nz[c][sbx] = left as u8;
                    if self.gray && c != 1 {
                        if left > 0 {
                            return Err(Error::Unsupported);
                        }
                        continue;
                    }
                    let (x, y) = ((ox >> ch.hs) + sbx, (oy >> ch.vs) + sby);
                    let blk = &mut blocks[c][y * ch.bw + x];
                    let base = s.num_ctx * NON_ZERO_BUCKETS + ZERO_DENSITY_CONTEXTS * block_ctx;
                    let mut prev = if left > 4 { 0 } else { 1 };
                    let mut k = 1;
                    while left > 0 {
                        // (So the context below exists, too.)
                        if left > 64 - k {
                            return Err(Error::Damaged);
                        }
                        let ctx =
                            base + COEFF_NUM_NONZERO_CONTEXT[left] + COEFF_FREQ_CONTEXT[k] + prev;
                        let v = unpack_signed(symbols.next(r, ctx as usize));
                        prev = (v != 0) as u32;
                        if v != 0 {
                            left -= 1;
                            if v.unsigned_abs() > MAX_COEFFICIENT as u32 {
                                return Err(Error::Damaged);
                            }
                            blk[s.orders[c][k] as usize & 63] = v as i16;
                        }
                        k += 1;
                    }
                    if let Some(factors) = &s.factors {
                        if c == 1 {
                            luma = *blk;
                        } else {
                            let f =
                                factors[c / 2][y / TILE * self.xblocks.div_ceil(TILE) + x / TILE];
                            let scales = &s.scales[c / 2][(f as i32 + 128) as usize];
                            if let Some(scales) = scales
                                && f != 0
                            {
                                for k in 1..64 {
                                    let v = blk[k] as i32 + part(luma[k], scales[k]);
                                    if v.unsigned_abs() > MAX_COEFFICIENT as u32 {
                                        return Err(Error::Damaged);
                                    }
                                    blk[k] = v as i16;
                                }
                            }
                        }
                    }
                    let dc = s.dc[c][y * ch.bw + x] as i32 - s.dc_add[c];
                    blk[0] = i16::try_from(dc).map_err(|_| Error::Damaged)?;
                }
            }
        }
        symbols.finish(r)
    }
}

/// The zigzag index of each coefficient in the order they are coded, by
/// channel.
fn read_orders(r: &mut BitReader) -> Result<[[u8; 64]; 3], Error> {
    let (natural, to_zigzag) = (natural_order(), jxl_to_zigzag());
    let order = |perm: [usize; 64]| perm.map(|p| to_zigzag[natural[p]] as u8);
    let plain: [usize; 64] = std::array::from_fn(|i| i);
    match r.bits(2) {
        2 => return Ok([order(plain); 3]), // natural orders
        3 => r.expect(13, 1)?,             // orders for 8x8 DCT
        _ => return Err(Error::Unsupported),
    }
    let codes = Codes::read(r, 8)?;
    let mut symbols = Symbols::new(&codes, r);
    let mut orders = [[0; 64]; 3];
    for to in &mut orders {
        // A Lehmer code: each time, which of those that are left.
        let coded = symbols.next(r, perm_context(64) as usize) as usize;
        if coded > 63 {
            return Err(Error::Damaged);
        }
        let mut left: Vec<usize> = (1..64).collect();
        let mut perm = plain;
        let mut prev = 0;
        for (i, p) in perm[1..].iter_mut().enumerate() {
            if i < coded {
                prev = symbols.next(r, perm_context(prev) as usize);
                if prev as usize >= left.len() {
                    return Err(Error::Damaged);
                }
                *p = left.remove(prev as usize);
            } else {
                *p = left.remove(0);
            }
        }
        *to = order(perm);
    }
    symbols.finish(r)?;
    Ok(orders)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jxl::icc::test_profile;
    use crate::optimize::{Parsed, parse_and_decode};
    use crate::{Encoder, JxlOptions, Sampling, jpeg_to_jxl_with};

    /// The codestream alone: without what would need a container.
    fn codestream(jpeg: &[u8], from_luma: bool) -> Vec<u8> {
        let o = JxlOptions::default().reconstruction(false);
        let d = jpeg_to_jxl_with(jpeg, &o.chroma_from_luma(from_luma)).unwrap();
        assert_eq!(d.data[..2], [0xFF, 0x0A]);
        d.data
    }

    fn same(image: &Image, p: &Parsed) {
        assert_eq!(
            (image.width, image.height),
            (p.width.into(), p.height.into())
        );
        assert_eq!(image.comps.len(), p.comps.len());
        for (a, b) in image.comps.iter().zip(&p.comps) {
            assert_eq!((a.h, a.v), (b.h, b.v));
            assert_eq!(Some(a.q), p.qts[b.tq as usize]);
            assert!(a.bw >= b.aw && a.bw <= b.bw.max(b.aw));
            for (x, y) in a.blocks.chunks_exact(a.bw).zip(b.blocks.chunks_exact(b.bw)) {
                assert!(x == &y[..a.bw]);
            }
        }
    }

    /// An image with flat, smooth and noisy parts, in RGB.
    fn picture(w: u32, h: u32) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let noise = i.wrapping_mul(2_654_435_761) >> 27;
                match (x / 50 + y / 40) % 3 {
                    0 => [250, 250, 245],
                    1 => [(x * 3 % 256) as u8, (y * 2 % 256) as u8, 90],
                    _ => [60 + noise as u8, 200 - noise as u8, (x ^ y) as u8],
                }
            })
            .collect()
    }

    #[test]
    fn coefficients_come_back() {
        use Sampling::*;
        let limits = Limits::default();
        // Around blocks, MCUs, groups, and groups of DC.
        let sizes = [
            (1, 1),
            (8, 17),
            (255, 31),
            (256, 257),
            (530, 300),
            (2100, 20),
        ];
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            let rgb = picture(w, h);
            let gray: Vec<u8> = rgb.chunks(3).map(|c| c[0]).collect();
            for (j, sampling) in [S444, S420].into_iter().enumerate() {
                let q = [30, 85, 97][(i + j) % 3];
                let e = Encoder::new(q).sampling(sampling).progressive(i % 2 == 0);
                for jpeg in [e.encode_rgb(&rgb, w, h), e.encode_gray(&gray, w, h)] {
                    let p = parse_and_decode(&jpeg, &limits).unwrap();
                    for from_luma in [false, true] {
                        let d = codestream(&jpeg, from_luma);
                        let image = read_codestream(&d, &limits).unwrap();
                        same(&image, &p);
                        assert!(!image.rgb && image.icc.is_none() && image.orientation == 1);
                    }
                }
            }
        }
    }

    #[test]
    fn metadata_comes_back() {
        for (space, len) in [(b"RGB ", 400), (b"RGB ", 70_000), (b"GRAY", 3000)] {
            let icc = test_profile(space, len);
            let e = Encoder::new(80).icc_profile(&icc);
            let jpeg = match space {
                b"GRAY" => e.encode_gray(&[90; 64], 8, 8),
                _ => e.encode_rgb(&[90; 192], 8, 8),
            };
            let image = read_codestream(&codestream(&jpeg, false), &Limits::default()).unwrap();
            assert!(image.icc == Some(icc));
        }
    }

    #[test]
    fn frames_over_the_limits_are_refused() {
        let jpeg = Encoder::new(80).encode_gray(&[90; 100 * 50], 100, 50);
        let d = codestream(&jpeg, false);
        let limits = |n| Limits {
            max_pixels: n,
            ..Limits::default()
        };
        assert!(read_codestream(&d, &limits(5000)).is_ok());
        let over = read_codestream(&d, &limits(4999)).map(|_| ());
        assert_eq!(over, Err(Error::TooLarge));
    }

    /// No damage leads to a panic, and a file that ends early is an error.
    /// (Not all of it shows: there is no checksum.)
    #[test]
    fn damage_does_no_harm() {
        let e = Encoder::new(75).sampling(Sampling::S444);
        let icc = test_profile(b"RGB ", 300);
        let files = [
            e.encode_rgb(&picture(40, 30), 40, 30),
            e.icc_profile(&icc).encode_rgb(&picture(260, 9), 260, 9),
        ];
        let limits = Limits::default();
        for jpeg in files {
            let d = codestream(&jpeg, true);
            for at in 0..d.len() * 8 {
                // All of the headers and codes, and some of the rest.
                if at > 16_000 && at % 13 != 0 {
                    continue;
                }
                let mut bad = d.clone();
                bad[at / 8] ^= 1 << (at % 8);
                let _ = read_codestream(&bad, &limits);
            }
            for n in (0..d.len()).step_by(7) {
                assert!(read_codestream(&d[..n], &limits).is_err(), "{n}");
            }
        }
    }
}
