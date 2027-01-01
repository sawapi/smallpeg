//! Entropy decoding: prefix and ANS codes, and the map from contexts to
//! them.

use super::bits::BitReader;
use crate::Error;
use crate::jxl::bits::ceil_log2;
use crate::jxl::entropy::{
    Bucket, LENGTH_CODE, LENGTH_ORDER, LOGCOUNT_CODE, Split, alias_table, ans_precision,
};

/// What an ANS state has to be after the last symbol.
const FINAL_STATE: u32 = 0x13_0000;

/// Entropy codes for a set of contexts.
pub(in crate::jxl) struct Codes {
    /// Which code each context uses.
    map: Vec<u8>,
    splits: Vec<Split>,
    kind: Kind,
}

enum Kind {
    Prefix(Vec<Prefix>),
    Ans {
        /// States in a bucket of the alias tables, as a power of two.
        log_bucket: u32,
        /// The alias table of each code.
        buckets: Vec<[Slot; 256]>,
    },
}

/// A [`Bucket`] with the frequencies of its two symbols.
#[derive(Clone, Copy, Default)]
struct Slot {
    cutoff: u16,
    symbol: u8,
    add: u16,
    own: u16,
    other: u16,
}

impl Codes {
    /// The codes for `contexts` contexts.
    pub(in crate::jxl) fn read(r: &mut BitReader, contexts: usize) -> Result<Codes, Error> {
        r.expect(1, 0)?; // no LZ77
        let map = if contexts > 1 {
            read_context_map(r, contexts)?
        } else {
            vec![0; contexts]
        };
        let count = map.iter().max().map_or(0, |&m| m as usize + 1);
        let prefix = r.bit();
        let log_alpha = if prefix { 15 } else { 5 + r.bits(2) };
        let splits = (0..count)
            .map(|_| read_split(r, log_alpha))
            .collect::<Result<Vec<_>, _>>()?;
        let kind = if prefix {
            let sizes: Vec<usize> = (0..count).map(|_| read_varint16(r) as usize + 1).collect();
            let mut codes = Vec::with_capacity(count);
            for (&size, &split) in sizes.iter().zip(&splits) {
                // So no more is allocated than the data could describe.
                r.check()?;
                fits(split, size)?;
                codes.push(Prefix::read(r, size)?);
            }
            Kind::Prefix(codes)
        } else {
            let mut buckets = vec![[Slot::default(); 256]; count];
            for (to, &split) in buckets.iter_mut().zip(&splits) {
                let f = read_ans_histogram(r, log_alpha)?;
                fits(split, f.iter().rposition(|&f| f > 0).map_or(0, |i| i + 1))?;
                for (i, (to, b)) in to.iter_mut().zip(alias_table(&f, log_alpha)).enumerate() {
                    let Bucket {
                        cutoff,
                        symbol,
                        add,
                    } = b;
                    *to = Slot {
                        cutoff,
                        symbol,
                        add,
                        own: f[i],
                        other: f[symbol as usize],
                    };
                }
            }
            Kind::Ans {
                log_bucket: 12 - log_alpha,
                buckets,
            }
        };
        r.check()?;
        Ok(Codes { map, splits, kind })
    }
}

/// One stream of symbols.
pub(in crate::jxl) struct Symbols<'c> {
    codes: &'c Codes,
    state: u32,
}

impl<'c> Symbols<'c> {
    pub(in crate::jxl) fn new(codes: &'c Codes, r: &mut BitReader) -> Self {
        let state = match codes.kind {
            Kind::Prefix(_) => FINAL_STATE,
            Kind::Ans { .. } => r.bits(32),
        };
        Symbols { codes, state }
    }

    /// The next value, in context `ctx`.
    #[inline(always)]
    pub(in crate::jxl) fn next(&mut self, r: &mut BitReader, ctx: usize) -> u32 {
        // Enough for all of it: 16 bits for the symbol, 31 raw ones.
        r.fill();
        let code = self.codes.map[ctx] as usize;
        let token = match &self.codes.kind {
            Kind::Ans {
                log_bucket,
                buckets,
            } => {
                let low = self.state & 0xFFF;
                let i = (low >> log_bucket) as usize;
                let place = (low & ((1 << log_bucket) - 1)) as u16;
                let b = &buckets[code][i];
                let (token, f, at) = if place >= b.cutoff {
                    (b.symbol as usize, b.other, b.add.wrapping_add(place))
                } else {
                    (i, b.own, place)
                };
                self.state = f as u32 * (self.state >> 12) + at as u32;
                if self.state < 1 << 16 {
                    self.state = self.state << 16 | r.take(16);
                }
                token
            }
            Kind::Prefix(codes) => codes[code].next(r),
        };
        let split = self.codes.splits[code];
        let t = token as u32;
        if t < 1 << split.exponent {
            return t;
        }
        let t = t - (1 << split.exponent);
        let (row, msb) = (t >> split.msb, t & ((1 << split.msb) - 1));
        let raw = split.exponent - split.msb + row;
        (1 << split.msb | msb) << raw | r.take(raw)
    }

    /// An error if the symbols were not what was written, as far as shows:
    /// an ANS code ends in a known state.
    pub(in crate::jxl) fn finish(self, r: &BitReader) -> Result<(), Error> {
        r.check()?;
        if self.state == FINAL_STATE {
            Ok(())
        } else {
            Err(Error::Damaged)
        }
    }
}

/// How the values of a code of up to two to the `log_alpha` symbols split.
fn read_split(r: &mut BitReader, log_alpha: u32) -> Result<Split, Error> {
    let exponent = r.bits(ceil_log2(log_alpha as usize + 1));
    if exponent > log_alpha {
        return Err(Error::Damaged);
    }
    let mut msb = 0;
    if exponent != log_alpha {
        msb = r.bits(ceil_log2(exponent as usize + 1));
        if msb > exponent {
            return Err(Error::Damaged);
        }
        r.expect(ceil_log2((exponent - msb) as usize + 1), 0)?; // low bits
    }
    Ok(Split { exponent, msb })
}

/// An error if the last of `size` tokens is for values past 32 bits.
fn fits(split: Split, size: usize) -> Result<(), Error> {
    let past = size.saturating_sub(1 + (1 << split.exponent));
    if split.exponent as usize + (past >> split.msb) < 32 {
        Ok(())
    } else {
        Err(Error::Damaged)
    }
}

fn read_varint16(r: &mut BitReader) -> u32 {
    if !r.bit() {
        return 0;
    }
    let n = r.bits(4);
    (1 << n) + r.bits(n)
}

fn read_u8(r: &mut BitReader) -> u32 {
    if !r.bit() {
        return 0;
    }
    let n = r.bits(3);
    (1 << n) + r.bits(n)
}

/// The code of each of `contexts` contexts, more than one.
pub(super) fn read_context_map(r: &mut BitReader, contexts: usize) -> Result<Vec<u8>, Error> {
    let mut map = Vec::with_capacity(contexts);
    if r.bit() {
        let n = r.bits(2);
        map.extend((0..contexts).map(|_| r.bits(n) as u8));
    } else {
        let mtf = r.bit();
        let codes = Codes::read(r, 1)?;
        let mut symbols = Symbols::new(&codes, r);
        for _ in 0..contexts {
            map.push(u8::try_from(symbols.next(r, 0)).map_err(|_| Error::Damaged)?);
        }
        symbols.finish(r)?;
        if mtf {
            let mut order: [u8; 256] = std::array::from_fn(|i| i as u8);
            for m in &mut map {
                let i = *m as usize;
                *m = order[i];
                order[..=i].rotate_right(1);
            }
        }
    }
    r.check()?;
    // The codes have to be numbered without a gap.
    let mut used = [false; 256];
    for &m in &map {
        used[m as usize] = true;
    }
    let count = used.iter().take_while(|&&u| u).count();
    if used[count..].contains(&true) {
        return Err(Error::Damaged);
    }
    Ok(map)
}

/// The frequencies of an ANS code, 4096 in all, for the whole alphabet of
/// two to the `log_alpha`.
fn read_ans_histogram(r: &mut BitReader, log_alpha: u32) -> Result<Vec<u16>, Error> {
    let mut f = vec![0u16; 1 << log_alpha];
    if r.bit() {
        let two = r.bit();
        let a = read_u8(r) as usize;
        if !two {
            *f.get_mut(a).ok_or(Error::Damaged)? = 4096;
            return Ok(f);
        }
        let b = read_u8(r) as usize;
        let p = r.bits(12) as u16;
        if a == b || a.max(b) >= f.len() {
            return Err(Error::Damaged);
        }
        (f[a], f[b]) = (p, 4096 - p);
        return Ok(f);
    }
    r.expect(1, 0)?; // not a flat code
    let len = (0..3).take_while(|_| r.bit()).count() as u32;
    let shift = (1 << len) + r.bits(len) - 1;
    let size = read_u8(r) as usize + 3;
    if shift > 13 || size > f.len() {
        return Err(Error::Damaged);
    }
    // The bit length of each frequency; the first of the longest is what
    // the others leave.
    let mut lens = [0u32; 256];
    for l in &mut lens[..size] {
        r.fill();
        let code = LOGCOUNT_CODE
            .iter()
            .position(|&(nb, v)| r.peek(nb) as u64 == v)
            .ok_or(Error::Damaged)?;
        if code == 13 {
            return Err(Error::Unsupported); // a repeat
        }
        r.skip(LOGCOUNT_CODE[code].0);
        *l = code as u32;
    }
    let longest = *lens.iter().max().unwrap();
    let rest = lens.iter().position(|&l| l == longest).unwrap();
    let mut total = 0;
    for (i, &l) in lens[..size].iter().enumerate() {
        if l == 0 || i == rest {
            continue;
        }
        let bits = ans_precision(shift, l - 1);
        let v = (1 << (l - 1)) + (r.bits(bits) << (l - 1 - bits));
        f[i] = v as u16;
        total += v;
    }
    // (All of them zero leaves a code with one symbol, which is fine.)
    if total >= 4096 {
        return Err(Error::Damaged);
    }
    f[rest] = 4096 - total as u16;
    Ok(f)
}

/// Codes of up to this many bits are looked up at once.
const QUICK: u32 = 9;

/// A prefix code.
struct Prefix {
    /// By the next `QUICK` bits: the symbol and the length of its code, 255
    /// if it is a longer one.
    quick: Vec<(u16, u8)>,
    /// By length, from the code's first bit down: the first code past those
    /// of this length, as 15 bits.
    end: [u32; 16],
    /// What to add to a code of this length for its place in `symbols`.
    add: [i32; 16],
    /// The symbols by length, then value.
    symbols: Vec<u16>,
}

impl Prefix {
    /// The code for an alphabet of `size`.
    fn read(r: &mut BitReader, size: usize) -> Result<Prefix, Error> {
        if size == 1 {
            return Ok(Prefix::only(0));
        }
        match r.bits(2) {
            0 => {}
            1 => {
                r.expect(2, 0)?; // one symbol
                let s = r.bits(ceil_log2(size)) as usize;
                return if s < size {
                    Ok(Prefix::only(s as u16))
                } else {
                    Err(Error::Damaged)
                };
            }
            _ => return Err(Error::Unsupported), // skipped lengths
        }
        let mut lens = [0u8; 18];
        let mut space = 32;
        let mut given = 0;
        for &s in &LENGTH_ORDER {
            r.fill();
            let l = LENGTH_CODE
                .iter()
                .position(|&(nb, v)| r.peek(nb) as u64 == v)
                .ok_or(Error::Damaged)?;
            r.skip(LENGTH_CODE[l].0);
            lens[s] = l as u8;
            if l > 0 {
                space -= 32 >> l;
                given += 1;
            }
            if space <= 0 {
                break;
            }
        }
        let code = if given == 1 {
            Prefix::only(lens.iter().position(|&l| l > 0).unwrap() as u16)
        } else if space == 0 {
            Prefix::new(&lens)?
        } else {
            return Err(Error::Damaged);
        };
        let mut lens = vec![0u8; size];
        for l in &mut lens {
            r.fill();
            let v = code.next(r);
            if v > 15 {
                return Err(Error::Unsupported); // a repeat
            }
            *l = v as u8;
        }
        Prefix::new(&lens)
    }

    /// A code of one symbol, which takes no bits.
    fn only(s: u16) -> Prefix {
        Prefix {
            quick: vec![(s, 0); 1 << QUICK],
            end: [0; 16],
            add: [0; 16],
            symbols: Vec::new(),
        }
    }

    /// The code whose symbols have codes of `lens` bits, 0 for none.
    fn new(lens: &[u8]) -> Result<Prefix, Error> {
        let mut count = [0u32; 16];
        for &l in lens {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let (mut end, mut add, mut next) = ([0u32; 16], [0i32; 16], [0usize; 16]);
        let (mut code, mut before) = (0u32, 0u32);
        for l in 1..16 {
            add[l] = before as i32 - (code >> (15 - l)) as i32;
            next[l] = before as usize;
            code += count[l] << (15 - l);
            before += count[l];
            end[l] = code;
        }
        // Every code has to stand for something.
        if code != 1 << 15 {
            return Err(Error::Damaged);
        }
        let mut symbols = vec![0u16; before as usize];
        for (s, &l) in lens.iter().enumerate().filter(|x| *x.1 > 0) {
            symbols[next[l as usize]] = s as u16;
            next[l as usize] += 1;
        }
        let mut p = Prefix {
            quick: Vec::new(),
            end,
            add,
            symbols,
        };
        p.quick = (0..1u32 << QUICK)
            .map(|bits| match p.slow(bits) {
                (s, l) if l as u32 <= QUICK => (s, l),
                _ => (0, 255),
            })
            .collect();
        Ok(p)
    }

    /// The symbol and length of the code that `bits` starts with, its first
    /// bit the lowest.
    fn slow(&self, bits: u32) -> (u16, u8) {
        let code = (bits & 0x7FFF).reverse_bits() >> 17;
        let l = (1..15).find(|&l| code < self.end[l]).unwrap_or(15);
        let at = (code >> (15 - l)) as i32 + self.add[l];
        (self.symbols[at as usize], l as u8)
    }

    /// The next symbol, at most 15 bits that are ready.
    #[inline(always)]
    fn next(&self, r: &mut BitReader) -> usize {
        let (mut s, mut l) = self.quick[r.peek(QUICK) as usize];
        if l == 255 {
            (s, l) = self.slow(r.peek(15));
        }
        r.skip(l as u32);
        s as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jxl::bits::Bits;
    use crate::jxl::entropy::{Tokens, write_context_map, write_histograms};

    fn random(seed: u64) -> impl FnMut(u32) -> u32 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move |below| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (((x >> 32) * below as u64) >> 32) as u32
        }
    }

    /// Token sets of all kinds: few and many contexts, tokens and values.
    fn sets() -> Vec<(usize, Tokens)> {
        let mut sets = vec![
            (1, vec![(0, 0)]),
            (1, vec![(0, 7); 50]),
            (1, (0..5000).map(|i| (0, (i % 2) * 90)).collect()),
            (3, (0..300).map(|i| (i % 3, 0)).collect()),
        ];
        for seed in 0..120 {
            let mut rnd = random(seed + 1);
            let contexts = 1 + rnd([1, 4, 60, 2000][seed as usize % 4]) as usize;
            let n = 1 + rnd([20, 400, 20_000][seed as usize % 3]) as usize;
            // Each context has values around a size of its own.
            let wide = 1 + rnd(17);
            let tokens = (0..n)
                .map(|_| {
                    let c = rnd(contexts as u32);
                    let bits = rnd(1 + c * 7 % wide);
                    (c, rnd(1 << bits))
                })
                .collect();
            sets.push((contexts, tokens));
        }
        sets
    }

    fn write(contexts: usize, tokens: &Tokens) -> Vec<u8> {
        let mut w = Bits::default();
        let code = write_histograms(&mut w, contexts, tokens.iter().copied());
        code.put_all(&mut w, tokens.iter().copied());
        w.put(8, 0xA5);
        w.pad();
        w.out
    }

    #[test]
    fn reads_the_tokens_that_are_written() {
        let mut kinds = [0; 2];
        for (contexts, tokens) in sets() {
            let d = write(contexts, &tokens);
            let mut r = BitReader::new(&d);
            let codes = Codes::read(&mut r, contexts).unwrap();
            kinds[matches!(codes.kind, Kind::Prefix(_)) as usize] += 1;
            let mut s = Symbols::new(&codes, &mut r);
            for &(c, v) in &tokens {
                assert_eq!(s.next(&mut r, c as usize), v);
            }
            s.finish(&r).unwrap();
            assert_eq!(r.bits(8), 0xA5);
            r.check().unwrap();
        }
        assert!(kinds[0] > 20 && kinds[1] > 20, "{kinds:?}");
    }

    #[test]
    fn reads_every_form_of_context_map() {
        for n in [1u32, 2, 3, 8, 9, 40, 128] {
            for runs in [false, true] {
                let mut rnd = random(n as u64);
                let mut map: Vec<u8> = (0..n as u8).collect();
                while map.len() < 1500 {
                    let m = rnd(n) as u8;
                    map.extend(std::iter::repeat_n(m, if runs { 30 } else { 1 }));
                }
                let mut w = Bits::default();
                write_context_map(&mut w, &map);
                w.pad();
                let mut r = BitReader::new(&w.out);
                assert_eq!(read_context_map(&mut r, map.len()), Ok(map));
            }
        }
    }

    /// Long codes, which the encoder's own histograms seldom have.
    #[test]
    fn prefix_codes_of_every_length() {
        let lens: Vec<u8> = (1..=15).chain([15]).collect();
        let p = Prefix::new(&lens).unwrap();
        for (s, &l) in lens.iter().enumerate() {
            // Ones up to the last bit, which is 0 but in the last code.
            let code = if s == 15 {
                0x7FFF
            } else {
                (1u32 << (l - 1)) - 1
            };
            let d = code.to_le_bytes();
            let mut r = BitReader::new(&d);
            r.fill();
            assert_eq!(p.next(&mut r), s);
            assert_eq!(r.bits(8), code >> l & 0xFF);
        }
        for bad in [&[1u8, 2][..], &[1, 1, 1], &[0, 0]] {
            assert!(Prefix::new(bad).is_err(), "{bad:?}");
        }
    }

    /// Damaged data gives errors or other values, never a panic.
    #[test]
    fn damage_does_no_harm() {
        let (mut errors, mut all) = (0, 0);
        for (i, (contexts, tokens)) in sets().into_iter().enumerate() {
            let d = write(contexts, &tokens);
            let mut rnd = random(i as u64 + 999);
            for round in 0..60 {
                let mut bad = d.clone();
                if round % 4 == 0 {
                    bad.truncate(rnd(d.len() as u32) as usize);
                } else {
                    let at = rnd((d.len() as u32).min(if round % 2 == 0 { 40 } else { 9999 }));
                    bad[at as usize] ^= 1 << rnd(8);
                }
                let mut r = BitReader::new(&bad);
                all += 1;
                let read = Codes::read(&mut r, contexts).and_then(|codes| {
                    let mut s = Symbols::new(&codes, &mut r);
                    for &(c, _) in &tokens {
                        s.next(&mut r, c as usize);
                    }
                    s.finish(&r)
                });
                errors += read.is_err() as u32;
            }
        }
        assert!(errors * 2 > all, "{errors} of {all}");
    }
}
