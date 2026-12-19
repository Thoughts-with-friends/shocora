//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterOPC.cpp`.
use super::ppc_interpreter_internal::*;
use super::ppc_interpreter_main::{
    ppc_interpreter_get_xer, ppc_interpreter_jump_to_instruction, ppc_interpreter_next_instruction,
    ppc_interpreter_set_xer,
};
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::espresso::recompiler::ppc_recompiler::ppc_recompiler_attempt_enter;
use crate::cafe::hw::latte::core::latte_buffer_cache::latte_buffer_cache_notify_dc_flush;
use crate::cafe::os::libs::coreinit::coreinit_code_gen::code_gen_handle_icbi;
use crate::cemu::logging::cemu_logging::LogType;

/// `(rA ? hCPU->gpr[rA] : 0) + hCPU->gpr[rB]` with rA/rB at bits 15/20
#[inline]
fn ea_x(h_cpu: &PPCInterpreter_t, opcode: u32) -> u32 {
    let rA = (opcode.wrapping_shr(31 - 15) & 0x1F) as usize;
    let rB = (opcode.wrapping_shr(31 - 20) & 0x1F) as usize;
    (if rA != 0 { h_cpu.gpr[rA] } else { 0 }).wrapping_add(h_cpu.gpr[rB])
}

pub fn PPCInterpreter_MFMSR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cemu_log_debug!(LogType::Force, "Rare instruction: MFMSR");
    if (h_cpu.spr_extended.msr & MSR_PR) != 0 {
        return;
    }
    let (rD, _rA, _rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] = h_cpu.spr_extended.msr;
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MTMSR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cemu_log_debug!(LogType::Force, "Rare instruction: MTMSR");
    if (h_cpu.spr_extended.msr & MSR_PR) != 0 {
        return;
    }
    let (rS, _rA, _rB) = ppc_opc_templ_x(opcode);
    h_cpu.spr_extended.msr = h_cpu.gpr[rS];
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MTFSB1X(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    cemu_log_debug!(LogType::Force, "Rare instruction: MTFSB1X");
    let (crbD, _n1, _n2) = ppc_opc_templ_x(opcode);
    if crbD != 1 && crbD != 2 {
        h_cpu.fpscr |= 1_u32.wrapping_shl(31_u32.wrapping_sub(crbD as u32));
    }
    // Cemu: with RC "update cr1 flags" is a PPC_ASSERT (nothing)
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MCRF(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (crD, crS, _b) = ppc_opc_templ_x(opcode);
    let crD = (crD as u32).wrapping_shr(2);
    let crS = (crS as u32).wrapping_shr(2);
    for i in 0..4_u32 {
        let v = ppc_get_cr_bit(h_cpu, crS.wrapping_mul(4).wrapping_add(i));
        ppc_set_cr_bit(h_cpu, crD.wrapping_mul(4).wrapping_add(i), v);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MFCR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // frequently used by GCC compiled code (e.g. SM64 port)
    let (rD, _rA, _rB) = ppc_opc_templ_x(opcode);
    // in our array: cr0.LT is entry with index 0
    // in GPR: cr0.LT is in MSB
    h_cpu.gpr[rD] = ppc_get_cr(h_cpu);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MTCRF(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // frequently used by GCC compiled code (e.g. SM64 port)
    // tested
    let (rS, crf_mask) = ppc_opc_templ_xfx(opcode);
    for cr_index in 0..8_u32 {
        if !ppc_mtcrf_mask_has_cr_field_set(crf_mask, cr_index) {
            continue;
        }
        let cr_bit_base = cr_index.wrapping_mul(4);
        let nibble =
            h_cpu.gpr[rS].wrapping_shr(28_u32.wrapping_sub(cr_index.wrapping_mul(4))) as u8;
        ppc_set_cr_bit(h_cpu, cr_bit_base, nibble.wrapping_shr(3) & 1);
        ppc_set_cr_bit(h_cpu, cr_bit_base.wrapping_add(1), nibble.wrapping_shr(2) & 1);
        ppc_set_cr_bit(h_cpu, cr_bit_base.wrapping_add(2), nibble.wrapping_shr(1) & 1);
        ppc_set_cr_bit(h_cpu, cr_bit_base.wrapping_add(3), nibble & 1);
    }
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MCRXR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // used in Dont Starve: Giant Edition
    // also used frequently by Web Browser (webkit?)
    let cr = (opcode.wrapping_shr(31 - 8) & 7).wrapping_shr(2);

    let xer = ppc_interpreter_get_xer(h_cpu);
    let xer_bits = xer.wrapping_shr(28) & 0xF;

    // todo - is the order correct?
    let base = cr.wrapping_mul(4);
    for i in 0..4_u32 {
        ppc_set_cr_bit(h_cpu, base.wrapping_add(i), (xer_bits.wrapping_shr(i) & 1) as u8);
    }

    // reset copied bits
    ppc_interpreter_set_xer(h_cpu, xer & !0xF0000000);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_TLBIE(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_TLBSYNC(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    debug_assert!(false, "TLBSYNC is unimplemented in Cemu");
    ppc_interpreter_next_instruction(h_cpu);
}

// branch instructions

pub fn PPCInterpreter_BX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let mut li = ppc_opc_templ_i(opcode);
    if (opcode & PPC_OPC_AA) == 0 {
        li = li.wrapping_add(h_cpu.instruction_pointer);
    }
    if (opcode & PPC_OPC_LK) != 0 {
        // update LR and IP
        h_cpu.spr.LR = h_cpu.instruction_pointer.wrapping_add(4);
        h_cpu.instruction_pointer = li;
        ppc_interpreter_jump_to_instruction(h_cpu, li);
        ppc_recompiler_attempt_enter(h_cpu, li);
        return;
    }
    ppc_interpreter_jump_to_instruction(h_cpu, li);
}

pub fn PPCInterpreter_BCX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (BO, BI, mut BD) = ppc_opc_templ_b(opcode);
    if (BO & 4) == 0 {
        h_cpu.spr.CTR = h_cpu.spr.CTR.wrapping_sub(1);
    }
    let bo2 = (BO & 2) != 0;
    let bo8 = (BO & 8) != 0; // branch condition true
    let cr = ppc_get_cr_bit(h_cpu, BI) != 0;
    if ((BO & 4) != 0 || ((h_cpu.spr.CTR != 0) ^ bo2)) && ((BO & 16) != 0 || !(cr ^ bo8)) {
        if (opcode & PPC_OPC_AA) == 0 {
            BD = BD.wrapping_add(h_cpu.instruction_pointer);
        } else {
            // should never happen
            debug_assert!(false, "bca");
        }
        if (opcode & PPC_OPC_LK) != 0 {
            h_cpu.spr.LR = h_cpu.instruction_pointer.wrapping_add(4);
        }
        ppc_interpreter_jump_to_instruction(h_cpu, BD);
    } else {
        ppc_interpreter_next_instruction(h_cpu);
    }
}

pub fn PPCInterpreter_BCLRX(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (BO, BI, _BD) = ppc_opc_templ_xl(opcode);
    if (BO & 4) == 0 {
        if h_cpu.spr.CTR == 0 {
            cemu_log_debug!(LogType::Force, "Decrementer underflow!");
        }
        h_cpu.spr.CTR = h_cpu.spr.CTR.wrapping_sub(1);
    }
    let bo2 = (BO & 2) != 0;
    let bo8 = (BO & 8) != 0;
    let cr = ppc_get_cr_bit(h_cpu, BI) != 0;
    if ((BO & 4) != 0 || ((h_cpu.spr.CTR != 0) ^ bo2)) && ((BO & 16) != 0 || !(cr ^ bo8)) {
        let bd = h_cpu.spr.LR & 0xfffffffc;
        if (opcode & PPC_OPC_LK) != 0 {
            h_cpu.spr.LR = h_cpu.instruction_pointer.wrapping_add(4);
        }
        ppc_interpreter_jump_to_instruction(h_cpu, bd);
        ppc_recompiler_attempt_enter(h_cpu, bd);
    } else {
        ppc_interpreter_next_instruction(h_cpu);
    }
}

pub fn PPCInterpreter_BCCTR(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (BO, BI, _BD) = ppc_opc_templ_xl(opcode);
    let bo8 = (BO & 8) != 0;
    let cr = ppc_get_cr_bit(h_cpu, BI) != 0;
    if (BO & 16) != 0 || !(cr ^ bo8) {
        if (opcode & PPC_OPC_LK) != 0 {
            h_cpu.spr.LR = h_cpu.instruction_pointer.wrapping_add(4);
        }
        h_cpu.instruction_pointer = h_cpu.spr.CTR & 0xfffffffc;
        let ip = h_cpu.instruction_pointer;
        ppc_recompiler_attempt_enter(h_cpu, ip);
    } else {
        h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
    }
}

pub fn PPCInterpreter_DCBT(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DCBST(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let ea = ea_x(h_cpu, opcode);
    latte_buffer_cache_notify_dc_flush(ea, 32);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DCBF(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let ea = ea_x(h_cpu, opcode);
    latte_buffer_cache_notify_dc_flush(ea, 32);
    ppc_interpreter_next_instruction(h_cpu);
}

/// Undocumented
pub fn PPCInterpreter_DCBZL(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    // no-op
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_DCBI(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    // no-op
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ICBI(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (_rD, rA, rB) = ppc_opc_templ_x(opcode);
    let ea = (if rA != 0 { h_cpu.gpr[rA] } else { 0 }).wrapping_add(h_cpu.gpr[rB]);
    // invalidate range
    code_gen_handle_icbi(ea);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_EIEIO(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    // no effect
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SC(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    cemu_log_debug!(LogType::Force, "SC executed at 0x{:08x}", h_cpu.instruction_pointer);
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_SYNC(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    // no-op
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_ISYNC(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    // no-op
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_RFI(h_cpu: &mut PPCInterpreter_t, _opcode: u32) {
    cemu_log_debug!(LogType::Force, "RFI");
    h_cpu.spr_extended.msr &= !(0x87C0FF73 | 0x00040000);
    h_cpu.spr_extended.msr |= h_cpu.spr_extended.srr1 & 0x87c0ff73;
    h_cpu.spr_extended.msr |= MSR_RI;
    h_cpu.instruction_pointer = h_cpu.spr_extended.srr0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches() {
        let mut c = PPCInterpreter_t { instruction_pointer: 0x0200_0100, ..Default::default() };
        // bl -0x100
        PPCInterpreter_BX(&mut c, 0x4BFF_FF01);
        assert_eq!((c.instruction_pointer, c.spr.LR), (0x0200_0000, 0x0200_0104));
        // blr
        PPCInterpreter_BCLRX(&mut c, 0x4E80_0020);
        assert_eq!(c.instruction_pointer, 0x0200_0104);
        // bdnz +8 with CTR 2 -> taken, CTR 1
        c.spr.CTR = 2;
        PPCInterpreter_BCX(&mut c, 0x4200_0008);
        assert_eq!((c.instruction_pointer, c.spr.CTR), (0x0200_010C, 1));
        // bdnz again: CTR 0 -> falls through
        PPCInterpreter_BCX(&mut c, 0x4200_0008);
        assert_eq!((c.instruction_pointer, c.spr.CTR), (0x0200_0110, 0));
        // bctrl
        c.spr.CTR = 0x0300_0003;
        PPCInterpreter_BCCTR(&mut c, 0x4E80_0421);
        assert_eq!((c.instruction_pointer, c.spr.LR), (0x0300_0000, 0x0200_0114));
    }

    #[test]
    fn mtcrf_mfcr() {
        let mut c = PPCInterpreter_t::default();
        c.gpr[3] = 0x1234_5678;
        // mtcrf 0xFF, r3
        PPCInterpreter_MTCRF(&mut c, 0x7C6F_F120);
        // mfcr r4
        PPCInterpreter_MFCR(&mut c, 0x7C80_0026);
        assert_eq!(c.gpr[4], 0x1234_5678);
    }
}
