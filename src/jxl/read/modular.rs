//! Modular decoding: the tree, and the channels of a stream.

use super::bits::{BitReader, unpack_signed};
use super::entropy::{Codes, Symbols};
use crate::Error;
use crate::jxl::modular::{
    Flat, Near, PRED_GRADIENT, PRED_WEIGHTED, PRED_ZERO, PROP_CHANNEL, PROP_STREAM, PROP_WP, Tree,
    Wp,
};

/// Far more nodes than the encoder's trees have.
const MAX_NODES: usize = 4096;
/// Everything coded this way (quantizers, DC, factors) is below this.
const MAX_VALUE: i64 = 1 << 16;

pub(super) fn read_tree(r: &mut BitReader) -> Result<Tree, Error> {
    let codes = Codes::read(r, 6)?;
    let mut s = Symbols::new(&codes, r);
    let mut nodes = Vec::new();
    let mut leaves = 0;
    let mut wp = false;
    // Nodes announced by the ones before them.
    let mut waiting = 1;
    while waiting > 0 {
        waiting -= 1;
        if nodes.len() == MAX_NODES {
            return Err(Error::Unsupported);
        }
        match s.next(r, 1) {
            0 => {
                let pred = s.next(r, 2);
                let plain = [3, 4, 5].map(|c| s.next(r, c)) == [0; 3];
                if !plain || ![PRED_ZERO, PRED_GRADIENT, PRED_WEIGHTED].contains(&pred) {
                    return Err(Error::Unsupported);
                }
                wp |= pred == PRED_WEIGHTED;
                nodes.push(Flat::Leaf { pred, ctx: leaves });
                leaves += 1;
            }
            p => {
                let prop = p - 1;
                if ![PROP_CHANNEL, PROP_STREAM, PROP_WP].contains(&prop) {
                    return Err(Error::Unsupported);
                }
                wp |= prop == PROP_WP;
                let val = unpack_signed(s.next(r, 0));
                let left = nodes.len() + waiting + 1;
                nodes.push(Flat::Split { prop, val, left });
                waiting += 2;
            }
        }
    }
    s.finish(r)?;
    Ok(Tree {
        nodes,
        leaves: leaves as usize,
        wp,
    })
}

/// The channels of stream number `stream`, which have these widths and
/// heights, with the header before them.
pub(super) fn read_stream(
    r: &mut BitReader,
    tree: &Tree,
    codes: &Codes,
    stream: usize,
    sizes: &[(usize, usize)],
) -> Result<Vec<Vec<i32>>, Error> {
    r.expect(1, 1)?; // global tree
    r.expect(1, 1)?; // default weighted predictor parameters
    r.expect(2, 0)?; // no transforms
    let mut symbols = Symbols::new(codes, r);
    let mut props = [0i32; 16];
    props[PROP_STREAM as usize] = stream as i32;
    let mut out = Vec::with_capacity(sizes.len());
    for (i, &(w, h)) in sizes.iter().enumerate() {
        props[PROP_CHANNEL as usize] = i as i32;
        let mut v = vec![0i32; w * h];
        let mut wp = tree.wp.then(|| Wp::new(w));
        for y in 0..h {
            for x in 0..w {
                let near = Near::new(&v, w, x, y);
                let mut weighted = 0;
                if let Some(wp) = &mut wp {
                    (weighted, props[PROP_WP as usize]) = wp.predict(x, y, &near);
                }
                let (pred, ctx) = tree.leaf(&props);
                let diff = unpack_signed(symbols.next(r, ctx as usize));
                let val = near.guess(pred, weighted) + diff as i64;
                if val.abs() >= MAX_VALUE {
                    return Err(Error::Damaged);
                }
                v[y * w + x] = val as i32;
                if let Some(wp) = &mut wp {
                    wp.update(val, x, y);
                }
            }
        }
        // (Before memory for the next one.)
        r.check()?;
        out.push(v);
    }
    symbols.finish(r)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jxl::bits::Bits;
    use crate::jxl::entropy::{Tokens, write_histograms};
    use crate::jxl::modular::{Node, modular_header, split, stream_tokens};

    /// The tree and two streams as the encoder writes them.
    fn written(chans: &[(&[i32], usize, usize)]) -> Vec<u8> {
        let leaf = |pred| Node::Leaf { pred };
        let tree = Tree::new(split(
            PROP_STREAM,
            4,
            split(PROP_CHANNEL, 0, leaf(PRED_GRADIENT), leaf(PRED_ZERO)),
            split(
                PROP_WP,
                -3,
                split(PROP_WP, 20, leaf(PRED_WEIGHTED), leaf(PRED_WEIGHTED)),
                leaf(PRED_WEIGHTED),
            ),
        ));
        let mut w = Bits::default();
        let t = tree.tokens();
        write_histograms(&mut w, 6, t.iter().copied()).put_all(&mut w, t.iter().copied());
        let streams = [3, 5].map(|stream| {
            let mut t = Tokens::new();
            stream_tokens(&tree, stream, chans, &mut t, None);
            t
        });
        let code = write_histograms(&mut w, tree.leaves, streams.iter().flatten().copied());
        for t in &streams {
            modular_header(&mut w);
            code.put_all(&mut w, t.iter().copied());
        }
        w.pad();
        w.out
    }

    fn read(d: &[u8], sizes: &[(usize, usize)]) -> Result<[Vec<Vec<i32>>; 2], Error> {
        let mut r = BitReader::new(d);
        let tree = read_tree(&mut r)?;
        let codes = Codes::read(&mut r, tree.leaves)?;
        let first = read_stream(&mut r, &tree, &codes, 3, sizes)?;
        let second = read_stream(&mut r, &tree, &codes, 5, sizes)?;
        r.pad()?;
        Ok([first, second])
    }

    #[test]
    fn channels_come_back() {
        let mut x = 7u32;
        let mut noise = || {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (x >> 16) as i32
        };
        for (w, h) in [(1, 1), (1, 9), (9, 1), (2, 2), (70, 40)] {
            let smooth: Vec<i32> = (0..w * h)
                .map(|i| ((i % w) * 9 + (i / w) * 5) as i32 - 200 + noise() % 7)
                .collect();
            // (Wider than any DC; the writer has no room for much more.)
            let rough: Vec<i32> = (0..w * h).map(|_| noise() - 16384).collect();
            let flat = vec![65535; 3];
            let chans = [(&smooth[..], w, h), (&rough[..], w, h), (&flat[..], 3, 1)];
            let d = written(&chans);
            let sizes = chans.map(|c| (c.1, c.2));
            let want = vec![smooth.clone(), rough.clone(), flat.clone()];
            assert_eq!(read(&d, &sizes).unwrap(), [want.clone(), want]);
            // Damaged, it gives anything but a panic.
            for at in 0..d.len().min(400) * 8 {
                let mut bad = d.clone();
                bad[at / 8] ^= 1 << (at % 8);
                let _ = read(&bad, &sizes);
            }
            assert_eq!(read(&d[..d.len() / 2], &sizes), Err(Error::Damaged));
        }
    }
}
