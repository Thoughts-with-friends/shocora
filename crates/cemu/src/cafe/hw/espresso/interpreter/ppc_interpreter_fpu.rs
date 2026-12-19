//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterFPU.cpp`.
//!
//! Note on Cemu's `FPR_t`: `fpr[d].fpr = x` writes only ps0, `fpr[d] = fpr[s]` copies both.
use super::ppc_interpreter_internal::*;
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cemu::logging::cemu_logging::LogType;
use std::sync::atomic::{AtomicBool, Ordering};

/// exponent bits
const IEEE_DOUBLE_E_BITS: u32 = 11;
/// mantissa bits
const IEEE_DOUBLE_M_BITS: u32 = 52;
/// index bits (the highest bit is the LSB of the exponent)
const ESPRESSO_FRSQRTE_I_BITS: u32 = 5;

/// `espresso_frsqrte_entry_t` / `espresso_fres_entry_t`: (offset, step)
type LookupEntry = (u32, u32);

#[rustfmt::skip]
static FRSQRTE_LOOKUP_TABLE: [LookupEntry; 32] = [
    (0x1a7e800, 0x568), (0x17cb800, 0x4f3), (0x1552800, 0x48d), (0x130c000, 0x435),
    (0x10f2000, 0x3e7), (0xeff000, 0x3a2), (0xd2e000, 0x365), (0xb7c000, 0x32e),
    (0x9e5000, 0x2fc), (0x867000, 0x2d0), (0x6ff000, 0x2a8), (0x5ab800, 0x283),
    (0x46a000, 0x261), (0x339800, 0x243), (0x218800, 0x226), (0x105800, 0x20b),
    (0x3ffa000, 0x7a4), (0x3c29000, 0x700), (0x38aa000, 0x670), (0x3572000, 0x5f2),
    (0x3279000, 0x584), (0x2fb7000, 0x524), (0x2d26000, 0x4cc), (0x2ac0000, 0x47e),
    (0x2881000, 0x43a), (0x2665000, 0x3fa), (0x2468000, 0x3c2), (0x2287000, 0x38e),
    (0x20c1000, 0x35e), (0x1f12000, 0x332), (0x1d79000, 0x30a), (0x1bf4000, 0x2e6),
];

/// `(1 << bits) - 1` as u64
#[inline]
const fn mask64(bits: u32) -> u64 {
    1_u64.wrapping_shl(bits).wrapping_sub(1)
}

/// `frsqrte_espresso`
pub fn frsqrte_espresso(input: f64) -> f64 {
    let mut x = input.to_bits();

    // 0.0 and -0.0
    if x.wrapping_shl(1) == 0 {
        // result is inf or -inf
        x &= !0x7FFFFFFFFFFFFFFF;
        x |= 0x7FF0000000000000;
        return f64::from_bits(x);
    }
    // get exponent
    let mut e = (x.wrapping_shr(IEEE_DOUBLE_M_BITS) & mask64(IEEE_DOUBLE_E_BITS)) as u32;
    // NaN or INF
    if e == 0x7FF {
        if (x & mask64(IEEE_DOUBLE_M_BITS)) == 0 {
            // negative INF returns +NaN
            if (x as i64) < 0 {
                return f64::from_bits(0x7FF8000000000000);
            }
            // positive INF returns +0.0
            return 0.0;
        }
        // result is NaN with same sign and same mantissa (todo: verify)
        return f64::from_bits(x);
    }
    // negative number (other than -0.0)
    if (x as i64) < 0 {
        // result is positive NaN
        return f64::from_bits(0x7FF8000000000000);
    }
    // todo: handle denormals

    // get index (lsb of exponent, remaining bits of mantissa)
    let idx = (x.wrapping_shr(IEEE_DOUBLE_M_BITS - ESPRESSO_FRSQRTE_I_BITS + 1)
        & mask64(ESPRESSO_FRSQRTE_I_BITS)) as usize;
    // get step multiplier
    let step_mul =
        (x.wrapping_shr(IEEE_DOUBLE_M_BITS - ESPRESSO_FRSQRTE_I_BITS + 1 - 11) & mask64(11)) as u32;

    let (offset, step) = FRSQRTE_LOOKUP_TABLE[idx];
    let sum = offset.wrapping_sub(step.wrapping_mul(step_mul)) as i32;

    e = 1023_u32.wrapping_sub(e.wrapping_sub(1021).wrapping_shr(1));
    x &= !mask64(IEEE_DOUBLE_E_BITS).wrapping_shl(IEEE_DOUBLE_M_BITS);
    x |= u64::from(e).wrapping_shl(IEEE_DOUBLE_M_BITS);

    x &= !mask64(IEEE_DOUBLE_M_BITS);
    // `(unsigned long long)sum` sign-extends the sint32
    x = x.wrapping_add((i64::from(sum) as u64).wrapping_shl(26));

    f64::from_bits(x)
}

/// index bits
const ESPRESSO_FRES_I_BITS: u32 = 5;

/// table calculated by fres_gen_table()
#[rustfmt::skip]
static FRES_LOOKUP_TABLE: [LookupEntry; 32] = [
    (0x7ff800, 0x3e1), (0x783800, 0x3a7), (0x70ea00, 0x371), (0x6a0800, 0x340),
    (0x638800, 0x313), (0x5d6200, 0x2ea), (0x579000, 0x2c4), (0x520800, 0x2a0),
    (0x4cc800, 0x27f), (0x47ca00, 0x261), (0x430800, 0x245), (0x3e8000, 0x22a),
    (0x3a2c00, 0x212), (0x360800, 0x1fb), (0x321400, 0x1e5), (0x2e4a00, 0x1d1),
    (0x2aa800, 0x1be), (0x272c00, 0x1ac), (0x23d600, 0x19b), (0x209e00, 0x18b),
    (0x1d8800, 0x17c), (0x1a9000, 0x16e), (0x17ae00, 0x15b), (0x14f800, 0x15b),
    (0x124400, 0x143), (0xfbe00, 0x143), (0xd3800, 0x12d), (0xade00, 0x12d),
    (0x88400, 0x11a), (0x65000, 0x11a), (0x41c00, 0x108), (0x20c00, 0x106),
];

/// `fres_espresso`
pub fn fres_espresso(input: f64) -> f64 {
    // based on testing we know that fres uses only the first 15 bits of the mantissa
    // seee eeee eeee mmmm mmmm mmmm mmmx xxxx ....   (s = sign, e = exponent, m = mantissa, x = not used)
    // the mantissa bits are interpreted as following:
    // 0000 0000 0000 iiii ifff ffff fff0 ...         (i = table look up index , f = step multiplier)
    let mut x = input.to_bits();

    // get index
    let idx = (x.wrapping_shr(IEEE_DOUBLE_M_BITS - ESPRESSO_FRES_I_BITS)
        & mask64(ESPRESSO_FRES_I_BITS)) as usize;
    // get step multiplier
    let step_mul =
        (x.wrapping_shr(IEEE_DOUBLE_M_BITS - ESPRESSO_FRES_I_BITS - 10) & mask64(10)) as u32;

    let (offset, step) = FRES_LOOKUP_TABLE[idx];
    let sum = offset.wrapping_sub(step.wrapping_mul(step_mul).wrapping_add(1).wrapping_div(2));

    // get exponent
    let mut e = (x.wrapping_shr(IEEE_DOUBLE_M_BITS) & mask64(IEEE_DOUBLE_E_BITS)) as u32;
    if e == 0 {
        // todo?
        x |= 0x7FF0000000000000;
        return f64::from_bits(x);
    } else if e == 0x7ff {
        // NaN or INF
        if (x & mask64(IEEE_DOUBLE_M_BITS)) == 0 {
            // negative INF returns -0.0
            if (x as i64) < 0 {
                return f64::from_bits(0x8000000000000000);
            }
            // positive INF returns +0.0
            return 0.0;
        }
        // result is NaN with same sign and same mantissa (todo: verify)
        return f64::from_bits(x);
    }
    // todo - needs more testing (especially NaN and INF values)

    e = 2045_u32.wrapping_sub(e);
    x &= !mask64(IEEE_DOUBLE_E_BITS).wrapping_shl(IEEE_DOUBLE_M_BITS);
    x |= u64::from(e).wrapping_shl(IEEE_DOUBLE_M_BITS);

    x &= !mask64(IEEE_DOUBLE_M_BITS);
    x = x.wrapping_add(u64::from(sum).wrapping_shl(29));

    f64::from_bits(x)
}

/// Sets CR field bits at `base` and returns the FPCC nibble `c` of an FP compare.
pub(super) fn fp_compare(h_cpu: &mut PPCInterpreter_t, base: u32, a: f64, b: f64) -> u32 {
    for i in 0..4_u32 {
        ppc_set_cr_bit(h_cpu, base.wrapping_add(i), 0);
    }
    let (c, bit) = if is_nan(a.to_bits()) || is_nan(b.to_bits()) {
        (1, CR_BIT_SO)
    } else if a < b {
        (8, CR_BIT_LT)
    } else if a > b {
        (4, CR_BIT_GT)
    } else {
        (2, CR_BIT_EQ)
    };
    ppc_set_cr_bit(h_cpu, base.wrapping_add(bit), 1);
    c
}

/// `fcmpu_espresso`
pub fn fcmpu_espresso(h_cpu: &mut PPCInterpreter_t, crfD: i32, a: f64, b: f64) {
    let c = fp_compare(h_cpu, crfD as u32, a, b);
    if is_snan(a.to_bits()) || is_snan(b.to_bits()) {
        h_cpu.fpscr |= FPSCR_VXSNAN;
    }
    h_cpu.fpscr = (h_cpu.fpscr & 0xffff0fff) | c.wrapping_shl(12);
}

pub fn PPCInterpreter_FMR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _rA, frB) = ppc_opc_templ_x(opcode);
    h_cpu.fpr[frD].fp0int = h_cpu.fpr[frB].fp0int;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FSEL(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = ppc_opc_templ_a(opcode);
    if h_cpu.fpr[frA].fp0() >= f64::from(-0.0_f32) {
        h_cpu.fpr[frD] = h_cpu.fpr[frC];
    } else {
        h_cpu.fpr[frD] = h_cpu.fpr[frB];
    }
    ppc_interpreter_next_instruction(h_cpu);
}

/// C++ `(sint32)double` on x64: `cvttsd2si`, which gives `0x80000000` for NaN and out of range.
#[inline]
fn cvttsd2si(v: f64) -> i32 {
    use core::arch::x86_64::{_mm_cvttsd_si32, _mm_set_sd};
    unsafe { _mm_cvttsd_si32(_mm_set_sd(v)) }
}

/// The result store shared by `FCTIWZ` and `FCTIW`.
#[inline]
fn store_fcti(h_cpu: &mut PPCInterpreter_t, frD: usize, v: u64, b: f64) {
    h_cpu.fpr[frD].fp0int = 0xFFF8000000000000 | v;
    if v == 0 && b.to_bits().wrapping_shr(63) != 0 {
        h_cpu.fpr[frD].fp0int |= 0x100000000;
    }
}

pub fn PPCInterpreter_FCTIWZ(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    let b = h_cpu.fpr[frB].fpr();
    let v: u64 = if b > f64::from(0x7FFFFFFF_u32) {
        0x7FFFFFFF
    } else if b < -f64::from(0x80000000_u32) {
        0x80000000
    } else {
        u64::from(cvttsd2si(b) as u32)
    };
    store_fcti(h_cpu, frD, v, b);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FCTIW(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    let b = h_cpu.fpr[frB].fpr();
    let v: u64 = if b > f64::from(0x7FFFFFFF_u32) {
        0x7FFFFFFF
    } else if b < -f64::from(0x80000000_u32) {
        0x80000000
    } else {
        // todo: Support for other rounding modes than NEAR
        let t = b + 0.5;
        let mut i = cvttsd2si(t);
        if t - f64::from(i) < 0.0 || (t - f64::from(i) == 0.0 && b > 0.0) {
            i = i.wrapping_sub(1);
        }
        // `(uint64)i` of a sint32 sign-extends
        i64::from(i) as u64
    };
    store_fcti(h_cpu, frD, v, b);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FNEG(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    h_cpu.fpr[frD].fp0int = h_cpu.fpr[frB].fp0int ^ 1_u64.wrapping_shl(63);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FRSP(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    // PPC_PSE is fixed to 1
    let v = f64::from(h_cpu.fpr[frB].fpr() as f32);
    h_cpu.fpr[frD].set_fp0(v);
    h_cpu.fpr[frD].fp1int = h_cpu.fpr[frD].fp0int;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FRSQRTE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB, _frC) = ppc_opc_templ_a(opcode);
    let v = frsqrte_espresso(h_cpu.fpr[frB].fpr());
    h_cpu.fpr[frD].set_fp0(v);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FRES(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB, _frC) = ppc_opc_templ_a(opcode);
    let v = fres_espresso(h_cpu.fpr[frB].fpr());
    h_cpu.fpr[frD].set_fp0(v);
    // PPC_PSE is fixed to 1
    h_cpu.fpr[frD].fp1int = h_cpu.fpr[frD].fp0int;
    ppc_interpreter_next_instruction(h_cpu);
}

// Floating point ALU

pub fn PPCInterpreter_FABS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    h_cpu.fpr[frD].fp0int = h_cpu.fpr[frB].fp0int & !0x8000000000000000;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FNABS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _frA, frB) = ppc_opc_templ_x(opcode);
    h_cpu.fpr[frD].fp0int = h_cpu.fpr[frB].fp0int | 0x8000000000000000;
    ppc_interpreter_next_instruction(h_cpu);
}

/// The A-form double ops: `fpr[frD].fpr = f(a, b, c)`.
#[inline]
fn fp_a(h_cpu: &mut PPCInterpreter_t, opcode: u32, f: fn(f64, f64, f64) -> f64) {
    let (frD, frA, frB, frC) = ppc_opc_templ_a(opcode);
    let v = f(h_cpu.fpr[frA].fpr(), h_cpu.fpr[frB].fpr(), h_cpu.fpr[frC].fpr());
    h_cpu.fpr[frD].set_fp0(v);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, _| a + b);
}

pub fn PPCInterpreter_FDIV(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, _| a / b);
}

pub fn PPCInterpreter_FSUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, _| a - b);
}

pub fn PPCInterpreter_FMUL(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, _, c| a * c);
}

pub fn PPCInterpreter_FMADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, c| a * c + b);
}

pub fn PPCInterpreter_FNMADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, c| -(a * c + b));
}

pub fn PPCInterpreter_FMSUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, c| a * c - b);
}

pub fn PPCInterpreter_FNMSUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a(h_cpu, opcode, |a, b, c| -(a * c - b));
}

// Move

pub fn PPCInterpreter_MFFS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _rA, _rB) = ppc_opc_templ_x(opcode);
    h_cpu.fpr[frD].fp0int = u64::from(h_cpu.fpscr);
    ppc_interpreter_next_instruction(h_cpu);
}

/// `logFPSCRWriteOnce`
static LOG_FPSCR_WRITE_ONCE: AtomicBool = AtomicBool::new(false);

pub fn PPCInterpreter_MTFSF(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frB, fm) = ppc_opc_templ_xfl(opcode);
    let mut FM = 0_u32;
    for bit in 0..8_u32 {
        if (fm & 1_u32.wrapping_shl(bit)) != 0 {
            FM |= 0xF_u32.wrapping_shl(bit.wrapping_mul(4));
        }
    }
    // `guint & FM` truncates to the low 32 bits when assigned to fpscr
    h_cpu.fpscr = ((h_cpu.fpr[frB].fp0int & u64::from(FM)) as u32) | (h_cpu.fpscr & !FM);

    if !LOG_FPSCR_WRITE_ONCE.swap(true, Ordering::Relaxed) {
        cemu_log!(LogType::Force, "Unsupported write to FPSCR");
    }
    ppc_interpreter_next_instruction(h_cpu);
}

// single precision

/// The A-form single ops: `fpr[frD].fp0 = (float)f(a, b, c)`, `fp1 = fp0` (PPC_PSE is 1).
#[inline]
fn fp_a_single(h_cpu: &mut PPCInterpreter_t, opcode: u32, f: fn(f64, f64, f64) -> f64) {
    let (frD, frA, frB, frC) = ppc_opc_templ_a(opcode);
    let v = f64::from(f(h_cpu.fpr[frA].fp0(), h_cpu.fpr[frB].fp0(), h_cpu.fpr[frC].fp0()) as f32);
    h_cpu.fpr[frD].set_fp0(v);
    h_cpu.fpr[frD].fp1int = h_cpu.fpr[frD].fp0int;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FADDS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // todo: check for RC
    fp_a_single(h_cpu, opcode, |a, b, _| a + b);
}

pub fn PPCInterpreter_FSUBS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, _| a - b);
}

pub fn PPCInterpreter_FDIVS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, _| a / b);
}

pub fn PPCInterpreter_FMULS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, _, c| a * round_to_25bit_accuracy(c));
}

pub fn PPCInterpreter_FMADDS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, c| a * round_to_25bit_accuracy(c) + b);
}

pub fn PPCInterpreter_FNMADDS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, c| -(a * round_to_25bit_accuracy(c) + b));
}

pub fn PPCInterpreter_FMSUBS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, c| a * round_to_25bit_accuracy(c) - b);
}

pub fn PPCInterpreter_FNMSUBS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    fp_a_single(h_cpu, opcode, |a, b, c| -(a * round_to_25bit_accuracy(c) - b));
}

// Compare

pub fn PPCInterpreter_FCMPO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (crfD, frA, frB) = ppc_opc_templ_x(opcode);
    let base = (crfD as u32).wrapping_shr(2).wrapping_mul(4);
    let (a, b) = (h_cpu.fpr[frA].fpr(), h_cpu.fpr[frB].fpr());
    let c = fp_compare(h_cpu, base, a, b);

    h_cpu.fpscr = (h_cpu.fpscr & 0xffff0fff) | c.wrapping_shl(12);

    let (ga, gb) = (h_cpu.fpr[frA].fp0int, h_cpu.fpr[frB].fp0int);
    if is_snan(ga) || is_snan(gb) {
        h_cpu.fpscr |= FPSCR_VXSNAN;
    } else if (h_cpu.fpscr & FPSCR_VE) == 0 || is_qnan(ga) || is_qnan(gb) {
        h_cpu.fpscr |= FPSCR_VXVC;
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_FCMPU(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (crfD, frA, frB) = ppc_opc_templ_x(opcode);
    debug_assert!(crfD.is_multiple_of(4));
    let (a, b) = (h_cpu.fpr[frA].fp0(), h_cpu.fpr[frB].fp0());
    fcmpu_espresso(h_cpu, crfD as i32, a, b);
    ppc_interpreter_next_instruction(h_cpu);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_are_close() {
        for v in [1.0_f64, 2.0, 0.3, 123.456, 1.0e-10] {
            let r = fres_espresso(v);
            assert!((r * v - 1.0).abs() < 1.0 / 2048.0, "fres({v}) = {r}");
            let s = frsqrte_espresso(v);
            assert!((s * s * v - 1.0).abs() < 1.0 / 1024.0, "frsqrte({v}) = {s}");
        }
        assert_eq!(frsqrte_espresso(0.0), f64::INFINITY);
        assert!(frsqrte_espresso(-1.0).is_nan());
        assert_eq!(fres_espresso(f64::NEG_INFINITY).to_bits(), 0x8000_0000_0000_0000);
    }

    #[test]
    fn fctiwz_nan_and_negative_zero() {
        let mut c = PPCInterpreter_t::default();
        c.fpr[1].set_fp0(f64::NAN);
        // fctiwz f2, f1
        PPCInterpreter_FCTIWZ(&mut c, 0xFC40_081E);
        assert_eq!(c.fpr[2].fp0int, 0xFFF8_0000_8000_0000);
        c.fpr[1].set_fp0(-0.25);
        PPCInterpreter_FCTIWZ(&mut c, 0xFC40_081E);
        assert_eq!(c.fpr[2].fp0int, 0xFFF8_0001_0000_0000);
        c.fpr[1].set_fp0(-2.5);
        // fctiw f2, f1: round to nearest even -> -2
        PPCInterpreter_FCTIW(&mut c, 0xFC40_081C);
        assert_eq!(c.fpr[2].fp0int as u32 as i32, -2);
    }

    #[test]
    fn fcmpu_sets_fpcc() {
        let mut c = PPCInterpreter_t::default();
        c.fpr[1].set_fp0(1.0);
        c.fpr[2].set_fp0(2.0);
        // fcmpu cr0, f1, f2
        PPCInterpreter_FCMPU(&mut c, 0xFC01_1000);
        assert_eq!(&c.cr[0..4], &[1, 0, 0, 0]);
        assert_eq!(c.fpscr & 0xF000, 0x8000);
    }
}
