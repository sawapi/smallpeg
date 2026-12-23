//! The color profile in the codestream.

use super::bits::Bits;
use super::entropy::{Tokens, write_histograms};

/// Whether a profile says what the colors of an image with `channels`
/// channels are, in a way decoders can use. For a JPEG they ignore one
/// they cannot use, but some refuse a whole JPEG XL file over it.
///
/// So: a header of a known version with the right size and signature, from
/// the color space of the image to XYZ or Lab; tags that lie inside the
/// profile; and what the kind of profile converts colors with: a curve for
/// grayscale; lookup tables both ways (one for an input device), which
/// come first where there are any; or primaries and curves.
pub(super) fn describes(icc: &[u8], channels: usize) -> bool {
    let u32_at = |p: usize| -> Option<usize> {
        let b = icc.get(p..p.checked_add(4)?)?;
        Some(u32::from_be_bytes(b.try_into().ok()?) as usize)
    };
    let space: &[u8] = if channels == 1 { b"GRAY" } else { b"RGB " };
    // The tag table: a count, then signature, offset and size of each.
    let Some(table) = u32_at(128)
        .and_then(|n| n.checked_mul(12)?.checked_add(132))
        .and_then(|end| icc.get(132..end))
    else {
        return false;
    };
    let (class, pcs) = (&icc[12..16], &icc[20..24]);
    if u32_at(0) != Some(icc.len())
        || !matches!(icc[8], 2 | 4)
        || &icc[16..20] != space
        || !matches!(pcs, b"XYZ " | b"Lab ")
        || &icc[36..40] != b"acsp"
    {
        return false;
    }
    let mut tags = Vec::new();
    for t in table.as_chunks::<12>().0 {
        let [at, size] =
            [4, 8].map(|p| u32::from_be_bytes([t[p], t[p + 1], t[p + 2], t[p + 3]]) as usize);
        match at.checked_add(size).and_then(|end| icc.get(at..end)) {
            Some(data) => tags.push((&t[..4], data)),
            None => return false,
        }
    }
    let tag = |name: &[u8]| tags.iter().find(|(n, _)| *n == name).map(|&(_, d)| d);
    let has = |name: &[u8], valid: fn(&[u8]) -> bool| tag(name).is_some_and(valid);
    if channels == 1 {
        return matches!(class, b"mntr" | b"scnr" | b"prtr") && has(b"kTRC", is_curve);
    }
    let one_way = class == b"scnr";
    if tag(b"A2B0").is_some() && (one_way || tag(b"B2A0").is_some()) {
        return matches!(class, b"mntr" | b"scnr" | b"prtr" | b"spac")
            && has(b"A2B0", is_table)
            && (one_way || has(b"B2A0", is_table));
    }
    matches!(class, b"mntr" | b"scnr")
        && pcs == b"XYZ "
        && [b"rXYZ", b"gXYZ", b"bXYZ"]
            .iter()
            .all(|n| has(*n, |d| d.len() >= 20 && d.starts_with(b"XYZ ")))
        && [b"rTRC", b"gTRC", b"bTRC"]
            .iter()
            .all(|n| has(*n, is_curve))
}

/// A lookup table tag from three channels to three, with all of its values
/// (of the older two types, which say how many there are).
fn is_table(d: &[u8]) -> bool {
    if d.len() < 32 || d[8..10] != [3, 3] {
        return false;
    }
    let grid = (d[10] as usize).pow(3) * 3;
    match &d[..4] {
        b"mft1" => d.len() >= 48 + 256 * 3 + grid + 256 * 3,
        b"mft2" => d.get(48..52).is_some_and(|n| {
            let [input, output] = [0, 2].map(|p| u16::from_be_bytes([n[p], n[p + 1]]) as usize);
            d.len() >= 52 + 2 * (input * 3 + grid + output * 3)
        }),
        b"mAB " | b"mBA " => true,
        _ => false,
    }
}

/// A tone curve tag, sampled or parametric, with all of its values.
fn is_curve(d: &[u8]) -> bool {
    if d.len() < 12 {
        return false;
    }
    let values = u32::from_be_bytes([d[8], d[9], d[10], d[11]]) as usize;
    match &d[..4] {
        b"curv" => values <= (d.len() - 12) / 2,
        b"para" => [1, 3, 4, 5, 7]
            .get(values >> 16)
            .is_some_and(|n| d.len() >= 12 + 4 * n),
        _ => false,
    }
}

/// The smallest profile that [`describes`] an image, padded to `len`.
#[cfg(test)]
pub(super) fn test_profile(space: &[u8; 4], len: usize) -> Vec<u8> {
    let names: &[&[u8; 4]] = if space == b"GRAY" {
        &[b"kTRC"]
    } else {
        &[b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC"]
    };
    let mut icc = vec![0u8; 128];
    icc[..4].copy_from_slice(&(len as u32).to_be_bytes());
    icc[8] = 2;
    icc[12..16].copy_from_slice(b"mntr");
    icc[16..20].copy_from_slice(space);
    icc[20..24].copy_from_slice(b"XYZ ");
    icc[36..40].copy_from_slice(b"acsp");
    icc.extend((names.len() as u32).to_be_bytes());
    let data = 132 + 12 * names.len() as u32;
    for n in names {
        let (at, size) = if n.ends_with(b"XYZ") {
            (0, 20u32)
        } else {
            (20, 12)
        };
        icc.extend(*n);
        icc.extend((data + at).to_be_bytes());
        icc.extend(size.to_be_bytes());
    }
    icc.extend(b"XYZ \0\0\0\0\0\0\x80\0\0\0\x80\0\0\0\x80\0");
    icc.extend(b"curv\0\0\0\0\0\0\0\0");
    assert!(icc.len() <= len);
    icc.resize(len, 0);
    icc
}

/// The ICC profile as JPEG XL codes it: a byte stream (here the profile
/// unpredicted: its header relative to the expected one, the rest
/// copied), entropy coded with contexts from the previous two bytes.
pub(super) fn write_icc(w: &mut Bits, icc: &[u8]) {
    fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 128 {
            out.push((v as u8 & 127) | 128);
            v >>= 7;
        }
        out.push(v as u8);
    }
    let size = icc.len();
    let mut commands = Vec::new();
    if size > 128 {
        varint(&mut commands, 0); // no tag list
        commands.push(1); // copy the rest
        varint(&mut commands, (size - 128) as u64);
    }
    let mut stream = Vec::with_capacity(size + 16);
    varint(&mut stream, size as u64);
    varint(&mut stream, commands.len() as u64);
    stream.extend_from_slice(&commands);
    let head = &icc[..size.min(128)];
    for (i, &b) in head.iter().enumerate() {
        stream.push(b.wrapping_sub(icc_header_prediction(i, size as u32, head)));
    }
    stream.extend_from_slice(&icc[size.min(128)..]);

    let class = |b: u8| -> (u32, u32) {
        let p1 = match b {
            b'a'..=b'z' | b'A'..=b'Z' => 0,
            b'0'..=b'9' | b'.' | b',' => 1,
            0..=1 => 2 + b as u32,
            2..=15 => 4,
            241..=254 => 5,
            255 => 6,
            _ => 7,
        };
        let p2 = match b {
            b'a'..=b'z' | b'A'..=b'Z' => 0,
            b'0'..=b'9' | b'.' | b',' => 1,
            0..=15 => 2,
            241..=255 => 3,
            _ => 4,
        };
        (p1, p2)
    };
    let mut tokens = Tokens::with_capacity(stream.len());
    for (i, &b) in stream.iter().enumerate() {
        let ctx = if i <= 128 {
            0
        } else {
            1 + class(stream[i - 1]).0 + 8 * class(stream[i - 2]).1
        };
        tokens.push((ctx, b as u32));
    }
    w.u64(stream.len() as u64);
    let code = write_histograms(w, 41, tokens.iter().copied());
    code.put_all(w, tokens.iter().copied());
}

/// The value JPEG XL predicts for byte `i` of an ICC header.
fn icc_header_prediction(i: usize, size: u32, h: &[u8]) -> u8 {
    match i {
        0..=3 => size.to_be_bytes()[i],
        8 => 4,
        12..=23 => b"mntrRGB XYZ "[i - 12],
        36..=39 => b"acsp"[i - 36],
        41 | 42 if h[40] == b'A' => b'P',
        43 if h[40] == b'A' => b'L',
        41 if h[40] == b'M' => b'S',
        42 if h[40] == b'M' => b'F',
        43 if h[40] == b'M' => b'T',
        42 if h[40] == b'S' && h[41] == b'G' => b'I',
        43 if h[40] == b'S' && h[41] == b'G' => b' ',
        42 if h[40] == b'S' && h[41] == b'U' => b'N',
        43 if h[40] == b'S' && h[41] == b'U' => b'W',
        70 => 246,
        71 => 214,
        73 => 1,
        78 => 211,
        79 => 45,
        80..=83 => h[4 + i - 80],
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_has_to_describe_the_image() {
        for (space, channels) in [(b"RGB ", 3), (b"GRAY", 1)] {
            let good = test_profile(space, 300);
            assert!(describes(&good, channels));
            assert!(!describes(&good, 4 - channels), "for the other kind");
            let tags = good[131] as usize;
            let change = |at: usize, v: u8| {
                let mut p = good.clone();
                p[at] = v;
                describes(&p, channels)
            };
            assert!(!change(3, 0), "size");
            assert!(!change(36, 0), "signature");
            assert!(!change(8, 5), "version");
            assert!(change(8, 4));
            assert!(!change(12, b'x'), "class");
            assert!(!change(16, b'x'), "color space");
            assert!(!change(20, b'x'), "connection space");
            assert!(!change(128, 0xFF), "tag count past the end");
            assert!(!change(131, tags as u8 - 1), "a tag missing");
            for t in 0..tags {
                let entry = 132 + 12 * t;
                assert!(!change(entry, b'x'), "a tag missing");
                assert!(!change(entry + 6, 0xFF), "offset past the end");
                assert!(!change(entry + 11, 11), "cut short");
            }
            let data = 132 + 12 * tags;
            assert!(!change(data + 20, 0), "curve of another type");
            assert!(!change(data + 20 + 10, 0xFF), "more values than there are");
            for n in 0..good.len() {
                assert!(!describes(&good[..n], channels));
            }
        }
        // Primaries and curves do not make a printer profile, and connect
        // to XYZ only; for grayscale both are fine.
        for (space, channels) in [(b"RGB ", 3), (b"GRAY", 1)] {
            for (at, name) in [(12, b"prtr"), (20, b"Lab ")] {
                let mut p = test_profile(space, 300);
                p[at..at + 4].copy_from_slice(name);
                assert_eq!(describes(&p, channels), channels == 1);
            }
        }
    }

    #[test]
    fn a_lookup_table_has_to_be_whole_and_go_both_ways() {
        let mut table = b"mft2\0\0\0\0\x03\x03\x02\0".to_vec();
        table.resize(48, 0);
        table.extend([0, 2, 0, 2]);
        table.resize(52 + 2 * (2 * 3 + 8 * 3 + 2 * 3), 0);
        // The test profile, with tags of it replaced by `names`.
        let profile = |class: &[u8; 4], names: &[&[u8; 4]], table: &[u8]| {
            let mut p = test_profile(b"RGB ", 300);
            p[12..16].copy_from_slice(class);
            for (t, name) in names.iter().enumerate() {
                let e = 132 + 12 * t;
                p[e..e + 4].copy_from_slice(*name);
                p[e + 4..e + 8].copy_from_slice(&300u32.to_be_bytes());
                p[e + 8..e + 12].copy_from_slice(&(table.len() as u32).to_be_bytes());
            }
            p.extend(table);
            let len = p.len() as u32;
            p[..4].copy_from_slice(&len.to_be_bytes());
            p
        };
        let ok =
            |class, names: &[&[u8; 4]], table: &[u8]| describes(&profile(class, names, table), 3);
        for class in [b"mntr", b"prtr", b"spac"] {
            assert!(ok(class, &[b"A2B0", b"B2A0"], &table));
            assert!(!ok(class, &[b"A2B0"], &table));
        }
        // One way only, beside primaries and curves: those are used.
        let mut p = test_profile(b"RGB ", 312);
        p.splice(204..204, [&b"A2B0"[..], &[0, 0, 1, 0, 0, 0, 0, 4]].concat());
        p.truncate(312);
        p[131] = 7;
        for t in 0..6 {
            p[132 + 12 * t + 7] += 12; // the table of tags grew
        }
        assert!(describes(&p, 3));
        assert!(ok(b"scnr", &[b"A2B0"], &table));
        // A tag that is not needed still has to lie inside the profile.
        let mut p = profile(b"scnr", &[b"A2B0"], &table);
        p[132 + 12 + 4] = 0xFF;
        assert!(!describes(&p, 3));
        // The other way has to be a table too.
        let mut p = profile(b"mntr", &[b"A2B0", b"B2A0"], &table);
        p[132 + 12 + 4..132 + 12 + 8].copy_from_slice(&132u32.to_be_bytes());
        assert!(!describes(&p, 3));
        assert!(!ok(b"link", &[b"A2B0", b"B2A0"], &table));
        assert!(!ok(b"scnr", &[b"A2B0"], &table[..table.len() - 1]));
        table[..4].copy_from_slice(b"mft1");
        assert!(!ok(b"scnr", &[b"A2B0"], &table));
        table.resize(48 + 768 + 24 + 768, 0);
        assert!(ok(b"scnr", &[b"A2B0"], &table));
        table[8] = 4;
        assert!(!ok(b"scnr", &[b"A2B0"], &table), "from four channels");
    }
}
