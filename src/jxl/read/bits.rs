//! The bit reader and the number forms of JPEG XL headers.

use crate::Error;

/// Bits read least significant first. Past the end of the data there are
/// zeros; [`check`](BitReader::check) tells.
pub(in crate::jxl) struct BitReader<'a> {
    d: &'a [u8],
    /// The next byte to take into `acc`; goes on past the end.
    pos: usize,
    acc: u64,
    /// Bits of `acc` that count. Those above may hold data already.
    n: u32,
}

impl<'a> BitReader<'a> {
    pub(in crate::jxl) fn new(d: &'a [u8]) -> Self {
        BitReader {
            d,
            pos: 0,
            acc: 0,
            n: 0,
        }
    }

    /// Makes 56 or more bits ready.
    #[inline(always)]
    pub(in crate::jxl) fn fill(&mut self) {
        if let Some(b) = self.d.get(self.pos..self.pos + 8) {
            self.acc |= u64::from_le_bytes(b.try_into().unwrap()) << self.n;
            self.pos += (63 - self.n as usize) >> 3;
            self.n |= 56;
        } else {
            self.fill_at_end();
        }
    }

    #[cold]
    fn fill_at_end(&mut self) {
        while self.n < 56 {
            self.acc |= (self.d.get(self.pos).copied().unwrap_or(0) as u64) << self.n;
            self.pos += 1;
            self.n += 8;
        }
    }

    /// The next 32 bits or fewer of those that are ready.
    #[inline(always)]
    pub(in crate::jxl) fn peek(&self, n: u32) -> u32 {
        debug_assert!(n <= 32 && n <= self.n);
        (self.acc & ((1 << n) - 1)) as u32
    }

    #[inline(always)]
    pub(in crate::jxl) fn skip(&mut self, n: u32) {
        debug_assert!(n <= self.n);
        self.acc >>= n;
        self.n -= n;
    }

    /// Takes 32 bits or fewer of those that are ready.
    #[inline(always)]
    pub(in crate::jxl) fn take(&mut self, n: u32) -> u32 {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    /// The next `n` bits, at most 32.
    pub(in crate::jxl) fn bits(&mut self, n: u32) -> u32 {
        if self.n < n {
            self.fill();
        }
        self.take(n)
    }

    pub(in crate::jxl) fn bit(&mut self) -> bool {
        self.bits(1) != 0
    }

    /// The next `n` bits have to be `v`: what the writer puts there always.
    pub(in crate::jxl) fn expect(&mut self, n: u32, v: u32) -> Result<(), Error> {
        if self.bits(n) == v {
            Ok(())
        } else {
            self.check()?;
            Err(Error::Unsupported)
        }
    }

    /// A U32 field: a 2-bit selector, then the bits of the chosen
    /// distribution, each `(offset, bits)`.
    pub(in crate::jxl) fn u32(&mut self, dist: [(u32, u32); 4]) -> Result<u32, Error> {
        let (off, bits) = dist[self.bits(2) as usize];
        off.checked_add(self.bits(bits)).ok_or(Error::Damaged)
    }

    pub(in crate::jxl) fn u64(&mut self) -> u64 {
        match self.bits(2) {
            0 => 0,
            1 => 1 + self.bits(4) as u64,
            2 => 17 + self.bits(8) as u64,
            _ => {
                let mut v = self.bits(12) as u64;
                let mut at = 12;
                while self.bit() {
                    if at == 60 {
                        return v | (self.bits(4) as u64) << 60;
                    }
                    v |= (self.bits(8) as u64) << at;
                    at += 8;
                }
                v
            }
        }
    }

    /// Goes on to the next whole byte, over bits that have to be zero.
    pub(in crate::jxl) fn pad(&mut self) -> Result<(), Error> {
        match self.bits(self.n % 8) {
            0 => Ok(()),
            _ => Err(Error::Damaged),
        }
    }

    /// The data from here on, at a whole byte.
    pub(in crate::jxl) fn rest(&self) -> &'a [u8] {
        debug_assert!(self.n.is_multiple_of(8));
        &self.d[(self.pos - self.n as usize / 8).min(self.d.len())..]
    }

    /// An error if more was read than there is.
    pub(in crate::jxl) fn check(&self) -> Result<(), Error> {
        if self.pos <= self.d.len() + self.n as usize / 8 {
            Ok(())
        } else {
            Err(Error::Damaged)
        }
    }
}

pub(in crate::jxl) fn unpack_signed(v: u32) -> i32 {
    (v >> 1) as i32 ^ -((v & 1) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jxl::bits::{Bits, pack_signed};

    #[test]
    fn reads_what_is_written() {
        const DIST: [(u32, u32); 4] = [(0, 4), (16, 8), (272, 16), (65808, 32)];
        let mut x = 1u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let items: Vec<(u32, u64)> = (0..3000)
            .map(|i| (i % 5, next() >> (next() % 64)))
            .collect();
        let mut w = Bits::default();
        for &(kind, v) in &items {
            match kind {
                0 => w.put((v % 33) as u32, v & ((1 << (v % 33)) - 1)),
                1 => w.u32(v as u32, DIST),
                2 => w.u64(v & ((1 << 60) - 1)),
                3 => w.pad(),
                _ => w.bit(v & 1 == 1),
            }
        }
        w.pad();
        let mut r = BitReader::new(&w.out);
        for &(kind, v) in &items {
            match kind {
                0 => assert_eq!(r.bits((v % 33) as u32) as u64, v & ((1 << (v % 33)) - 1)),
                1 => assert_eq!(r.u32(DIST), Ok(v as u32)),
                2 => assert_eq!(r.u64(), v & ((1 << 60) - 1)),
                3 => assert_eq!(r.pad(), Ok(())),
                _ => assert_eq!(r.bit(), v & 1 == 1),
            }
        }
        assert_eq!((r.pad(), r.rest().len(), r.check()), (Ok(()), 0, Ok(())));
        assert_eq!((r.bits(1), r.check()), (0, Err(Error::Damaged)));
    }

    #[test]
    fn the_rest_starts_at_the_next_byte() {
        let d: Vec<u8> = (0..20).collect();
        for n in 1..=20 {
            let mut r = BitReader::new(&d);
            for _ in 0..n {
                r.bits(8);
            }
            assert_eq!(r.rest(), &d[n..]);
            r.check().unwrap();
        }
    }

    #[test]
    fn signed_values_are_unpacked() {
        for v in [0, 1, -1, 2, -2, 65535, i32::MAX, -i32::MAX, i32::MIN + 1] {
            assert_eq!(unpack_signed(pack_signed(v)), v);
        }
    }
}
