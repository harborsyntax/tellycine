//! Reads the bit-by-bit fields of video and sound headers. Reading past the end gives `None`.

pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, at: 0 }
    }

    /// How many bits have been read.
    pub fn place(&self) -> usize {
        self.at
    }

    pub fn bit(&mut self) -> Option<bool> {
        let byte = self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    /// Up to 32 bits as a number.
    pub fn take(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0u32, |n, _| Some(n << 1 | u32::from(self.bit()?)))
    }

    pub fn skip(&mut self, count: usize) -> Option<()> {
        self.at += count;
        (self.at <= self.data.len() * 8).then_some(())
    }

    /// An Exp-Golomb number: `ue(v)` in the video standards.
    pub fn number(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.bit()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.take(zeros)?)
    }

    /// Passes over several.
    pub fn numbers(&mut self, count: usize) -> Option<()> {
        (0..count).try_for_each(|_| self.number().map(|_| ()))
    }

    /// A signed one: `se(v)`.
    pub fn signed(&mut self) -> Option<i32> {
        let n = self.number()?;
        let half = n.div_ceil(2) as i32;
        Some(if n % 2 == 1 { half } else { -half })
    }
}

#[cfg(test)]
mod tests {
    use super::Bits;

    #[test]
    fn numbers_are_read_as_the_standards_write_them() {
        // 1, 010, 011, 00100, then nothing.
        let mut bits = Bits::new(&[0b1010_0110, 0b0100_0000]);
        assert_eq!((bits.number(), bits.number(), bits.number(), bits.number()), (Some(0), Some(1), Some(2), Some(3)));
        assert_eq!(bits.take(5), None);
        let mut bits = Bits::new(&[0b0100_1100]);
        assert_eq!((bits.signed(), bits.signed()), (Some(1), Some(-1)));
    }
}
