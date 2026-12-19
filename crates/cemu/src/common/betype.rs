//! Port of `src/Common/betype.h`: values stored big endian, as the guest sees them.

/// `SwapEndian<T>`
pub trait SwapEndian: Copy {
    fn swap_endian(self) -> Self;
}

macro_rules! swap_int {
    ($($t:ty),*) => {$(
        impl SwapEndian for $t {
            #[inline]
            fn swap_endian(self) -> Self {
                self.swap_bytes()
            }
        }
    )*};
}
swap_int!(u8, u16, u32, u64, i8, i16, i32, i64);

impl SwapEndian for f32 {
    #[inline]
    fn swap_endian(self) -> Self {
        Self::from_bits(self.to_bits().swap_bytes())
    }
}

impl SwapEndian for f64 {
    #[inline]
    fn swap_endian(self) -> Self {
        Self::from_bits(self.to_bits().swap_bytes())
    }
}

/// `_BE`: swap if native isn't big endian
#[inline]
pub fn _BE<T: SwapEndian>(value: T) -> T {
    value.swap_endian()
}

/// `betype<T>`
#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct betype<T: SwapEndian> {
    m_value: T,
}

impl<T: SwapEndian> betype<T> {
    #[inline]
    pub fn new(value: T) -> Self {
        Self { m_value: value.swap_endian() }
    }

    /// `from_bevalue`
    #[inline]
    pub const fn from_bevalue(value: T) -> Self {
        Self { m_value: value }
    }

    /// returns LE value
    #[inline]
    pub fn value(self) -> T {
        self.m_value.swap_endian()
    }

    /// returns BE value
    #[inline]
    pub const fn bevalue(self) -> T {
        self.m_value
    }

    /// `operator=(T)`
    #[inline]
    pub fn set(&mut self, value: T) {
        self.m_value = value.swap_endian();
    }
}

impl<T: SwapEndian + std::fmt::Debug> std::fmt::Debug for betype<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.value().fmt(f)
    }
}

impl<T: SwapEndian> From<T> for betype<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

pub type uint64be = betype<u64>;
pub type uint32be = betype<u32>;
pub type uint16be = betype<u16>;
pub type uint8be = betype<u8>;
pub type sint64be = betype<i64>;
pub type sint32be = betype<i32>;
pub type sint16be = betype<i16>;
pub type sint8be = betype<i8>;
pub type float32be = betype<f32>;
pub type float64be = betype<f64>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_big_endian() {
        let v = uint32be::new(0x1122_3344);
        assert_eq!(v.bevalue(), 0x4433_2211);
        assert_eq!(v.value(), 0x1122_3344);
        assert_eq!(std::mem::size_of::<sint16be>(), 2);
        assert_eq!(float32be::new(1.0).bevalue().to_bits(), 0x0000_803F);
    }
}
