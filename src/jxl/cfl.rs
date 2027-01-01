//! Chroma from luma: in a 4:4:4 image of few colors (slides, screens,
//! documents) the chroma of a block looks like its luma, so each tile of
//! 8x8 blocks has a factor of luma that is taken off its chroma.
//!
//! What is stored is a coefficient less a rounded product. A decoder that
//! rebuilds the JPEG rounds alike and gets the coefficient back; one that
//! makes the image adds the product as it is, so that chroma coefficient
//! ends up to about half a quantizer step away from the JPEG's, or a whole
//! one where steps are fine: the rebuilding one also cuts off the factor.
//!
//! In an RGB-coded JPEG green stands for luma, and wherever the image is
//! gray, red and blue are the same as it. If they have the same quantizer
//! too, or one that divides it, a factor of 1 rounds nothing: that one is
//! used without being asked for.

use crate::math::log2;
use crate::parallel::workers;
use crate::quant::ZIGZAG;

/// Blocks along the side of a tile.
pub(super) const TILE: usize = 8;
/// Factors are in steps of one over this.
const STEPS: i32 = 84;
/// Products are fixed point with this many fractional bits.
const FRAC: u32 = 11;
const HALF: i32 = 1 << (FRAC - 1);
/// A stored coefficient stays below this.
const MAX: i32 = 4096;
/// The largest scale used: with it, products stay within 32 bits.
const MAX_SCALE: i64 = 1 << 15;
/// What a factor other than 0 has to save, in 1/16 bit: more than it
/// takes to store, as the estimate is a rough one.
const FACTOR_COST: u64 = 24 * 16;

/// The luma scales of one factor for each coefficient, in zigzag order.
pub(super) type Scales = [i32; 64];

pub(super) struct Cfl {
    /// The factors for Cb and Cr by tile, in rows of `tiles_x`.
    pub(super) maps: [Vec<i8>; 2],
    pub(super) tiles_x: usize,
    /// By factor plus 128; none for one whose products could overflow.
    scales: [Vec<Option<Scales>>; 2],
}

/// The luma to take off a coefficient.
#[inline(always)]
pub(super) fn part(luma: i16, scale: i32) -> i32 {
    (luma as i32 * scale + HALF) >> FRAC
}

/// The scales of every factor, for a chroma and the luma quantizer in
/// natural order. The integer steps are those of a decoder that rebuilds
/// the JPEG, so the rounding is too.
fn scales(luma: &[u16; 64], chroma: &[u16; 64]) -> Vec<Option<Scales>> {
    (-128..128).map(|f| scale(luma, chroma, f)).collect()
}

/// The scales of the factor `f`.
pub(super) fn scale(luma: &[u16; 64], chroma: &[u16; 64], f: i32) -> Option<Scales> {
    let f = f as i64 * (1 << FRAC) / STEPS as i64;
    let mut out = [0; 64];
    for (o, &n) in out.iter_mut().zip(&ZIGZAG).skip(1) {
        let ratio = ((luma[n] as i64) << FRAC) / chroma[n] as i64;
        // The decoder does this in 32 bits.
        let scaled = i32::try_from(f * ratio + HALF as i64).ok()? >> FRAC;
        if scaled.unsigned_abs() as i64 > MAX_SCALE {
            return None;
        }
        *o = scaled;
    }
    Some(out)
}

/// Chooses the factors of a 4:4:4 frame of `size` blocks. `block` gives a
/// block of Cb, Y or Cr (0 to 2) by its place, in zigzag order, and `q`
/// their quantizers in natural order. With `exact` the only factor is 1,
/// where it rounds nothing. None when no tile gains from one.
pub(super) fn choose<'a>(
    size: (usize, usize),
    q: [&[u16; 64]; 3],
    exact: bool,
    threads: usize,
    block: impl Fn(usize, usize, usize) -> &'a [i16; 64] + Sync,
) -> Option<Cfl> {
    let rounds = |c: usize| (1..64).any(|k| !q[1][k].is_multiple_of(q[c][k]));
    let skip = [exact && rounds(0), exact && rounds(2)];
    if skip == [true; 2] {
        return None;
    }
    let (tiles_x, tiles_y) = (size.0.div_ceil(TILE), size.1.div_ceil(TILE));
    let scales = [scales(q[1], q[0]), scales(q[1], q[2])];
    // About the bits a coefficient takes, in 1/16 bit.
    let cost: Vec<u16> = (0..MAX)
        .map(|v| match v {
            0 => 0,
            v => (16.0 * (4.0 + 1.5 * log2(v as f64))) as u16,
        })
        .collect();
    let mut rows: Vec<(usize, [Vec<i8>; 2])> = workers(threads, tiles_y, Vec::new, |rows, ty| {
        let mut row = [vec![0; tiles_x], vec![0; tiles_x]];
        // Place, luma and chroma where luma is not zero.
        let mut pairs: Vec<(u8, i16, i16)> = Vec::new();
        let across = |n: usize, t: usize| t * TILE..((t + 1) * TILE).min(n);
        for (i, row) in row.iter_mut().enumerate().filter(|r| !skip[r.0]) {
            for (tx, to) in row.iter_mut().enumerate() {
                pairs.clear();
                for y in across(size.1, ty) {
                    for x in across(size.0, tx) {
                        let (l, c) = (block(1, x, y), block(2 * i, x, y));
                        for k in 1..64 {
                            if l[k] != 0 {
                                pairs.push((k as u8, l[k], c[k]));
                            }
                        }
                    }
                }
                *to = best_factor(&pairs, &scales[i], &cost, exact);
            }
        }
        rows.push((ty, row));
    })
    .into_iter()
    .flatten()
    .collect();
    rows.sort_unstable_by_key(|r| r.0);
    let maps: [Vec<i8>; 2] =
        [0, 1].map(|i| rows.iter().flat_map(|r| r.1[i].iter().copied()).collect());
    maps.iter().flatten().any(|&f| f != 0).then_some(Cfl {
        maps,
        tiles_x,
        scales,
    })
}

/// The factor with the fewest estimated bits, looked for around the one
/// with the least squared error; with `exact`, 1 (`STEPS`) or 0.
fn best_factor(
    pairs: &[(u8, i16, i16)],
    scales: &[Option<Scales>],
    cost: &[u16],
    exact: bool,
) -> i8 {
    let Some(unit) = &scales[(128 + STEPS) as usize] else {
        return 0;
    };
    let (mut yy, mut yc) = (0i64, 0i64);
    for &(k, l, c) in pairs {
        let p = l as i64 * unit[k as usize] as i64;
        yy += (p * p) >> FRAC;
        yc += p * c as i64;
    }
    if yy == 0 || yc == 0 {
        return 0;
    }
    let bits = |f: i32| -> u64 {
        let Some(s) = &scales[(f + 128) as usize] else {
            return u64::MAX;
        };
        let mut sum = 0u64;
        for &(k, l, c) in pairs {
            let left = c as i32 - part(l, s[k as usize & 63]);
            match cost.get(left.unsigned_abs() as usize) {
                Some(&b) => sum += b as u64,
                None => return u64::MAX,
            }
        }
        sum
    };
    let guess = (STEPS as f64 * yc as f64 / yy as f64).clamp(-128.0, 127.0) as i32;
    let none = bits(0);
    let mut best = (0, none.saturating_sub(FACTOR_COST));
    if exact {
        return if bits(STEPS) < best.1 { STEPS as i8 } else { 0 };
    }
    // Most tiles of a photo: far from a gain, so none is looked for.
    if bits(guess) > none.saturating_add(none / 64) {
        return 0;
    }
    for (n, step) in [16, 6, 2, 1].into_iter().enumerate() {
        let at = if n == 0 { guess } else { best.0 };
        for d in -2..=2 {
            let f = (at + d * step).clamp(-128, 127);
            // The middle one is the best so far, but for the first round.
            if n > 0 && d == 0 {
                continue;
            }
            let b = bits(f);
            if b < best.1 {
                best = (f, b);
            }
        }
    }
    best.0 as i8
}

impl Cfl {
    /// The coefficients of a chroma block (of Cr or else Cb) with its part
    /// of luma taken off, in `buf` if there is any. DC stays as it is.
    #[inline(always)]
    pub(super) fn take_off<'a>(
        &self,
        cr: bool,
        (x, y): (usize, usize),
        luma: &[i16; 64],
        chroma: &'a [i16; 64],
        buf: &'a mut [i16; 64],
    ) -> &'a [i16; 64] {
        let f = self.maps[cr as usize][y / TILE * self.tiles_x + x / TILE];
        match &self.scales[cr as usize][(f as i32 + 128) as usize] {
            Some(s) if f != 0 => {
                *buf = std::array::from_fn(|k| (chroma[k] as i32 - part(luma[k], s[k])) as i16);
                buf
            }
            _ => chroma,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_factor_and_takes_luma_off() {
        // Chroma at -40/84 of luma, but for one block without luma.
        let q = [10u16; 64];
        let all = scales(&q, &q);
        let scale = all[128 - 40].as_ref().unwrap();
        let luma: [i16; 64] = std::array::from_fn(|k| ((k * 37 + 11) % 101) as i16 - 50);
        let chroma = std::array::from_fn(|k| match k {
            0 => 77,
            _ => part(luma[k], scale[k]) as i16,
        });
        let zero = [0i16; 64];
        let cfl = choose((9, 1), [&q; 3], false, 1, |c, x, _| match (c, x) {
            (1, 0..8) => &luma,
            (0, 0..8) => &chroma,
            _ => &zero,
        })
        .unwrap();
        assert_eq!(cfl.maps, [vec![-40, 0], vec![0, 0]]);
        let mut buf = [1i16; 64];
        let left = cfl.take_off(false, (3, 0), &luma, &chroma, &mut buf);
        assert_eq!((left[0], &left[1..]), (77, &zero[1..]));
        assert_eq!(
            cfl.take_off(true, (3, 0), &luma, &chroma, &mut buf),
            &chroma
        );
    }

    #[test]
    fn exact_is_only_a_factor_of_one_that_rounds_nothing() {
        let green: [i16; 64] = std::array::from_fn(|k| ((k * 37 + 11) % 101) as i16 - 50);
        let double = green.map(|v| v * 2);
        let of = |q: [&[u16; 64]; 3], other: &[i16; 64]| {
            choose((8, 8), q, true, 1, |c, _, _| match c {
                1 => &green,
                _ => other,
            })
        };
        let (q, half, odd) = ([10u16; 64], [5u16; 64], [7u16; 64]);
        assert_eq!(of([&q; 3], &green).unwrap().maps, [[84], [84]]);
        // Half the step: twice the coefficient. Red's steps do not divide.
        let cfl = of([&odd, &q, &half], &double).unwrap();
        assert_eq!(cfl.maps, [[0], [84]]);
        let mut buf = [0; 64];
        let left = cfl.take_off(true, (7, 7), &green, &double, &mut buf);
        assert_eq!(left[1..], [0; 63]);
        assert!(of([&odd, &q, &odd], &green).is_none());
    }

    #[test]
    fn factors_that_could_overflow_are_not_used() {
        // 16-bit tables at their extremes: a ratio of 65535 and its inverse.
        let (fine, coarse) = ([1u16; 64], [u16::MAX; 64]);
        let steep = scales(&coarse, &fine);
        assert!(steep[128].is_some() && steep[0].is_none() && steep[255].is_none());
        assert!(scales(&fine, &coarse).iter().all(Option::is_some));
        for s in steep.iter().flatten().flatten() {
            assert!((i16::MIN as i64 * *s as i64).abs() + (HALF as i64) <= i32::MAX as i64);
        }
        let all = [i16::MAX; 64];
        assert!(choose((8, 8), [&fine, &coarse, &fine], false, 1, |_, _, _| &all).is_none());
    }
}
