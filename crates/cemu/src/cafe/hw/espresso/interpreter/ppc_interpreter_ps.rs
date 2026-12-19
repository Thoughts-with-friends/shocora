//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterPS.cpp`.
//!
//! Gekko paired single math. Every `(float)` result is stored back as a double.
use super::ppc_interpreter_fpu::{fcmpu_espresso, fp_compare, fres_espresso, frsqrte_espresso};
use super::ppc_interpreter_internal::round_to_25bit_accuracy;
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use crate::cafe::hw::espresso::ppc_state::{PPCInterpreter_t, flush_denormal_to_zero};

/// `frD`, `frA`, `frB`, `frC` of the A form, as Cemu extracts them in every PS op.
#[inline]
const fn regs(opcode: u32) -> (usize, usize, usize, usize) {
    (
        (opcode.wrapping_shr(21) & 0x1F) as usize,
        (opcode.wrapping_shr(16) & 0x1F) as usize,
        (opcode.wrapping_shr(11) & 0x1F) as usize,
        (opcode.wrapping_shr(6) & 0x1F) as usize,
    )
}

/// `(double)(float)v`
#[inline]
fn f(v: f64) -> f64 {
    f64::from(v as f32)
}

#[inline]
fn set_ps(h_cpu: &mut PPCInterpreter_t, frD: usize, s0: f64, s1: f64) {
    h_cpu.fpr[frD].set_fp0(s0);
    h_cpu.fpr[frD].set_fp1(s1);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PS_ADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps(h_cpu, frD, f(a.fp0() + b.fp0()), f(a.fp1() + b.fp1()));
}

pub fn PPCInterpreter_PS_SUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps(h_cpu, frD, f(a.fp0() - b.fp0()), f(a.fp1() - b.fp1()));
}

pub fn PPCInterpreter_PS_MUL(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, _, frC) = regs(opcode);
    let (a, c) = (h_cpu.fpr[frA], h_cpu.fpr[frC]);
    let s0 = flush_denormal_to_zero((a.fp0() * round_to_25bit_accuracy(c.fp0())) as f32);
    let s1 = flush_denormal_to_zero((a.fp1() * round_to_25bit_accuracy(c.fp1())) as f32);
    set_ps(h_cpu, frD, f64::from(s0), f64::from(s1));
}

pub fn PPCInterpreter_PS_DIV(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps(h_cpu, frD, f(a.fp0() / b.fp0()), f(a.fp1() / b.fp1()));
}

pub fn PPCInterpreter_PS_MADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    // the product is rounded to float before the add
    let s0 = (f(a.fp0() * round_to_25bit_accuracy(c.fp0())) + b.fp0()) as f32;
    let s1 = (f(a.fp1() * round_to_25bit_accuracy(c.fp1())) + b.fp1()) as f32;
    set_ps(
        h_cpu,
        frD,
        f64::from(flush_denormal_to_zero(s0)),
        f64::from(flush_denormal_to_zero(s1)),
    );
}

pub fn PPCInterpreter_PS_NMADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    let s0 = f(-(a.fp0() * round_to_25bit_accuracy(c.fp0()) + b.fp0()));
    let s1 = f(-(a.fp1() * round_to_25bit_accuracy(c.fp1()) + b.fp1()));
    set_ps(h_cpu, frD, s0, s1);
}

pub fn PPCInterpreter_PS_MSUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    let s0 = f(a.fp0() * round_to_25bit_accuracy(c.fp0()) - b.fp0());
    let s1 = f(a.fp1() * round_to_25bit_accuracy(c.fp1()) - b.fp1());
    set_ps(h_cpu, frD, s0, s1);
}

pub fn PPCInterpreter_PS_NMSUB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    let s0 = f(-(a.fp0() * round_to_25bit_accuracy(c.fp0()) - b.fp0()));
    let s1 = f(-(a.fp1() * round_to_25bit_accuracy(c.fp1()) - b.fp1()));
    set_ps(h_cpu, frD, s0, s1);
}

pub fn PPCInterpreter_PS_MADDS0(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    let c = round_to_25bit_accuracy(h_cpu.fpr[frC].fp0());
    set_ps(h_cpu, frD, f(a.fp0() * c + b.fp0()), f(a.fp1() * c + b.fp1()));
}

pub fn PPCInterpreter_PS_MADDS1(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    let c = round_to_25bit_accuracy(h_cpu.fpr[frC].fp1());
    set_ps(h_cpu, frD, f(a.fp0() * c + b.fp0()), f(a.fp1() * c + b.fp1()));
}

pub fn PPCInterpreter_PS_SEL(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    let zero = f64::from(-0.0_f32);
    let s0 = if a.fp0() >= zero { c.fp0int } else { b.fp0int };
    let s1 = if a.fp1() >= zero { c.fp1int } else { b.fp1int };
    h_cpu.fpr[frD].fp0int = s0;
    h_cpu.fpr[frD].fp1int = s1;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PS_SUM0(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    set_ps(h_cpu, frD, f(a.fp0() + b.fp1()), f(c.fp1()));
}

pub fn PPCInterpreter_PS_SUM1(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, frC) = regs(opcode);
    let (a, b, c) = (h_cpu.fpr[frA], h_cpu.fpr[frB], h_cpu.fpr[frC]);
    set_ps(h_cpu, frD, f(c.fp0()), f(a.fp0() + b.fp1()));
}

pub fn PPCInterpreter_PS_MULS0(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, _, frC) = regs(opcode);
    let a = h_cpu.fpr[frA];
    let c = round_to_25bit_accuracy(h_cpu.fpr[frC].fp0());
    set_ps(h_cpu, frD, f(a.fp0() * c), f(a.fp1() * c));
}

pub fn PPCInterpreter_PS_MULS1(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, _, frC) = regs(opcode);
    let a = h_cpu.fpr[frA];
    let c = round_to_25bit_accuracy(h_cpu.fpr[frC].fp1());
    set_ps(h_cpu, frD, f(a.fp0() * c), f(a.fp1() * c));
}

/// `fp0 = fp0; fp1 = fp1` through doubles. x64 SSE moves keep the bits, NaN payloads included.
#[inline]
fn set_ps_bits(h_cpu: &mut PPCInterpreter_t, frD: usize, s0: u64, s1: u64) {
    h_cpu.fpr[frD].fp0int = s0;
    h_cpu.fpr[frD].fp1int = s1;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PS_MR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    set_ps_bits(h_cpu, frD, b.fp0int, b.fp1int);
}

pub fn PPCInterpreter_PS_NEG(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    // `-double` flips the sign bit only (xorpd)
    let sign = 1_u64.wrapping_shl(63);
    set_ps_bits(h_cpu, frD, b.fp0int ^ sign, b.fp1int ^ sign);
}

pub fn PPCInterpreter_PS_ABS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    let sign = 1_u64.wrapping_shl(63);
    set_ps_bits(h_cpu, frD, b.fp0int & !sign, b.fp1int & !sign);
}

pub fn PPCInterpreter_PS_NABS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    let sign = 1_u64.wrapping_shl(63);
    set_ps_bits(h_cpu, frD, b.fp0int | sign, b.fp1int | sign);
}

pub fn PPCInterpreter_PS_RSQRTE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    set_ps(h_cpu, frD, f(frsqrte_espresso(b.fp0())), f(frsqrte_espresso(b.fp1())));
}

pub fn PPCInterpreter_PS_MERGE00(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps_bits(h_cpu, frD, a.fp0int, b.fp0int);
}

pub fn PPCInterpreter_PS_MERGE01(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps_bits(h_cpu, frD, a.fp0int, b.fp1int);
}

pub fn PPCInterpreter_PS_MERGE10(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps_bits(h_cpu, frD, a.fp1int, b.fp0int);
}

pub fn PPCInterpreter_PS_MERGE11(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, frA, frB, _) = regs(opcode);
    let (a, b) = (h_cpu.fpr[frA], h_cpu.fpr[frB]);
    set_ps_bits(h_cpu, frD, a.fp1int, b.fp1int);
}

pub fn PPCInterpreter_PS_RES(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, _, frB, _) = regs(opcode);
    let b = h_cpu.fpr[frB];
    set_ps(h_cpu, frD, f(fres_espresso(b.fp0())), f(fres_espresso(b.fp1())));
}

// PS compare

pub fn PPCInterpreter_PS_CMPO0(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let frB = (opcode.wrapping_shr(11) & 0x1F) as usize;
    let frA = (opcode.wrapping_shr(16) & 0x1F) as usize;
    let crfD = opcode.wrapping_shr(23) & 0x7;
    let (a, b) = (h_cpu.fpr[frA].fp0(), h_cpu.fpr[frB].fp0());
    let c = fp_compare(h_cpu, crfD.wrapping_mul(4), a, b);
    h_cpu.fpscr = (h_cpu.fpscr & 0xffff0fff) | c.wrapping_shl(12);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PS_CMPU0(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let frB = (opcode.wrapping_shr(11) & 0x1F) as usize;
    let frA = (opcode.wrapping_shr(16) & 0x1F) as usize;
    // already the CR bit index (crf * 4)
    let crfD = (opcode.wrapping_shr(21) & 0x7_u32.wrapping_shl(2)) as i32;
    let (a, b) = (h_cpu.fpr[frA].fp0(), h_cpu.fpr[frB].fp0());
    fcmpu_espresso(h_cpu, crfD, a, b);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PS_CMPU1(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let frB = (opcode.wrapping_shr(11) & 0x1F) as usize;
    let frA = (opcode.wrapping_shr(16) & 0x1F) as usize;
    let crfD = (opcode.wrapping_shr(21) & 0x7_u32.wrapping_shl(2)) as i32;
    let (a, b) = (h_cpu.fpr[frA].fp1(), h_cpu.fpr[frB].fp1());
    fcmpu_espresso(h_cpu, crfD, a, b);
    ppc_interpreter_next_instruction(h_cpu);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ps(c: &mut PPCInterpreter_t, r: usize, p0: f64, p1: f64) {
        c.fpr[r].set_fp0(p0);
        c.fpr[r].set_fp1(p1);
    }

    #[test]
    fn add_sum_merge() {
        let mut c = PPCInterpreter_t::default();
        ps(&mut c, 1, 1.5, 2.0);
        ps(&mut c, 2, 0.25, -4.0);
        // ps_add f3, f1, f2
        PPCInterpreter_PS_ADD(&mut c, 0x1061_102A);
        assert_eq!((c.fpr[3].fp0(), c.fpr[3].fp1()), (1.75, -2.0));
        // ps_sum0 f3, f1, f4(c), f2: fp0 = a.fp0 + b.fp1, fp1 = c.fp1
        ps(&mut c, 4, 9.0, 7.0);
        PPCInterpreter_PS_SUM0(&mut c, 0x1061_1114);
        assert_eq!((c.fpr[3].fp0(), c.fpr[3].fp1()), (-2.5, 7.0));
        // ps_merge10 f3, f1, f2
        PPCInterpreter_PS_MERGE10(&mut c, 0x1061_1460);
        assert_eq!((c.fpr[3].fp0(), c.fpr[3].fp1()), (2.0, 0.25));
    }

    #[test]
    fn results_round_to_float() {
        let mut c = PPCInterpreter_t::default();
        ps(&mut c, 1, 1.0, 1.0);
        ps(&mut c, 2, 3.0, 3.0);
        // ps_div f3, f1, f2
        PPCInterpreter_PS_DIV(&mut c, 0x1061_1024);
        assert_eq!(c.fpr[3].fp0(), f64::from(1.0_f32 / 3.0));
    }

    #[test]
    fn cmpu1_uses_ps1() {
        let mut c = PPCInterpreter_t::default();
        ps(&mut c, 1, 0.0, 5.0);
        ps(&mut c, 2, 0.0, 1.0);
        // ps_cmpu1 cr1, f1, f2
        PPCInterpreter_PS_CMPU1(&mut c, 0x1081_1080);
        assert_eq!(&c.cr[4..8], &[0, 1, 0, 0]);
    }
}
