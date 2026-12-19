//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterLoadStore.hpp`.
//!
//! Static members of `PPCInterpreterContainer<ppcItpCtrl>` in Cemu; generic over
//! [`PpcItpCtrl`] here.
#![allow(clippy::needless_pass_by_ref_mut)]
use super::ppc_interpreter_helper::{dequantize, quantize, uint32_fast_sign_extend};
use super::ppc_interpreter_impl::PpcItpCtrl;
use super::ppc_interpreter_internal::*;
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::memory_base;
use std::sync::atomic::{AtomicU32, Ordering};

/// `_signExtend16To32`
#[inline]
pub const fn _signExtend16To32(v: u32) -> u32 {
    v as u16 as i16 as i32 as u32
}

/// `(rA ? hCPU->gpr[rA] : 0)`
#[inline]
fn ra_or_0(h_cpu: &PPCInterpreter_t, rA: usize) -> u32 {
    if rA != 0 { h_cpu.gpr[rA] } else { 0 }
}

/// `DSI_EXIT()`: true when the instruction must stop because a DSI was raised.
#[inline]
fn dsi_exit<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t) -> bool {
    if C::allowDSI && h_cpu.memory_exception {
        h_cpu.memory_exception = false;
        return true;
    }
    false
}

// store

pub fn PPCInterpreter_STW<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    if rA != 0 {
        C::ppcMem_writeDataU32(h_cpu, h_cpu.gpr[rA].wrapping_add(imm), h_cpu.gpr[rS]);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STWU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataU32(h_cpu, h_cpu.gpr[rA].wrapping_add(imm), h_cpu.gpr[rS]);
    // check for rA != 0 ?
    h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STWX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]), h_cpu.gpr[rS]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STWCX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // http://www.ibm.com/developerworks/library/pa-atom/
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    // check if we hold a reservation for the memory location

    // todo - this isnt accurate. STWCX can succeed even with a different EA if the reserved
    // value remained untouched
    if h_cpu.reserved_mem_addr == ea {
        // this is the value we expect in memory (if it does not match, STWCX fails)
        let reserved_value = h_cpu.reserved_mem_value.to_be();
        let p_addr = if C::allowSupervisorMode {
            let p = C::translate_data_addr(h_cpu, ea);
            if dsi_exit::<C>(h_cpu) {
                return;
            }
            p
        } else {
            ea
        };
        let word_ptr = unsafe { &*memory_base().add(p_addr as usize).cast::<AtomicU32>() };
        let new_value = h_cpu.gpr[rS].to_be();
        let success = word_ptr
            .compare_exchange(reserved_value, new_value, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        // failed: EQ = 0; success, new value has been written: EQ = 1
        ppc_set_cr_bit(h_cpu, CR_BIT_LT, 0);
        ppc_set_cr_bit(h_cpu, CR_BIT_GT, 0);
        ppc_set_cr_bit(h_cpu, CR_BIT_EQ, u8::from(success));
        debug_assert!(h_cpu.xer_so <= 1);
        ppc_set_cr_bit(h_cpu, CR_BIT_SO, h_cpu.xer_so);
        // remove reservation
        h_cpu.reserved_mem_addr = 0;
        h_cpu.reserved_mem_value = 0;
    } else {
        // failed
        ppc_set_cr_bit(h_cpu, CR_BIT_LT, 0);
        ppc_set_cr_bit(h_cpu, CR_BIT_GT, 0);
        ppc_set_cr_bit(h_cpu, CR_BIT_EQ, 0);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STWUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]), h_cpu.gpr[rS]);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STWBRX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU32(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.gpr[rS].swap_bytes(),
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STMW<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (mut rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let mut ea = ra_or_0(h_cpu, rA).wrapping_add(imm);
    while rS <= 31 {
        C::ppcMem_writeDataU32(h_cpu, ea, h_cpu.gpr[rS]);
        rS = rS.wrapping_add(1);
        ea = ea.wrapping_add(4);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STH<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.gpr[rS] as u16);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STHU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.gpr[rS] as u16);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STHX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU16(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.gpr[rS] as u16,
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STHUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU16(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.gpr[rS] as u16,
    );
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STHBRX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU16(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        (h_cpu.gpr[rS] as u16).swap_bytes(),
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STB<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataU8(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.gpr[rS] as u8);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STBU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataU8(h_cpu, h_cpu.gpr[rA].wrapping_add(imm), h_cpu.gpr[rS] as u8);
    h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STBX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU8(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.gpr[rS] as u8,
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STBUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataU8(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.gpr[rS] as u8,
    );
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

/// The byte loop shared by `STSWI` and `STSWX`.
fn store_string<C: PpcItpCtrl>(
    h_cpu: &mut PPCInterpreter_t,
    mut rS: usize,
    mut ea: u32,
    mut nb: i32,
) {
    let mut r = 0_u32;
    let mut i = 0_i32;
    while nb > 0 {
        if i == 0 {
            r = if rS < 32 { h_cpu.gpr[rS] } else { 0 }; // what happens if rS is out of bounds?
            rS = rS.wrapping_add(1).wrapping_rem(32);
            i = 4;
        }
        C::ppcMem_writeDataU8(h_cpu, ea, r.wrapping_shr(24) as u8);
        r = r.wrapping_shl(8);
        ea = ea.wrapping_add(1);
        i = i.wrapping_sub(1);
        nb = nb.wrapping_sub(1);
    }
}

pub fn PPCInterpreter_STSWI<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, nb) = ppc_opc_templ_x(opcode);
    let nb = if nb == 0 { 32 } else { nb as i32 };
    let ea = ra_or_0(h_cpu, rA);
    store_string::<C>(h_cpu, rS, ea, nb);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STSWX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    let nb = (h_cpu.spr.XER & 0x7F) as i32;
    if nb == 0 {
        ppc_interpreter_next_instruction(h_cpu);
        return;
    }
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    store_string::<C>(h_cpu, rS, ea, nb);
    ppc_interpreter_next_instruction(h_cpu);
}

// load

pub fn PPCInterpreter_LWZ<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let v = C::ppcMem_readDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm));
    if dsi_exit::<C>(h_cpu) {
        return;
    }
    h_cpu.gpr[rD] = v;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LWZU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    h_cpu.gpr[rD] = C::ppcMem_readDataU32(h_cpu, h_cpu.gpr[rA]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LMW<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (mut rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let mut ea = ra_or_0(h_cpu, rA).wrapping_add(imm);
    while rD <= 31 {
        h_cpu.gpr[rD] = C::ppcMem_readDataU32(h_cpu, ea);
        rD = rD.wrapping_add(1);
        ea = ea.wrapping_add(4);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LWZX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] = C::ppcMem_readDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LWZXU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    h_cpu.gpr[rD] = C::ppcMem_readDataU32(h_cpu, ea);
    if rA != 0 && rA != rD {
        h_cpu.gpr[rA] = ea;
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LWBRX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] =
        C::ppcMem_readDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB])).swap_bytes();
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LWARX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    h_cpu.gpr[rD] = C::ppcMem_readDataU32(h_cpu, ea);
    // set reservation
    h_cpu.reserved_mem_addr = ea;
    h_cpu.reserved_mem_value = h_cpu.gpr[rD];
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHZ<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm)));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHZU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    // FIXME: rA!=0
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, h_cpu.gpr[rA].wrapping_add(imm)));
    h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHZX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] =
        u32::from(C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB])));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHZUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, ea));
    if rA != 0 && rA != rD {
        h_cpu.gpr[rA] = ea;
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHBRX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] = u32::from(
        C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB])).swap_bytes(),
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHA<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm)));
    h_cpu.gpr[rD] = _signExtend16To32(h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHAU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm)));
    if rA != 0 && rA != rD {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    h_cpu.gpr[rD] = _signExtend16To32(h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHAUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU16(h_cpu, ea));
    if rA != 0 && rA != rD {
        h_cpu.gpr[rA] = ea;
    }
    h_cpu.gpr[rD] = _signExtend16To32(h_cpu.gpr[rD]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LHAX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rS] =
        u32::from(C::ppcMem_readDataU16(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB])));
    h_cpu.gpr[rS] = _signExtend16To32(h_cpu.gpr[rS]);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LBZ<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU8(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm)));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LBZX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] =
        u32::from(C::ppcMem_readDataU8(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB])));
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LBZXU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    h_cpu.gpr[rD] = u32::from(C::ppcMem_readDataU8(h_cpu, ea));
    if rA != 0 && rA != rD {
        h_cpu.gpr[rA] = ea;
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LBZU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let ea = h_cpu.gpr[rA].wrapping_add(imm);
    h_cpu.gpr[rA] = ea;
    let r = C::ppcMem_readDataU8(h_cpu, ea);
    h_cpu.gpr[rD] = u32::from(r);
    ppc_interpreter_next_instruction(h_cpu);
}

/// The byte loop shared by `LSWI` and `LSWX`.
fn load_string<C: PpcItpCtrl>(
    h_cpu: &mut PPCInterpreter_t,
    mut rD: usize,
    mut ea: u32,
    mut nb: u32,
) {
    let mut r = 0_u32;
    let mut i = 4_i32;
    while nb > 0 {
        if i == 0 {
            i = 4;
            if rD < 32 {
                h_cpu.gpr[rD] = r;
            }
            rD = rD.wrapping_add(1).wrapping_rem(32);
            r = 0;
        }
        let v = C::ppcMem_readDataU8(h_cpu, ea);
        r = r.wrapping_shl(8);
        r |= u32::from(v);
        ea = ea.wrapping_add(1);
        i = i.wrapping_sub(1);
        nb = nb.wrapping_sub(1);
    }
    while i != 0 {
        r = r.wrapping_shl(8);
        i = i.wrapping_sub(1);
    }
    if rD < 32 {
        h_cpu.gpr[rD] = r;
    }
}

pub fn PPCInterpreter_LSWI<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, nb) = ppc_opc_templ_x(opcode);
    let nb = if nb == 0 { 32 } else { nb as u32 };
    let ea = ra_or_0(h_cpu, rA);
    load_string::<C>(h_cpu, rD, ea, nb);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LSWX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, rA, rB) = ppc_opc_templ_x(opcode);
    // byte count comes from XER
    let nb = h_cpu.spr.XER & 0x7F;
    if nb == 0 {
        ppc_interpreter_next_instruction(h_cpu);
        return; // no-op
    }
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    load_string::<C>(h_cpu, rD, ea, nb);
    ppc_interpreter_next_instruction(h_cpu);
}

// floating point load

/// `if (PPC_LSQE) fp0int = fp1int = val; else fp0int = val;` (PPC_LSQE is fixed to 1)
#[inline]
fn set_single_loaded(h_cpu: &mut PPCInterpreter_t, frD: usize, val: u64) {
    h_cpu.fpr[frD].fp0int = val;
    h_cpu.fpr[frD].fp1int = val;
}

pub fn PPCInterpreter_LFS<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let val = C::ppcMem_readDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm));
    set_single_loaded(h_cpu, frD, val);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFSX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, rB) = ppc_opc_templ_x(opcode);
    let val = C::ppcMem_readDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]));
    set_single_loaded(h_cpu, frD, val);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFSUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, rB) = ppc_opc_templ_x(opcode);
    let val = C::ppcMem_readDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]));
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
    set_single_loaded(h_cpu, frD, val);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFSU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let val = C::ppcMem_readDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm));
    set_single_loaded(h_cpu, frD, val);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFD<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let v = C::ppcMem_readDataDouble(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm));
    h_cpu.fpr[frD].set_fp0(v);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFDU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let v = C::ppcMem_readDataDouble(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm));
    h_cpu.fpr[frD].set_fp0(v);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFDX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, rB) = ppc_opc_templ_x(opcode);
    let v = C::ppcMem_readDataDouble(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]));
    h_cpu.fpr[frD].set_fp0(v);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_LFDUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, rB) = ppc_opc_templ_x(opcode);
    let v = C::ppcMem_readDataDouble(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]));
    h_cpu.fpr[frD].set_fp0(v);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

// floating point store

pub fn PPCInterpreter_STFS<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.fpr[frD].fp0int);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STFSU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataFloatEx(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.fpr[frD].fp0int);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STFSX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataFloatEx(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.fpr[frS].fp0int,
    );
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_STFSUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataFloatEx(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.fpr[frS].fp0int,
    );
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
    }
}

pub fn PPCInterpreter_STFD<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    C::ppcMem_writeDataDouble(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(imm), h_cpu.fpr[frD].fpr());
}

pub fn PPCInterpreter_STFDU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    if rA != 0 {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(imm);
    }
    C::ppcMem_writeDataDouble(h_cpu, h_cpu.gpr[rA], h_cpu.fpr[frD].fpr());
}

pub fn PPCInterpreter_STFDX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frS, rA, rB) = ppc_opc_templ_x(opcode);
    C::ppcMem_writeDataDouble(
        h_cpu,
        ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]),
        h_cpu.fpr[frS].fpr(),
    );
}

pub fn PPCInterpreter_STFDUX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frS, rA, rB) = ppc_opc_templ_x(opcode);
    if rA == 0 {
        C::ppcMem_writeDataDouble(h_cpu, h_cpu.gpr[rB], h_cpu.fpr[frS].fpr());
    } else {
        h_cpu.gpr[rA] = h_cpu.gpr[rA].wrapping_add(h_cpu.gpr[rB]);
        C::ppcMem_writeDataDouble(h_cpu, h_cpu.gpr[rA], h_cpu.fpr[frS].fpr());
    }
}

pub fn PPCInterpreter_STFIWX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frS, rA, rB) = ppc_opc_templ_x(opcode);
    let val = h_cpu.fpr[frS].fp0int as u32;
    C::ppcMem_writeDataU32(h_cpu, ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]), val);
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

// paired single
//
// ST_TYPE:
// 4 - uint8
// 5 - uint16
// 6 - sint8
// 7 - sint16
// 0 - float32

/// `LD_SCALE(n)`
#[inline]
fn ld_scale(h_cpu: &PPCInterpreter_t, n: u32) -> u32 {
    h_cpu.spr.UGQR[n as usize].wrapping_shr(24) & 0x3f
}

/// `LD_TYPE(n)`
#[inline]
fn ld_type(h_cpu: &PPCInterpreter_t, n: u32) -> u32 {
    h_cpu.spr.UGQR[n as usize].wrapping_shr(16) & 7
}

/// `ST_SCALE(n)`
#[inline]
fn st_scale(h_cpu: &PPCInterpreter_t, n: u32) -> u32 {
    h_cpu.spr.UGQR[n as usize].wrapping_shr(8) & 0x3f
}

/// `ST_TYPE(n)`
#[inline]
fn st_type(h_cpu: &PPCInterpreter_t, n: u32) -> u32 {
    h_cpu.spr.UGQR[n as usize] & 7
}

/// `PSI`
#[inline]
const fn psi(opcode: u32) -> u32 {
    opcode.wrapping_shr(12) & 7
}

/// `PSWX`
#[inline]
const fn pswx(opcode: u32) -> bool {
    (opcode & 1_u32.wrapping_shl(10)) != 0
}

/// `PSIX`
#[inline]
const fn psix(opcode: u32) -> u32 {
    opcode.wrapping_shr(7) & 7
}

/// One quantized store: U8 for types 4/6, U16 for 5/7, else U32.
#[inline]
fn quantized_store<C: PpcItpCtrl>(
    h_cpu: &mut PPCInterpreter_t,
    ea: u32,
    v: f64,
    r#type: i32,
    scale: u8,
) {
    let q = quantize(v as f32, r#type, scale);
    if r#type == 4 || r#type == 6 {
        C::ppcMem_writeDataU8(h_cpu, ea, q as u8);
    } else if r#type == 5 || r#type == 7 {
        C::ppcMem_writeDataU16(h_cpu, ea, q as u16);
    } else {
        C::ppcMem_writeDataU32(h_cpu, ea, q);
    }
}

/// The store body shared by the `PSQ_ST*` instructions. With `w` only ps0 is written.
#[inline]
fn psq_store<C: PpcItpCtrl>(
    h_cpu: &mut PPCInterpreter_t,
    frD: usize,
    ea: u32,
    w: bool,
    r#type: i32,
    scale: u8,
) {
    let fp0 = h_cpu.fpr[frD].fp0();
    quantized_store::<C>(h_cpu, ea, fp0, r#type, scale);
    if !w {
        let fp1 = h_cpu.fpr[frD].fp1();
        let offset = if r#type == 4 || r#type == 6 {
            1
        } else if r#type == 5 || r#type == 7 {
            2
        } else {
            4
        };
        quantized_store::<C>(h_cpu, ea.wrapping_add(offset), fp1, r#type, scale);
    }
}

pub fn PPCInterpreter_PSQ_ST<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let mut ea = uint32_fast_sign_extend(imm, 11);
    ea = ea.wrapping_add(ra_or_0(h_cpu, rA));
    let r#type = st_type(h_cpu, psi(opcode)) as i32;
    let scale = st_scale(h_cpu, psi(opcode)) as u8;
    psq_store::<C>(h_cpu, frD, ea, (opcode & 0x8000) != 0, r#type, scale);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PSQ_STU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (frD, rA, imm) = ppc_opc_templ_d_simm(opcode);
    let mut ea = uint32_fast_sign_extend(imm, 11);
    if (ea & 0x800) != 0 {
        ea |= 0xfffff000;
    }
    ea = ea.wrapping_add(ra_or_0(h_cpu, rA));
    if rA != 0 {
        h_cpu.gpr[rA] = ea;
    }
    let r#type = st_type(h_cpu, opcode.wrapping_shr(12) & 0x7) as i32;
    let scale = st_scale(h_cpu, psi(opcode)) as u8;
    psq_store::<C>(h_cpu, frD, ea, (opcode & 0x8000) != 0, r#type, scale);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_PSQ_STX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let frD = (opcode.wrapping_shr(31 - 10) & 0x1F) as usize;
    let rA = (opcode.wrapping_shr(31 - 15) & 0x1F) as usize;
    let rB = (opcode.wrapping_shr(31 - 20) & 0x1F) as usize;
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    let r#type = st_type(h_cpu, psix(opcode)) as i32;
    let scale = st_scale(h_cpu, psix(opcode)) as u8;
    psq_store::<C>(h_cpu, frD, ea, pswx(opcode), r#type, scale);
}

/// One quantized load: U8 for types 4/6, U16 for 5/7, else U32, then the s8/s16 sign
/// extension Cemu applies before `dequantize`.
#[inline]
fn quantized_load<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, ea: u32, r#type: i32) -> u32 {
    let mut data = if r#type == 4 || r#type == 6 {
        u32::from(C::ppcMem_readDataU8(h_cpu, ea))
    } else if r#type == 5 || r#type == 7 {
        u32::from(C::ppcMem_readDataU16(h_cpu, ea))
    } else {
        C::ppcMem_readDataU32(h_cpu, ea)
    };
    if r#type == 6 && (data & 0x80) != 0 {
        data |= 0xffffff00;
    }
    if r#type == 7 && (data & 0x8000) != 0 {
        data |= 0xffff0000;
    }
    data
}

/// The load body shared by the `PSQ_L*` instructions. With `w` only ps0 is read and ps1 = 1.0.
#[inline]
fn psq_load<C: PpcItpCtrl>(
    h_cpu: &mut PPCInterpreter_t,
    frD: usize,
    ea: u32,
    w: bool,
    r#type: i32,
    scale: u8,
) {
    let data0 = quantized_load::<C>(h_cpu, ea, r#type);
    if w {
        h_cpu.fpr[frD].set_fp0(f64::from(dequantize(data0, r#type, scale)));
        h_cpu.fpr[frD].set_fp1(f64::from(1.0_f32));
    } else {
        let offset = if r#type == 4 || r#type == 6 {
            1
        } else if r#type == 5 || r#type == 7 {
            2
        } else {
            4
        };
        let data1 = quantized_load::<C>(h_cpu, ea.wrapping_add(offset), r#type);
        h_cpu.fpr[frD].set_fp0(f64::from(dequantize(data0, r#type, scale)));
        h_cpu.fpr[frD].set_fp1(f64::from(dequantize(data1, r#type, scale)));
    }
}

pub fn PPCInterpreter_PSQ_L<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frD, rA, _imm) = ppc_opc_templ_d_simm(opcode);
    let r#type = ld_type(h_cpu, psi(opcode)) as i32;
    let scale = ld_scale(h_cpu, psi(opcode)) as u8;
    let mut ea = uint32_fast_sign_extend(opcode, 11);
    if rA != 0 {
        ea = ea.wrapping_add(h_cpu.gpr[rA]);
    }
    psq_load::<C>(h_cpu, frD, ea, (opcode & 0x8000) != 0, r#type, scale);
}

pub fn PPCInterpreter_PSQ_LU<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let (frD, rA, _imm) = ppc_opc_templ_d_simm(opcode);
    let mut ea = opcode & 0xfff;
    let r#type = ld_type(h_cpu, psi(opcode)) as i32;
    let scale = ld_scale(h_cpu, psi(opcode)) as u8;
    if (ea & 0x800) != 0 {
        ea |= 0xfffff000;
    }
    if rA != 0 {
        ea = ea.wrapping_add(h_cpu.gpr[rA]);
        h_cpu.gpr[rA] = ea;
    }
    psq_load::<C>(h_cpu, frD, ea, (opcode & 0x8000) != 0, r#type, scale);
}

pub fn PPCInterpreter_PSQ_LX<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
    let frD = (opcode.wrapping_shr(32 - 11) & 0x1F) as usize;
    let rA = (opcode.wrapping_shr(32 - 16) & 0x1F) as usize;
    let rB = (opcode.wrapping_shr(32 - 21) & 0x1F) as usize;
    let ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    let r#type = ld_type(h_cpu, psix(opcode)) as i32;
    let scale = ld_scale(h_cpu, psix(opcode)) as u8;
    psq_load::<C>(h_cpu, frD, ea, pswx(opcode), r#type, scale);
}

// misc

pub fn PPCInterpreter_DCBZ<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let rA = (opcode.wrapping_shr(31 - 15) & 0x1F) as usize;
    let rB = (opcode.wrapping_shr(31 - 20) & 0x1F) as usize;

    let mut ea = ra_or_0(h_cpu, rA).wrapping_add(h_cpu.gpr[rB]);
    ea &= !31;
    if C::allowSupervisorMode {
        // todo - optimize
        C::ppcMem_writeDataU32(h_cpu, ea, 0);
        if dsi_exit::<C>(h_cpu) {
            return;
        }
        let mut offset = 4_u32;
        while offset < 32 {
            C::ppcMem_writeDataU32(h_cpu, ea.wrapping_add(offset), 0);
            offset = offset.wrapping_add(4);
        }
    } else {
        unsafe { std::ptr::write_bytes(memory_base().add(ea as usize), 0x00, 0x20) };
    }
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::espresso::interpreter::ppc_interpreter_impl::PPCItpCafeOSUsermode as U;
    use crate::cafe::hw::mmu::mmu::{
        MMU_RANGE_CEMU_AREA, memory_init, memory_read_u32, memory_write_u32,
    };

    /// A scratch guest address in the always-mapped Cemu area.
    fn scratch() -> u32 {
        memory_init();
        MMU_RANGE_CEMU_AREA.get_base().wrapping_add(0x10_0000)
    }

    #[test]
    fn stw_lwz_round_trip() {
        let base = scratch();
        let mut c = PPCInterpreter_t::default();
        c.gpr[1] = base;
        c.gpr[3] = 0xDEAD_BEEF;
        // stw r3, 8(r1)
        PPCInterpreter_STW::<U>(&mut c, 0x9061_0008);
        assert_eq!(memory_read_u32(base.wrapping_add(8)), 0xDEAD_BEEF);
        // lwz r4, 8(r1)
        PPCInterpreter_LWZ::<U>(&mut c, 0x8081_0008);
        assert_eq!(c.gpr[4], 0xDEAD_BEEF);
        // lha r5, 8(r1)
        PPCInterpreter_LHA::<U>(&mut c, 0xA8A1_0008);
        assert_eq!(c.gpr[5], 0xFFFF_DEAD);
        assert_eq!(c.instruction_pointer, 12);
    }

    #[test]
    fn lwarx_stwcx_reservation() {
        let base = scratch().wrapping_add(0x100);
        memory_write_u32(base, 5);
        let mut c = PPCInterpreter_t::default();
        c.gpr[4] = base;
        c.gpr[6] = 9;
        // lwarx r3, 0, r4
        PPCInterpreter_LWARX::<U>(&mut c, 0x7C60_2028);
        assert_eq!(c.gpr[3], 5);
        // stwcx. r6, 0, r4
        PPCInterpreter_STWCX::<U>(&mut c, 0x7CC0_212D);
        assert_eq!(memory_read_u32(base), 9);
        assert_eq!(c.cr[CR_BIT_EQ as usize], 1);
        // a second stwcx. without reservation fails
        PPCInterpreter_STWCX::<U>(&mut c, 0x7CC0_212D);
        assert_eq!(c.cr[CR_BIT_EQ as usize], 0);
    }

    #[test]
    fn psq_u8_round_trip() {
        let base = scratch().wrapping_add(0x200);
        let mut c = PPCInterpreter_t::default();
        // GQR1: load and store type u8, scale 0
        c.spr.UGQR[1] = 0x0004_0004;
        c.gpr[3] = base;
        c.fpr[1].set_fp0(12.0);
        c.fpr[1].set_fp1(300.0);
        // psq_st f1, 0(r3), 0, qr1
        PPCInterpreter_PSQ_ST::<U>(&mut c, 0xF023_1000);
        assert_eq!(memory_read_u32(base) & 0xFFFF_0000, 0x0CFF_0000);
        // psq_l f2, 0(r3), 0, qr1
        PPCInterpreter_PSQ_L::<U>(&mut c, 0xE043_1000);
        assert_eq!((c.fpr[2].fp0(), c.fpr[2].fp1()), (12.0, 255.0));
    }
}
