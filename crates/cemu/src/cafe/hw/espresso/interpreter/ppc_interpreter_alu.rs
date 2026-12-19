//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterALU.hpp`.
//!
//! In Cemu these are static members of `PPCInterpreterContainer<ppcItpCtrl>`; none of them
//! uses `ppcItpCtrl`, so here they are plain functions.
use super::ppc_interpreter_helper::{ppc_carry_3, ppc_mask, ppc_word_rotl};
use super::ppc_interpreter_internal::*;
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;

/// `PPCInterpreter_setXerOV`
#[inline]
pub fn ppc_interpreter_set_xer_ov(h_cpu: &mut PPCInterpreter_t, has_overflow: bool) {
    if has_overflow {
        h_cpu.xer_so = 1;
        h_cpu.xer_ov = 1;
    } else {
        h_cpu.xer_ov = 0;
    }
}

/// `checkAdditionOverflow`
///
/// ```text
/// x y r result (has overflow)
/// 0 0 0 0
/// 1 0 0 0
/// 0 1 0 0
/// 1 1 0 1
/// 0 0 1 1
/// 1 0 1 0
/// 0 1 1 0
/// 1 1 1 0
/// ```
#[inline]
pub const fn check_addition_overflow(x: u32, y: u32, r: u32) -> bool {
    ((x ^ r) & (y ^ r)).wrapping_shr(31) != 0
}

/// The `if (opHasRC()) ppc_update_cr0(hCPU, hCPU->gpr[rD]);` tail.
#[inline]
fn update_cr0_if_rc(h_cpu: &mut PPCInterpreter_t, opcode: u32, r: u32) {
    if op_has_rc(opcode) {
        ppc_update_cr0(h_cpu, r);
    }
}

pub fn PPCInterpreter_ADD(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rD] = (h_cpu.gpr[rA] as i32).wrapping_add(h_cpu.gpr[rB] as i32) as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // Don't Starve Giant Edition uses this instruction + BSO
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let result = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    let ov = check_addition_overflow(h_cpu.gpr[rA], h_cpu.gpr[rB], result);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.gpr[rD] = result;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    h_cpu.gpr[rD] = a.wrapping_add(h_cpu.gpr[rB]);
    h_cpu.xer_ca = u8::from(h_cpu.gpr[rD] < a);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDCO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    h_cpu.gpr[rD] = a.wrapping_add(b);
    h_cpu.xer_ca = u8::from(h_cpu.gpr[rD] < a);
    // set SO/OV
    let ov = check_addition_overflow(a, b, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(b).wrapping_add(ca);
    // update xer
    h_cpu.xer_ca = u8::from(ppc_carry_3(a, b, ca));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // used by DS Virtual Console (Super Mario 64 DS)
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(b).wrapping_add(ca);
    // update xer carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(a, b, ca));
    let ov = check_addition_overflow(a, b, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] =
        (if rA != 0 { h_cpu.gpr[rA] as i32 } else { 0 }).wrapping_add(imm as i32) as u32;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDIC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let a = h_cpu.gpr[rA];
    h_cpu.gpr[rD] = a.wrapping_add(imm);
    // update XER
    h_cpu.xer_ca = u8::from(h_cpu.gpr[rD] < a);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDIC_(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let a = h_cpu.gpr[rA];
    h_cpu.gpr[rD] = a.wrapping_add(imm);
    // update XER
    h_cpu.xer_ca = u8::from(h_cpu.gpr[rD] < a);
    ppc_update_cr0(h_cpu, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDIS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_shift16(opcode);
    h_cpu.gpr[rD] = (if rA != 0 { h_cpu.gpr[rA] } else { 0 }).wrapping_add(imm);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDZE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(ca);
    h_cpu.xer_ca = u8::from(a == 0xffffffff && ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDZEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(ca);
    let ov = check_addition_overflow(a, 0, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.xer_ca = u8::from(a == 0xffffffff && ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDME(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(ca).wrapping_add(0xffffffff);
    h_cpu.xer_ca = u8::from(a != 0 || ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ADDMEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = a.wrapping_add(ca).wrapping_add(0xffffffff);
    let ov = check_addition_overflow(a, 0xffffffff, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.xer_ca = u8::from(a != 0 || ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBF(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rD] = (!h_cpu.gpr[rA]).wrapping_add(h_cpu.gpr[rB]).wrapping_add(1);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // Seen in Don't Starve Giant Edition and Teslagrad
    // also used by DS Virtual Console (Super Mario 64 DS)
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let result = (!h_cpu.gpr[rA]).wrapping_add(h_cpu.gpr[rB]).wrapping_add(1);
    let ov = check_addition_overflow(!h_cpu.gpr[rA], h_cpu.gpr[rB], result);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.gpr[rD] = result;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    h_cpu.gpr[rD] = (!a).wrapping_add(b).wrapping_add(1);
    // update xer
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, b, 1));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFCO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // used by DS Virtual Console (Super Mario 64 DS)
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    h_cpu.gpr[rD] = (!a).wrapping_add(b).wrapping_add(1);
    // update carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, b, 1));
    // update xer SO/OV
    let ov = check_addition_overflow(!a, b, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFIC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let a = h_cpu.gpr[rA];
    h_cpu.gpr[rD] = (!a).wrapping_add(imm).wrapping_add(1);
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, imm, 1));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = (!a).wrapping_add(b).wrapping_add(ca);
    // update xer carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, b, ca));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    let ca = u32::from(h_cpu.xer_ca);
    let result = (!a).wrapping_add(b).wrapping_add(ca);
    h_cpu.gpr[rD] = result;
    // update xer carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, b, ca));
    ppc_interpreter_set_xer_ov(h_cpu, check_addition_overflow(!a, b, result));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFZE(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = (!a).wrapping_add(ca);
    h_cpu.xer_ca = u8::from(a == 0 && ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFZEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = (!a).wrapping_add(ca);
    let ov = check_addition_overflow(!a, 0, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.xer_ca = u8::from(a == 0 && ca != 0);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFME(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = (!a).wrapping_add(0xFFFFFFFF).wrapping_add(ca);
    // update xer carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, 0xFFFFFFFF, ca));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SUBFMEO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let ca = u32::from(h_cpu.xer_ca);
    h_cpu.gpr[rD] = (!a).wrapping_add(0xFFFFFFFF).wrapping_add(ca);
    let ov = check_addition_overflow(!a, 0xFFFFFFFF, h_cpu.gpr[rD]);
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    // update xer carry
    h_cpu.xer_ca = u8::from(ppc_carry_3(!a, 0xFFFFFFFF, ca));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MULHW_(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = i64::from(h_cpu.gpr[rA] as i32);
    let b = i64::from(h_cpu.gpr[rB] as i32);
    let c = a.wrapping_mul(b);
    h_cpu.gpr[rD] = (c as u64).wrapping_shr(32) as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MULHWU_(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = u64::from(h_cpu.gpr[rA]);
    let b = u64::from(h_cpu.gpr[rB]);
    let c = a.wrapping_mul(b);
    h_cpu.gpr[rD] = c.wrapping_shr(32) as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MULLW(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    // (sint64) of a uint32 zero-extends
    let result = i64::from(h_cpu.gpr[rA]).wrapping_mul(i64::from(h_cpu.gpr[rB]));
    h_cpu.gpr[rD] = result as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MULLWO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // Don't Starve Giant Edition uses this instruction + BSO
    // also used by FullBlast when a save file exists + it uses mfxer to access overflow result
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let result = i64::from(h_cpu.gpr[rA] as i32).wrapping_mul(i64::from(h_cpu.gpr[rB] as i32));
    h_cpu.gpr[rD] = result as u32;
    ppc_interpreter_set_xer_ov(h_cpu, !(-0x80000000_i64..=0x7FFFFFFF_i64).contains(&result));
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MULLI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] = h_cpu.gpr[rA].wrapping_mul(imm);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DIVW(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA] as i32;
    let b = h_cpu.gpr[rB] as i32;
    h_cpu.gpr[rD] = if b == 0 {
        if a < 0 { 0xFFFFFFFF } else { 0 }
    } else if a as u32 == 0x80000000 && b as u32 == 0xFFFFFFFF {
        0xFFFFFFFF
    } else {
        a.checked_div(b).unwrap_or(0) as u32
    };
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DIVWO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA] as i32;
    let b = h_cpu.gpr[rB] as i32;
    if b == 0 {
        ppc_interpreter_set_xer_ov(h_cpu, true);
        h_cpu.gpr[rD] = if a < 0 { 0xFFFFFFFF } else { 0 };
    } else if a as u32 == 0x80000000 && b as u32 == 0xFFFFFFFF {
        ppc_interpreter_set_xer_ov(h_cpu, true);
        h_cpu.gpr[rD] = 0xFFFFFFFF;
    } else {
        h_cpu.gpr[rD] = a.checked_div(b).unwrap_or(0) as u32;
        ppc_interpreter_set_xer_ov(h_cpu, false);
    }
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DIVWU(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    h_cpu.gpr[rD] = if b == 0 || (a == 0x80000000 && b == 0xFFFFFFFF) {
        0
    } else {
        a.checked_div(b).unwrap_or(0)
    };
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DIVWUO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let a = h_cpu.gpr[rA];
    let b = h_cpu.gpr[rB];
    if b == 0 {
        ppc_interpreter_set_xer_ov(h_cpu, true);
        h_cpu.gpr[rD] = 0;
    } else if a == 0x80000000 && b == 0xFFFFFFFF {
        ppc_interpreter_set_xer_ov(h_cpu, false);
        h_cpu.gpr[rD] = 0;
    } else {
        h_cpu.gpr[rD] = a.checked_div(b).unwrap_or(0);
        ppc_interpreter_set_xer_ov(h_cpu, false);
    }
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

/// The CR logic instructions: `crD = f(crA, crB)`.
#[inline]
fn cr_logic(h_cpu: &mut PPCInterpreter_t, opcode: u32, f: fn(u8, u8) -> u8) {
    let (crD, crA, crB) = ppc_opc_templ_x_cr(opcode);
    let v = f(ppc_get_cr_bit(h_cpu, crA as u32), ppc_get_cr_bit(h_cpu, crB as u32));
    ppc_set_cr_bit(h_cpu, crD as u32, v);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_CREQV(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a ^ b ^ 1);
}

pub fn PPCInterpreter_CRAND(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a & b);
}

pub fn PPCInterpreter_CRANDC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a & (b ^ 1));
}

pub fn PPCInterpreter_CRNAND(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| (a & b) ^ 1);
}

pub fn PPCInterpreter_CROR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a | b);
}

pub fn PPCInterpreter_CRORC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a | (b ^ 1));
}

pub fn PPCInterpreter_CRNOR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| (a | b) ^ 1);
}

pub fn PPCInterpreter_CRXOR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cr_logic(h_cpu, opcode, |a, b| a ^ b);
}

pub fn PPCInterpreter_NEG(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rD] = (h_cpu.gpr[rA] as i32).wrapping_neg() as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_NEGO(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    let ov = h_cpu.gpr[rA] == 0x80000000;
    ppc_interpreter_set_xer_ov(h_cpu, ov);
    h_cpu.gpr[rD] = (h_cpu.gpr[rA] as i32).wrapping_neg() as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

/// The X-form logic instructions: `rA = f(rS, rB)` (Cemu names rS `rD` here).
#[inline]
fn logic_x(h_cpu: &mut PPCInterpreter_t, opcode: u32, f: fn(u32, u32) -> u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rA] = f(h_cpu.gpr[rD], h_cpu.gpr[rB]);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ANDX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| s & b);
}

pub fn PPCInterpreter_ANDCX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| s & !b);
}

pub fn PPCInterpreter_ANDI_(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_uimm(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] & imm;
    ppc_update_cr0(h_cpu, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ANDIS_(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_shift16(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] & imm;
    ppc_update_cr0(h_cpu, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_NANDX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| !(s & b));
}

pub fn PPCInterpreter_OR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| s | b);
}

pub fn PPCInterpreter_ORC(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| s | !b);
}

pub fn PPCInterpreter_ORI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_uimm(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] | imm;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ORIS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_shift16(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] | imm;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_NORX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| !(s | b));
}

pub fn PPCInterpreter_XOR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| s ^ b);
}

pub fn PPCInterpreter_XORI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_uimm(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] ^ imm;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_XORIS(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_shift16(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rS] ^ imm;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_EQV(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    logic_x(h_cpu, opcode, |s, b| !(s ^ b));
}

pub fn PPCInterpreter_RLWIMI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, SH, MB, ME) = ppc_opc_templ_m(opcode);
    let v = ppc_word_rotl(h_cpu.gpr[rS], SH);
    let mask = ppc_mask(MB as i32, ME as i32);
    h_cpu.gpr[rA] = (v & mask) | (h_cpu.gpr[rA] & !mask);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_RLWINM(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, SH, MB, ME) = ppc_opc_templ_m(opcode);
    let v = ppc_word_rotl(h_cpu.gpr[rS], SH);
    let mask = ppc_mask(MB as i32, ME as i32);
    h_cpu.gpr[rA] = v & mask;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_RLWNM(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB, MB, ME) = ppc_opc_templ_m(opcode);
    let v = ppc_word_rotl(h_cpu.gpr[rS], h_cpu.gpr[rB as usize]);
    let mask = ppc_mask(MB as i32, ME as i32);
    h_cpu.gpr[rA] = v & mask;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SLWX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let s = h_cpu.gpr[rB] & 0x3f;
    h_cpu.gpr[rA] = if s > 31 { 0 } else { h_cpu.gpr[rD].wrapping_shl(s) };
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SRAW(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let sh = h_cpu.gpr[rB] & 0x3f;
    h_cpu.gpr[rA] = h_cpu.gpr[rD];
    if sh > 31 {
        h_cpu.xer_ca = (h_cpu.gpr[rA].wrapping_shr(31) & 1) as u8; // copy sign bit to ca
        h_cpu.gpr[rA] = (h_cpu.gpr[rA] as i32).wrapping_shr(31) as u32; // fill all bits with sign bit
    } else {
        // ca is set when input is negative and non-zero bits are dropped by shift operation
        let mut ca_bit = (h_cpu.gpr[rA].wrapping_shr(31) & 1) as u8;
        let shifted_bits = h_cpu.gpr[rA] & !0xFFFFFFFF_u32.wrapping_shl(sh);
        ca_bit &= u8::from(shifted_bits != 0);
        h_cpu.xer_ca = ca_bit;
        h_cpu.gpr[rA] = (h_cpu.gpr[rA] as i32).wrapping_shr(sh) as u32;
    }
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SRWX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ3_xo(opcode);
    let v = h_cpu.gpr[rB] & 0x3f;
    h_cpu.gpr[rA] = if v > 31 { 0 } else { h_cpu.gpr[rD].wrapping_shr(v) };
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SRAWI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, SH) = ppc_opc_templ_x(opcode);
    let SH = SH as u32;
    h_cpu.gpr[rA] = h_cpu.gpr[rS];
    h_cpu.xer_ca = 0;
    if (h_cpu.gpr[rA] & 0x80000000) != 0 {
        let mut ca = 0_u32;
        for _ in 0..SH {
            if (h_cpu.gpr[rA] & 1) != 0 {
                ca = 1;
            }
            h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_shr(1);
            h_cpu.gpr[rA] |= 0x80000000;
        }
        if ca != 0 {
            h_cpu.xer_ca = 1;
        }
    } else if SH > 31 {
        h_cpu.gpr[rA] = 0;
    } else {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_shr(SH);
    }
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

/// `_CNTLZW`
pub const fn _CNTLZW(mut v: u32) -> u32 {
    let mut result = 0_u32;
    if v == 0 {
        return 32;
    }
    if (v & 0xFFFF0000) != 0 {
        result |= 16;
        v = v.wrapping_shr(16);
    }
    if (v & 0xFF00FF00) != 0 {
        result |= 8;
        v = v.wrapping_shr(8);
    }
    if (v & 0xF0F0F0F0) != 0 {
        result |= 4;
        v = v.wrapping_shr(4);
    }
    if (v & 0xCCCCCCCC) != 0 {
        result |= 2;
        v = v.wrapping_shr(2);
    }
    if (v & 0xAAAAAAAA) != 0 {
        result |= 1;
    }
    31_u32.wrapping_sub(result)
}

pub fn PPCInterpreter_CNTLZW(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rA] = _CNTLZW(h_cpu.gpr[rD]);
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_EXTSB(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rD] as i8 as i32 as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_EXTSH(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, _rB) = ppc_opc_templ3_xo(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rD] as i16 as i32 as u32;
    update_cr0_if_rc(h_cpu, opcode, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

/// The shared body of the compare instructions: sets CR field `cr` from `a` vs `b`.
#[inline]
fn compare<T: PartialOrd>(h_cpu: &mut PPCInterpreter_t, cr: usize, a: T, b: T) {
    let base = cr.wrapping_mul(4);
    h_cpu.cr[base] = 0;
    h_cpu.cr[base.wrapping_add(1)] = 0;
    h_cpu.cr[base.wrapping_add(2)] = 0;
    h_cpu.cr[base.wrapping_add(3)] = 0;
    let bit = if a < b {
        CR_BIT_LT
    } else if a > b {
        CR_BIT_GT
    } else {
        CR_BIT_EQ
    };
    h_cpu.cr[base.wrapping_add(bit as usize)] = 1;
    h_cpu.cr[base.wrapping_add(CR_BIT_SO as usize)] = h_cpu.xer_so;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_CMP(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (cr, rA, rB) = ppc_opc_templ_x(opcode);
    let (a, b) = (h_cpu.gpr[rA] as i32, h_cpu.gpr[rB] as i32);
    compare(h_cpu, cr.wrapping_shr(2), a, b);
}

pub fn PPCInterpreter_CMPL(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (cr, rA, rB) = ppc_opc_templ_x(opcode);
    let (a, b) = (h_cpu.gpr[rA], h_cpu.gpr[rB]);
    compare(h_cpu, cr.wrapping_shr(2), a, b);
}

pub fn PPCInterpreter_CMPI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (cr, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let (a, b) = (h_cpu.gpr[rA] as i32, imm as i32);
    compare(h_cpu, cr.wrapping_shr(2), a, b);
}

pub fn PPCInterpreter_CMPLI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (cr, rA, imm) = ppc_opc_templ_d_uimm(opcode);
    let a = h_cpu.gpr[rA];
    compare(h_cpu, cr.wrapping_shr(2), a, imm);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cpu() -> PPCInterpreter_t {
        PPCInterpreter_t::default()
    }

    #[test]
    fn addc_and_adde_carry() {
        let mut c = cpu();
        c.gpr[4] = 0xFFFF_FFFF;
        c.gpr[5] = 1;
        // addc r3, r4, r5
        PPCInterpreter_ADDC(&mut c, 0x7C64_2814);
        assert_eq!((c.gpr[3], c.xer_ca, c.instruction_pointer), (0, 1, 4));
        // adde r3, r5, r5 -> 1 + 1 + ca
        PPCInterpreter_ADDE(&mut c, 0x7C65_2914);
        assert_eq!((c.gpr[3], c.xer_ca), (3, 0));
    }

    #[test]
    fn divw_edge_cases() {
        let mut c = cpu();
        c.gpr[4] = 0x8000_0000;
        c.gpr[5] = 0xFFFF_FFFF;
        // divw r3, r4, r5
        PPCInterpreter_DIVW(&mut c, 0x7C64_2BD6);
        assert_eq!(c.gpr[3], 0xFFFF_FFFF);
        c.gpr[5] = 0;
        PPCInterpreter_DIVW(&mut c, 0x7C64_2BD6);
        assert_eq!(c.gpr[3], 0xFFFF_FFFF);
        c.gpr[4] = 7;
        c.gpr[5] = 0xFFFF_FFFE;
        PPCInterpreter_DIVW(&mut c, 0x7C64_2BD6);
        assert_eq!(c.gpr[3] as i32, -3);
    }

    #[test]
    fn shifts_rotates_and_compare() {
        let mut c = cpu();
        c.gpr[3] = 0x8000_0001;
        // srawi r4, r3, 1
        PPCInterpreter_SRAWI(&mut c, 0x7C64_0E70);
        assert_eq!((c.gpr[4], c.xer_ca), (0xC000_0000, 1));
        // rlwinm r5, r3, 4, 28, 31
        PPCInterpreter_RLWINM(&mut c, 0x5465_273E);
        assert_eq!(c.gpr[5], 0x8);
        assert_eq!(_CNTLZW(1), 31);
        assert_eq!(_CNTLZW(0x8000_0000), 0);
        // cmpwi cr7, r3, 0 -> negative
        PPCInterpreter_CMPI(&mut c, 0x2F83_0000);
        assert_eq!(&c.cr[28..32], &[1, 0, 0, 0]);
    }
}
