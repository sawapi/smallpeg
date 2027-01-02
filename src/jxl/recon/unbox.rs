//! Reading the reconstruction data back, and with it and the image,
//! writing the JPEG.

use std::borrow::Cow;

use super::rebuild::{Out, rebuild};
use super::write::{BLOCK_STEP, COUNT, ONE_TO_FOUR};
use super::{App, Huff, Quant, Recon, Scan, ScanComp};
use crate::Error;
use crate::jxl::read::bits::BitReader;
use crate::jxl::read::frame::Image;
use crate::optimize::{FComp, Parsed};

/// The data of a `jbrd` box, but that the bytes in it are still in one
/// piece and those from elsewhere in the file are missing.
pub(in crate::jxl) struct Unboxed<'a> {
    r: Recon<'a>,
    ids: Vec<u8>,
    /// APP segments by kind and length, as `Recon::apps` has them.
    apps: Vec<(App, usize)>,
    coms: Vec<usize>,
    inter: Vec<usize>,
    /// The bytes of the unknown APP segments, the comments, those between
    /// markers, and the tail.
    raw: Cow<'a, [u8]>,
}

/// Reads the contents `d` of a `jbrd` box, for an image in at most
/// `max_scans` scans.
pub(in crate::jxl) fn unbox(d: &[u8], max_scans: u32) -> Result<Unboxed<'_>, Error> {
    let r = &mut BitReader::new(d);
    let gray = r.bit();
    let mut markers = Vec::new();
    while markers.last() != Some(&0xD9) {
        if markers.len() == super::read::MAX_MARKERS {
            return Err(Error::Damaged);
        }
        markers.push(0xC0 + r.bits(6) as u8);
    }
    r.check()?;
    let count =
        |of: std::ops::RangeInclusive<u8>| markers.iter().filter(|m| of.contains(m)).count();
    let mut apps = Vec::new();
    for _ in 0..count(0xE0..=0xEF) {
        let kind = match r.u32([(0, 0), (1, 0), (2, 1), (4, 2)])? {
            0 => App::Unknown,
            1 => App::Icc,
            2 => App::Exif,
            3 => App::Xmp,
            _ => return Err(Error::Damaged),
        };
        apps.push((kind, r.bits(16) as usize + 1));
    }
    let coms = (0..count(0xFE..=0xFE))
        .map(|_| r.bits(16) as usize + 1)
        .collect();
    let quant: Vec<Quant> = (0..r.u32(ONE_TO_FOUR)?)
        .map(|_| Quant {
            wide: r.bit(),
            index: r.bits(2) as u8,
            last: r.bit(),
        })
        .collect();
    let ids = match r.bits(2) {
        0 => vec![1],
        1 => vec![1, 2, 3],
        2 => b"RGB".to_vec(),
        _ => (0..r.u32(ONE_TO_FOUR)?).map(|_| r.bits(8) as u8).collect(),
    };
    if ids.len() != if gray { 1 } else { 3 } {
        return Err(Error::Damaged);
    }
    let comp_quant: Vec<usize> = ids.iter().map(|_| r.bits(2) as usize).collect();
    if comp_quant.iter().any(|&q| q >= quant.len()) {
        return Err(Error::Damaged);
    }
    let huff = (0..r.u32([(4, 0), (2, 3), (10, 4), (26, 6)])?)
        .map(|_| read_huff(r))
        .collect::<Result<_, _>>()?;
    r.check()?;

    let scans = count(0xDA..=0xDA);
    if scans > max_scans as usize {
        return Err(Error::TooLarge);
    }
    let mut scans = (0..scans)
        .map(|_| read_scan(r, ids.len()))
        .collect::<Result<Vec<_>, _>>()?;
    check_scans(&markers, &scans)?;
    let restart = (count(0xDD..=0xDD) > 0).then(|| r.bits(16) as u16);
    for s in &mut scans {
        // A block past the one before.
        let step = |r: &mut BitReader, next: &mut u32| {
            let b = next.checked_add(r.u32(BLOCK_STEP)?).ok_or(Error::Damaged)?;
            *next = b.checked_add(1).ok_or(Error::Damaged)?;
            r.check()?;
            Ok::<u32, Error>(b)
        };
        let mut next = 0;
        for _ in 0..r.u32(COUNT)? {
            s.resets.push(step(r, &mut next)?);
        }
        next = 0;
        for _ in 0..r.u32(COUNT)? {
            let n = r.u32([(1, 0), (2, 2), (5, 4), (20, 8)])?;
            // More do not fit in a block.
            if n > 4 {
                return Err(Error::Damaged);
            }
            s.zero_runs.push((step(r, &mut next)?, n));
        }
    }
    let inter: Vec<usize> = (0..count(0xFF..=0xFF))
        .map(|_| r.bits(16) as usize)
        .collect();
    let tail = r.u32([(0, 0), (1, 8), (257, 16), (65793, 22)])? as usize;
    let zero_padding = r.bit();
    let mut padding = Vec::new();
    if zero_padding {
        for _ in 0..r.bits(24) {
            padding.push(r.bit());
            if padding.len() % 4096 == 0 {
                r.check()?;
            }
        }
    }
    r.pad()?;
    r.check()?;
    let raw = brotli_stored(r.rest())?;
    let unknown = apps.iter().filter(|a| a.0 == App::Unknown).map(|a| a.1);
    let held: usize = unknown.chain(inter.iter().copied()).sum();
    let unboxed = Unboxed {
        r: Recon {
            markers,
            apps: Vec::new(),
            coms: Vec::new(),
            quant,
            comp_quant,
            sampling: Vec::new(),
            huff,
            scans,
            restart,
            inter: Vec::new(),
            tail: &[],
            padding,
            zero_padding,
        },
        ids,
        apps,
        coms,
        inter,
        raw,
    };
    let held = held + unboxed.coms.iter().sum::<usize>() + tail;
    if held == unboxed.raw.len() {
        Ok(unboxed)
    } else {
        Err(Error::Damaged)
    }
}

fn read_huff(r: &mut BitReader) -> Result<Huff, Error> {
    let slot = (r.bit() as u8) << 4 | r.bits(2) as u8;
    let last = r.bit();
    let mut lens = [0u32; 17];
    for l in &mut lens {
        *l = r.u32([(0, 0), (1, 0), (2, 3), (0, 8)])?;
    }
    let total: u32 = lens.iter().sum();
    let mut counts = [0; 17];
    let mut values = Vec::new();
    if total > 0 {
        // The longest code of all ones stands for no symbol, and is the
        // last, as 256. What is left has to be a prefix code.
        let longest = lens.iter().rposition(|&l| l > 0).unwrap();
        lens[longest] -= 1;
        for _ in 0..total {
            values.push(r.u32([(0, 2), (4, 2), (8, 4), (1, 8)])?);
            r.check()?;
        }
        let mut code = 0u32;
        for (l, &n) in lens.iter().enumerate() {
            code = (code << 1) + n;
            if code > 1 << l || (l == 0 && n > 0) {
                return Err(Error::Damaged);
            }
        }
        if values.pop() != Some(256) || values.iter().any(|&v| v > 255) {
            return Err(Error::Damaged);
        }
        counts = lens.map(|l| l as u8);
    }
    Ok(Huff {
        slot,
        last,
        counts,
        values: values.into_iter().map(|v| v as u8).collect(),
        empty: total == 0,
    })
}

fn read_scan(r: &mut BitReader, comps: usize) -> Result<Scan, Error> {
    let n = r.u32(ONE_TO_FOUR)? as usize;
    let (ss, se) = (r.bits(6) as u8, r.bits(6) as u8);
    let (al, ah) = (r.bits(4) as u8, r.bits(4) as u8);
    let mut scan = Scan {
        comps: Vec::new(),
        ss,
        se,
        al,
        ah,
        resets: Vec::new(),
        zero_runs: Vec::new(),
    };
    for _ in 0..n {
        let comp = r.bits(2) as usize;
        let (ac, dc) = (r.bits(2) as usize, r.bits(2) as usize);
        if comp >= comps || scan.comps.iter().any(|c| c.comp == comp) {
            return Err(Error::Damaged);
        }
        scan.comps.push(ScanComp { comp, dc, ac });
    }
    r.expect(2, 0)?; // last pass needed
    r.check()?;
    if se < ss {
        Err(Error::Damaged)
    } else {
        Ok(scan)
    }
}

/// How often a sequential file may code a component.
pub(super) const MAX_REPEATS: u8 = 4;

/// The scans have to code every coefficient once, bit by bit, as the JPEG
/// parser asks of a progressive file. Otherwise a few bytes could ask for
/// a JPEG many times the size of its image. A sequential file may code a
/// component again, but only a few times. The writer makes no box that
/// this refuses.
pub(super) fn check_scans(markers: &[u8], scans: &[Scan]) -> Result<(), Error> {
    let mut progressive = None;
    let mut approx = [[-1i8; 64]; 3];
    let mut times = [0; 3];
    let mut scans = scans.iter();
    for &m in markers {
        match m {
            0xC0..=0xC2 if progressive.is_some() => return Err(Error::Damaged),
            0xC0..=0xC2 => progressive = Some(m == 0xC2),
            0xDA => {
                let s = scans.next().ok_or(Error::Damaged)?;
                let progressive = progressive.ok_or(Error::Damaged)?;
                let (ss, se, al, ah) = super::band(progressive, s);
                if al > 10 {
                    return Err(Error::Damaged);
                }
                for c in &s.comps {
                    if !progressive {
                        times[c.comp] += 1;
                        if times[c.comp] > MAX_REPEATS {
                            return Err(Error::Unsupported);
                        }
                        continue;
                    }
                    let state = &mut approx[c.comp][ss..=se];
                    let want = if ah == 0 { -1 } else { ah as i8 };
                    if state.iter().any(|&a| a != want) {
                        return Err(Error::Unsupported);
                    }
                    state.fill(al as i8);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// What a Brotli stream of uncompressed blocks holds.
fn brotli_stored(d: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
    let mut r = BitReader::new(d);
    let mut out: Cow<[u8]> = Cow::Borrowed(&[]);
    r.expect(1, 0)?; // window of 2^16
    while !r.bit() {
        let nibbles = 4 + r.bits(2);
        if nibbles > 6 {
            return Err(Error::Unsupported);
        }
        let n = r.bits(4 * nibbles) as usize + 1;
        r.expect(1, 1)?; // uncompressed
        r.pad()?;
        let (block, rest) = r.rest().split_at_checked(n).ok_or(Error::Damaged)?;
        if out.is_empty() {
            out = Cow::Borrowed(block);
        } else {
            out.to_mut().extend_from_slice(block);
        }
        r = BitReader::new(rest);
    }
    r.expect(1, 1)?; // the last block is empty
    r.pad()?;
    r.check()?;
    if r.rest().is_empty() {
        Ok(out)
    } else {
        Err(Error::Damaged)
    }
}

/// The JPEG with the data `u` and the coefficients of `image`, whose color
/// profile, Exif and XMP are taken from there and the given boxes.
pub(in crate::jxl) fn jpeg(
    u: Unboxed,
    image: Image,
    exif: Option<&[u8]>,
    xmp: Option<&[u8]>,
    size_hint: usize,
) -> Result<Vec<u8>, Error> {
    let Unboxed {
        r,
        ids,
        apps,
        coms,
        inter,
        raw,
    } = u;
    if image.comps.len() != ids.len() {
        return Err(Error::Damaged);
    }
    // ---- the segments
    let mut raw = &raw[..];
    let mut take = |n: usize| {
        let (part, rest) = raw.split_at(n);
        raw = rest;
        part
    };
    let app_markers: Vec<u8> = (r.markers.iter().copied())
        .filter(|m| (0xE0..=0xEF).contains(m))
        .collect();
    let chunks = apps.iter().filter(|a| a.0 == App::Icc).count();
    let mut icc = image.icc.as_deref().unwrap_or_default();
    let (mut icc_at, mut exif, mut xmp) = (0u8, exif, xmp);
    let mut segments: Vec<Cow<[u8]>> = Vec::new();
    for (&(kind, len), &marker) in apps.iter().zip(&app_markers) {
        if kind == App::Unknown {
            segments.push(Cow::Borrowed(take(len)));
            continue;
        }
        let mut s = vec![marker];
        s.extend_from_slice(&((len - 1) as u16).to_be_bytes());
        let body = match kind {
            App::Icc => {
                icc_at = icc_at.checked_add(1).ok_or(Error::Damaged)?;
                s.extend_from_slice(b"ICC_PROFILE\0");
                s.extend_from_slice(&[icc_at, chunks as u8]);
                let n = len.checked_sub(s.len()).ok_or(Error::Damaged)?;
                let (part, rest) = icc.split_at_checked(n).ok_or(Error::Damaged)?;
                icc = rest;
                part
            }
            App::Exif => {
                s.extend_from_slice(b"Exif\0\0");
                exif.take().ok_or(Error::Damaged)?
            }
            _ => {
                s.extend_from_slice(b"http://ns.adobe.com/xap/1.0/\0");
                xmp.take().ok_or(Error::Damaged)?
            }
        };
        s.extend_from_slice(body);
        segments.push(Cow::Owned(s));
    }
    if chunks > 0 && !icc.is_empty() {
        return Err(Error::Damaged);
    }
    let coms: Vec<&[u8]> = coms.into_iter().map(&mut take).collect();
    // Each from its marker, and as long as it says.
    let whole = |s: &[u8], marker: u8| {
        s.len() >= 3 && s[0] == marker && u16::from_be_bytes([s[1], s[2]]) as usize == s.len() - 1
    };
    if !(segments.iter().zip(&app_markers)).all(|(s, &m)| whole(s, m))
        || !coms.iter().all(|s| whole(s, 0xFE))
    {
        return Err(Error::Damaged);
    }
    let inter = inter.into_iter().map(&mut take).collect();
    let r = Recon {
        apps: segments.iter().map(|s| (&s[..], App::Unknown)).collect(),
        coms,
        inter,
        tail: raw,
        sampling: (image.comps.iter())
            .map(|c| (c.h << 4 | c.v) as u8)
            .collect(),
        ..r
    };

    // ---- the image as the parser would have it
    let mut qts = [None; 4];
    let single = ids.len() == 1;
    let (width, height) = (image.width as u16, image.height as u16);
    let mut comps = Vec::new();
    for (i, c) in image.comps.into_iter().enumerate() {
        qts[i] = Some(c.q);
        // The factors of a single component say nothing about its blocks,
        // and those they add past the image have any DC.
        let (h, v) = if single { (1, 1) } else { (c.h, c.v) };
        let (aw, ah) = match single {
            true => (image.width.div_ceil(8), image.height.div_ceil(8)),
            false => (c.bw, c.blocks.len() / c.bw),
        };
        let mut dcs = (c.blocks.chunks_exact(c.bw).take(ah)).flat_map(|row| row[..aw].iter());
        if dcs.any(|b| !(-2047..=2047).contains(&b[0])) {
            return Err(Error::Damaged);
        }
        comps.push(FComp {
            h,
            v,
            tq: i as u8,
            bw: c.bw,
            aw,
            ah,
            blocks: c.blocks,
        });
    }
    let p = Parsed {
        width,
        height,
        comps,
        meta: Vec::new(),
        dqt: Vec::new(),
        frame_at: 0,
        scan_at: 0,
        end: 0,
        complete: true,
        mcu_w: 0,
        mcu_h: 0,
        qts,
        adobe: None,
        jfif: false,
        ids,
    };
    let mut out = Out::keeping(size_hint);
    if rebuild(&r, &p, &mut out) {
        Ok(out.kept())
    } else {
        Err(Error::Damaged)
    }
}
