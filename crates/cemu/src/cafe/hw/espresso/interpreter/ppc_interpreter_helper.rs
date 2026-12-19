//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterHelper.h`.

pub static PPC_CMP_AND_MASK: [u32; 8] = [
    0xfffffff0, 0xffffff0f, 0xfffff0ff, 0xffff0fff, 0xfff0ffff, 0xff0fffff, 0xf0ffffff, 0x0fffffff,
];

/// `ppc_word_rotl`
#[inline]
pub const fn ppc_word_rotl(data: u32, n: u32) -> u32 {
    data.rotate_left(n & 0x1F)
}

/// `ppc_mask`
#[inline]
pub const fn ppc_mask(mb: i32, me: i32) -> u32 {
    let mask_mb = 0xFFFFFFFF_u32.wrapping_shr(mb as u32);
    let mask_me = 0xFFFFFFFF_u32.wrapping_shl(31_i32.wrapping_sub(me) as u32);
    if mb <= me { mask_mb & mask_me } else { mask_mb | mask_me }
}

/// `ppc_carry_3`
#[inline]
pub const fn ppc_carry_3(a: u32, b: u32, c: u32) -> bool {
    if a.wrapping_add(b) < a {
        return true;
    }
    if a.wrapping_add(b).wrapping_add(c) < c {
        return true;
    }
    false
}

/// `PPC_getBits`
#[inline]
pub const fn ppc_get_bits(value: u32, index: u32, bit_count: u32) -> u32 {
    value.wrapping_shr(31_u32.wrapping_sub(index)) & 1_u32.wrapping_shl(bit_count).wrapping_sub(1)
}

// Cemu's table text, rounded to f32 the same way the C++ compiler does.
#[rustfmt::skip]
#[allow(clippy::excessive_precision, clippy::lossy_float_literal, clippy::unreadable_literal)]
pub static LD_SCALE: [f32; 64] = [
    1.000000, 0.500000, 0.250000, 0.125000, 0.062500, 0.031250, 0.015625,
    0.007813, 0.003906, 0.001953, 0.000977, 0.000488, 0.000244, 0.000122,
    0.000061, 0.000031, 0.000015, 0.000008, 0.000004, 0.000002, 0.000001,
    0.000000, 0.000000, 0.000000, 0.000000, 0.000000, 0.000000, 0.000000,
    0.000000, 0.000000, 0.000000, 0.000000, 4294967296.000000, 2147483648.000000,
    1073741824.000000, 536870912.000000, 268435456.000000, 134217728.000000, 67108864.000000,
    33554432.000000, 16777216.000000, 8388608.000000, 4194304.000000, 2097152.000000, 1048576.000000,
    524288.000000, 262144.000000, 131072.000000, 65536.000000, 32768.000000, 16384.000000,
    8192.000000, 4096.000000, 2048.000000, 1024.000000, 512.000000, 256.000000, 128.000000, 64.000000, 32.000000,
    16.000000, 8.000000, 4.000000, 2.000000,
];

// Cemu's table text, rounded to f32 the same way the C++ compiler does.
#[rustfmt::skip]
#[allow(clippy::excessive_precision, clippy::lossy_float_literal, clippy::unreadable_literal)]
pub static ST_SCALE: [f32; 64] = [
    1.000000, 2.000000, 4.000000, 8.000000,
    16.000000, 32.000000, 64.000000, 128.000000,
    256.000000, 512.000000, 1024.000000, 2048.000000,
    4096.000000, 8192.000000, 16384.000000, 32768.000000,
    65536.000000, 131072.000000, 262144.000000, 524288.000000,
    1048576.000000, 2097152.000000, 4194304.000000, 8388608.000000,
    16777216.000000, 33554432.000000, 67108864.000000, 134217728.000000,
    268435456.000000, 536870912.000000, 1073741824.000000, 2147483648.000000,
    0.000000, 0.000000, 0.000000, 0.000000,
    0.000000, 0.000000, 0.000000, 0.000000,
    0.000000, 0.000000, 0.000000, 0.000000,
    0.000001, 0.000002, 0.000004, 0.000008,
    0.000015, 0.000031, 0.000061, 0.000122,
    0.000244, 0.000488, 0.000977, 0.001953,
    0.003906, 0.007813, 0.015625, 0.031250,
    0.062500, 0.125000, 0.250000, 0.500000,
];

/// `dequantize`
pub fn dequantize(data: u32, r#type: i32, scale: u8) -> f32 {
    let s = LD_SCALE[usize::from(scale)];
    match r#type {
        // u8
        4 => f32::from(data as u8) * s,
        // u16
        5 => f32::from(data as u16) * s,
        // s8
        6 => f32::from(data as i8) * s,
        // "float" in Cemu's comment; it is s16
        7 => f32::from(data as i16) * s,
        // scale does not apply when loading floats
        _ => f32::from_bits(data),
    }
}

/// C++ `(uint32)float`: the x64 conversion (cvttss2si to 64 bit, low half) that MSVC emits.
#[inline]
fn f32_to_u32_msvc(f: f32) -> u32 {
    (f as i64) as u32
}

/// `quantize`
#[allow(clippy::manual_clamp)] // NaN passes through like in Cemu
pub fn quantize(mut data: f32, r#type: i32, scale: u8) -> u32 {
    let s = ST_SCALE[usize::from(scale)];
    match r#type {
        // u8
        4 => {
            data *= s;
            if data < 0.0 {
                data = 0.0;
            }
            if data > 255.0 {
                data = 255.0;
            }
            u32::from(f32_to_u32_msvc(data) as u8)
        }
        // u16
        5 => {
            data *= s;
            if data < 0.0 {
                data = 0.0;
            }
            if data > 65535.0 {
                data = 65535.0;
            }
            u32::from(f32_to_u32_msvc(data) as u16)
        }
        // s8
        6 => {
            data *= s;
            if data < -128.0 {
                data = -128.0;
            }
            if data > 127.0 {
                data = 127.0;
            }
            (f32_to_u32_msvc(data) as i32 as u8 as i8) as i32 as u32
        }
        // s16
        7 => {
            data *= s;
            if data < -32768.0 {
                data = -32768.0;
            }
            if data > 32767.0 {
                data = 32767.0;
            }
            (f32_to_u32_msvc(data) as i32 as u16 as i16) as i32 as u32
        }
        // scale does not apply when storing floats
        _ => data.to_bits(),
    }
}

/// `_uint32_fastSignExtend`
#[inline]
pub const fn uint32_fast_sign_extend(v: u32, bits: u32) -> u32 {
    let s = 31_u32.wrapping_sub(bits);
    (v as i32).wrapping_shl(s).wrapping_shr(s) as u32
}

/// `ConvertToDoubleNoFTZ` (<http://www.freescale.com/files/product/doc/MPCFPE32B.pdf>)
#[inline]
pub const fn convert_to_double_no_ftz(value: u32) -> u64 {
    let x = value as u64;
    let mut exp = x.wrapping_shr(23) & 0xff;
    let mut frac = x & 0x007fffff;

    if exp > 0 && exp < 255 {
        let y = (exp.wrapping_shr(7) == 0) as u64;
        let z = y.wrapping_shl(61) | y.wrapping_shl(60) | y.wrapping_shl(59);
        (x & 0xc0000000).wrapping_shl(32) | z | (x & 0x3fffffff).wrapping_shl(29)
    } else if exp == 0 && frac != 0 {
        // denormal
        exp = 1023 - 126;
        loop {
            frac = frac.wrapping_shl(1);
            exp = exp.wrapping_sub(1);
            if (frac & 0x00800000) != 0 {
                break;
            }
        }
        (x & 0x80000000).wrapping_shl(32)
            | exp.wrapping_shl(52)
            | (frac & 0x007fffff).wrapping_shl(29)
    } else {
        // QNaN, SNaN or Zero
        let y = exp.wrapping_shr(7);
        let z = y.wrapping_shl(61) | y.wrapping_shl(60) | y.wrapping_shl(59);
        (x & 0xc0000000).wrapping_shl(32) | z | (x & 0x3fffffff).wrapping_shl(29)
    }
}

/// `ConvertToSingleNoFTZ`
#[inline]
pub const fn convert_to_single_no_ftz(x: u64) -> u32 {
    let exp = (x.wrapping_shr(52) & 0x7ff) as u32;
    if exp > 896 || (x & !0x8000000000000000) == 0 {
        (x.wrapping_shr(32) & 0xc0000000) as u32 | (x.wrapping_shr(29) & 0x3fffffff) as u32
    } else if exp >= 874 {
        let mut t = 0x80000000_u32 | (x & 0x000FFFFFFFFFFFFF).wrapping_shr(21) as u32;
        t = t.wrapping_shr(905_u32.wrapping_sub(exp));
        t |= (x.wrapping_shr(32) & 0x80000000) as u32;
        t
    } else {
        (x.wrapping_shr(32) & 0xc0000000) as u32 | (x.wrapping_shr(29) & 0x3fffffff) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_double_conversion_matches_hardware_for_normals() {
        for v in [1.0_f32, -2.5, 3.0e-30, 1.0e30, 0.0, -0.0] {
            assert_eq!(convert_to_double_no_ftz(v.to_bits()), f64::from(v).to_bits());
            assert_eq!(convert_to_single_no_ftz(f64::from(v).to_bits()), v.to_bits());
        }
        // denormal single keeps its value as a double
        let d = f32::from_bits(1);
        assert_eq!(f64::from_bits(convert_to_double_no_ftz(1)), f64::from(d));
    }

    #[test]
    fn masks_and_quantize() {
        assert_eq!(ppc_mask(0, 31), 0xFFFF_FFFF);
        assert_eq!(ppc_mask(16, 23), 0x0000_FF00);
        assert_eq!(ppc_mask(28, 3), 0xF000_000F);
        assert_eq!(ppc_get_bits(0xFC00_0000, 5, 6), 0x3F);
        assert_eq!(quantize(300.0, 4, 0), 255);
        assert_eq!(quantize(-1.0, 6, 0), 0xFFFF_FFFF);
        assert_eq!(dequantize(0xFF, 6, 0), -1.0);
        assert_eq!(uint32_fast_sign_extend(0x8000, 15), 0xFFFF_8000);
    }
}
