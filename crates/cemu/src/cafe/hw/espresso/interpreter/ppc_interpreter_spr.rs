//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterSPR.hpp` and
//! `PPCInterpreterOPC.hpp` (the SPR move instructions).
//!
//! Static members of `PPCInterpreterContainer<ppcItpCtrl>` in Cemu. Cemu's `debug_printf`
//! calls go to [`cemu_log_debug!`](crate::cemu_log_debug).
use super::ppc_interpreter_impl::PpcItpCtrl;
use super::ppc_interpreter_internal::*;
use super::ppc_interpreter_main::{
    PPC_MAIN_THREAD_DEC_CYCLE_START, PPC_MAIN_THREAD_DEC_CYCLE_VALUE,
    ppc_interpreter_get_main_core_cycle_counter, ppc_interpreter_get_xer,
    ppc_interpreter_next_instruction, ppc_interpreter_set_xer,
};
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::{memory_base, memory_get_pointer_from_virtual_offset};
use crate::cemu::logging::cemu_logging::LogType;
use std::sync::atomic::Ordering;

pub const SPR_TBL_WRITE: u32 = 284;
pub const SPR_TBU_WRITE: u32 = 285;

pub const SPR_DBATU_0: u32 = 536;
pub const SPR_DBATU_4: u32 = 568;
pub const SPR_IBATU_0: u32 = 528;
pub const SPR_IBATU_4: u32 = 560;

pub const SPR_DSISR: u32 = 18;
pub const SPR_DAR: u32 = 19;

pub const SPR_SPRG0: u32 = 272;
pub const SPR_SPRG1: u32 = 273;
pub const SPR_SPRG2: u32 = 274;
pub const SPR_SPRG3: u32 = 275;

pub const SPR_HID4: u32 = 1011;
pub const SPR_HID5: u32 = 944;

/// L2 cache control
pub const SPR_L2CR: u32 = 1017;

/// global
pub const SPR_CAR: u32 = 948;
/// global
pub const SPR_BCR: u32 = 949;

/// Which BAT register an SPR number names: `SPR_xBATy_n` are `base + 2n` (+1 for the lower
/// half) for n in 0..4 and `base4 + 2(n-4)` for n in 4..8.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bat {
    DU(usize),
    DL(usize),
    IU(usize),
    IL(usize),
}

fn bat_of(spr: u32) -> Option<Bat> {
    let index = |base: u32, base4: u32| -> Option<(usize, bool)> {
        for (start, first) in [(base, 0_u32), (base4, 4)] {
            let offset = spr.wrapping_sub(start);
            if spr >= start && offset < 8 {
                return Some((
                    first.wrapping_add(offset.wrapping_shr(1)) as usize,
                    (offset & 1) != 0,
                ));
            }
        }
        None
    };
    if let Some((n, lower)) = index(SPR_DBATU_0, SPR_DBATU_4) {
        return Some(if lower { Bat::DL(n) } else { Bat::DU(n) });
    }
    if let Some((n, lower)) = index(SPR_IBATU_0, SPR_IBATU_4) {
        return Some(if lower { Bat::IL(n) } else { Bat::IU(n) });
    }
    None
}

/// `getPVR`
pub const fn getPVR(_h_cpu: &PPCInterpreter_t) -> u32 {
    0x70010101 // guessed
}

/// `setDEC`
fn setDEC(_h_cpu: &mut PPCInterpreter_t, new_value: u32) {
    crate::cemu_log_debug!(LogType::Force, "Set DEC to 0x{:08x}", new_value);
}

/// `setSCR`
fn setSCR(h_cpu: &mut PPCInterpreter_t, mut new_value: u32) {
    let global = unsafe { &mut *h_cpu.global };
    let previous_scr = global.spr_global.scr;
    new_value |= previous_scr & 0x80000000; // this bit always sticks?
    if (previous_scr & 0x80000000) == 0 && (new_value & 0x80000000) != 0 {
        // this bit is used to disable bootrom mapping, but we use it to know when to copy the
        // decrypted ancast image into kernel memory
        crate::cemu_log_debug!(LogType::Force, "SCR MSB set. Unmap bootrom?");
        // hack - clear low memory (where bootrom was mapped/loaded)
        unsafe { std::ptr::write_bytes(memory_base(), 0, 0x4000) };
        // Cemu also makes the lowest page read-only for debugging (VirtualProtect).
    }
    crate::cemu_log_debug!(LogType::Force, "Set SCR to 0x{:08x}", new_value);
    global.spr_global.scr = new_value;
}

/// `setDMAL`: locked cache DMA
fn setDMAL(h_cpu: &mut PPCInterpreter_t, mut new_value: u32) {
    h_cpu.spr_extended.dmaL = new_value;
    // LC DMA
    if (new_value & 0x2) != 0 {
        let mut transfer_length =
            (h_cpu.spr_extended.dmaU & 0x1F).wrapping_shl(2) | (new_value.wrapping_shr(2) & 3);
        let mem_addr = h_cpu.spr_extended.dmaU & 0xFFFFFFE0;
        let mut cache_addr = new_value & 0xFFFFFFE0;
        if transfer_length == 0 {
            transfer_length = 128;
        }
        transfer_length = transfer_length.wrapping_mul(32);
        let is_load = (new_value.wrapping_shr(4) & 1) != 0;
        if cache_addr.wrapping_shr(28) != 0xE {
            crate::cemu_log_debug!(LogType::Force, "LCTransfer: Not a cache address");
            cache_addr = 0;
        } else {
            cache_addr = cache_addr.wrapping_sub(0xE0000000);
        }
        let cache =
            unsafe { memory_base().add(0xE0000000_usize.wrapping_add(cache_addr as usize)) };
        let mem = memory_get_pointer_from_virtual_offset(mem_addr);
        if is_load {
            // memory -> locked cache
            unsafe { std::ptr::copy(mem, cache, transfer_length as usize) };
        } else {
            // locked cache -> memory
            unsafe { std::ptr::copy(cache, mem, transfer_length as usize) };
        }
        new_value &= !2;
        h_cpu.spr_extended.dmaL = new_value;
    }
}

/// `setTBL` / `setTBU`
fn reset_tb(h_cpu: &mut PPCInterpreter_t, new_value: u32) {
    debug_assert!(new_value == 0);
    crate::cemu_log_debug!(LogType::Force, "Reset TB");
    unsafe { (*h_cpu.global).tb = 0 };
}

/// `getSR`
pub fn getSR(h_cpu: &PPCInterpreter_t, index: u32) -> u32 {
    h_cpu.spr_extended.sr[index as usize]
}

/// `setSR`
pub fn setSR(h_cpu: &mut PPCInterpreter_t, index: u32, new_value: u32) {
    h_cpu.spr_extended.sr[index as usize] = new_value;
}

/// `PPCSprSupervisor_set`
pub fn PPCSprSupervisor_set(h_cpu: &mut PPCInterpreter_t, spr: u32, new_value: u32) {
    if let Some(bat) = bat_of(spr) {
        let e = &mut h_cpu.spr_extended;
        match bat {
            Bat::DU(n) => e.dbatU[n] = new_value,
            Bat::DL(n) => e.dbatL[n] = new_value,
            Bat::IU(n) => e.ibatU[n] = new_value,
            Bat::IL(n) => e.ibatL[n] = new_value,
        }
        return;
    }
    match spr {
        SPR_LR => h_cpu.spr.LR = new_value,
        SPR_CTR => h_cpu.spr.CTR = new_value,
        SPR_DEC => setDEC(h_cpu, new_value),
        SPR_XER => ppc_interpreter_set_xer(h_cpu, new_value),
        SPR_UGQR0..=SPR_UGQR7 => h_cpu.spr.UGQR[spr.wrapping_sub(SPR_UGQR0) as usize] = new_value,
        // values above are user mode accessible
        SPR_TBL_WRITE | SPR_TBU_WRITE => reset_tb(h_cpu, new_value),
        SPR_FPECR => h_cpu.spr_extended.fpecr = new_value,
        // HID0/2/4/5, CAR, BCR, L2CR: todo in Cemu (only logged)
        SPR_HID0 | SPR_HID2 | SPR_HID4 | SPR_HID5 | SPR_CAR | SPR_BCR | SPR_L2CR => {
            crate::cemu_log_debug!(LogType::Force, "Set SPR {} to 0x{:08x}", spr, new_value);
        }
        SPR_SRR0 => h_cpu.spr_extended.srr0 = new_value,
        SPR_SRR1 => h_cpu.spr_extended.srr1 = new_value,
        SPR_SPRG0..=SPR_SPRG3 => {
            h_cpu.spr_extended.sprg[spr.wrapping_sub(SPR_SPRG0) as usize] = new_value;
        }
        SPR_SCR => setSCR(h_cpu, new_value),
        SPR_DMAU => h_cpu.spr_extended.dmaU = new_value,
        SPR_DMAL => setDMAL(h_cpu, new_value),
        SPR_SDR1 => h_cpu.spr_extended.sdr1 = new_value,
        // performance monitor: mmcr0, PMC1, PMC2, mmcr1, PMC3, PMC4
        0x3B8 | 0x3B9 | 0x3BA | 0x3BC | 0x3BD | 0x3BE => {
            crate::cemu_log_debug!(
                LogType::Force,
                "Write performance monitor SPR {} 0x{:08x}",
                spr,
                new_value
            );
        }
        _ => {
            crate::cemu_log_debug!(
                LogType::Force,
                "[C{}] Set unhandled SPR 0x{:x} to {:08x} (supervisor mode)",
                h_cpu.spr.UPIR,
                spr,
                new_value
            );
        }
    }
}

/// `PPCSpr_set`
pub fn PPCSpr_set<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, spr: u32, new_value: u32) {
    if C::allowSupervisorMode {
        // todo - check if in supervisor mode or user mode
        PPCSprSupervisor_set(h_cpu, spr, new_value);
        return;
    }
    match spr {
        SPR_LR => h_cpu.spr.LR = new_value,
        SPR_CTR => h_cpu.spr.CTR = new_value,
        SPR_XER => ppc_interpreter_set_xer(h_cpu, new_value),
        SPR_UGQR0..=SPR_UGQR7 => h_cpu.spr.UGQR[spr.wrapping_sub(SPR_UGQR0) as usize] = new_value,
        _ => {
            crate::cemu_log_debug!(
                LogType::Force,
                "[C{}] Set unhandled SPR {} to {:08x}",
                h_cpu.spr.UPIR,
                spr,
                new_value
            );
        }
    }
}

/// `PPCSprSupervisor_get`
pub fn PPCSprSupervisor_get(h_cpu: &mut PPCInterpreter_t, spr: u32) -> u32 {
    if let Some(bat) = bat_of(spr) {
        let e = &h_cpu.spr_extended;
        return match bat {
            Bat::DU(n) => e.dbatU[n],
            Bat::DL(n) => e.dbatL[n],
            Bat::IU(n) => e.ibatU[n],
            Bat::IL(n) => e.ibatL[n],
        };
    }
    match spr {
        SPR_LR => h_cpu.spr.LR,
        SPR_CTR => h_cpu.spr.CTR,
        SPR_XER => ppc_interpreter_get_xer(h_cpu),
        SPR_UPIR => h_cpu.spr.UPIR,
        SPR_UGQR0..=SPR_UGQR7 => h_cpu.spr.UGQR[spr.wrapping_sub(SPR_UGQR0) as usize],
        // above are registers accessible in user mode
        SPR_PVR => getPVR(h_cpu),
        // HID0/1/2/4/5, SCR, CAR, BCR, L2CR: todo in Cemu, read as 0
        SPR_HID0 | SPR_HID1 | SPR_HID2 | SPR_HID4 | SPR_HID5 | SPR_SCR | SPR_CAR | SPR_BCR
        | SPR_L2CR => 0,
        SPR_DAR => h_cpu.spr_extended.dar,
        SPR_DSISR => h_cpu.spr_extended.dsisr,
        SPR_FPECR => h_cpu.spr_extended.fpecr,
        SPR_SPRG0..=SPR_SPRG3 => h_cpu.spr_extended.sprg[spr.wrapping_sub(SPR_SPRG0) as usize],
        _ => {
            crate::cemu_log_debug!(
                LogType::Force,
                "[C{}] Get unhandled SPR {}",
                h_cpu.spr.UPIR,
                spr
            );
            0
        }
    }
}

/// `PPCSpr_get`
pub fn PPCSpr_get<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, spr: u32) -> u32 {
    if C::allowSupervisorMode {
        // todo - check if in supervisor mode or user mode
        return PPCSprSupervisor_get(h_cpu, spr);
    }
    match spr {
        SPR_LR => h_cpu.spr.LR,
        SPR_CTR => h_cpu.spr.CTR,
        SPR_XER => ppc_interpreter_get_xer(h_cpu),
        SPR_DEC => {
            // special handling for DEC register (Cemu: assert_dbg() first)
            debug_assert!(false, "mfspr DEC");
            let passed_cycled = ppc_interpreter_get_main_core_cycle_counter()
                .wrapping_sub(PPC_MAIN_THREAD_DEC_CYCLE_START.load(Ordering::Relaxed));
            let dec_value = PPC_MAIN_THREAD_DEC_CYCLE_VALUE.load(Ordering::Relaxed);
            if passed_cycled >= dec_value {
                0
            } else {
                dec_value.wrapping_sub(passed_cycled) as u32
            }
        }
        SPR_UPIR => h_cpu.spr.UPIR,
        SPR_PVR => {
            debug_assert!(false, "mfspr PVR in user mode");
            0
        }
        SPR_UGQR0..=SPR_UGQR7 => h_cpu.spr.UGQR[spr.wrapping_sub(SPR_UGQR0) as usize],
        _ => {
            crate::cemu_log_debug!(
                LogType::Force,
                "[C{}] Get unhandled SPR {}",
                h_cpu.spr.UPIR,
                spr
            );
            0
        }
    }
}

// PPCInterpreterOPC.hpp

/// `spr = spr1 | (spr2 << 5)` from the XO template
#[inline]
fn spr_of(opcode: u32) -> (usize, u32) {
    let (rD, spr1, spr2) = ppc_opc_templ_xo(opcode);
    (rD, (spr1 as u32) | (spr2 as u32).wrapping_shl(5))
}

pub fn PPCInterpreter_MFSPR<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, spr) = spr_of(opcode);
    // copy SPR
    h_cpu.gpr[rD] = PPCSpr_get::<C>(h_cpu, spr);
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MTSPR<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, spr) = spr_of(opcode);
    let v = h_cpu.gpr[rD];
    PPCSpr_set::<C>(h_cpu, spr, v);
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MFSR<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rD, SR, _rB) = ppc_opc_templ_x(opcode);
    h_cpu.gpr[rD] = getSR(h_cpu, (SR & 0xF) as u32);
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MTSR<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (rS, SR, _rB) = ppc_opc_templ_x(opcode);
    let v = h_cpu.gpr[rS];
    setSR(h_cpu, (SR & 0xF) as u32, v);
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

pub fn PPCInterpreter_MFTB<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    // get SPR ID
    let (rD, spr) = spr_of(opcode);
    // get core cycle counter
    let core_time = C::getTB(h_cpu);
    match spr {
        // TBL
        268 => h_cpu.gpr[rD] = (core_time & 0xFFFFFFFF) as u32,
        // TBU
        269 => h_cpu.gpr[rD] = (core_time.wrapping_shr(32) & 0xFFFFFFFF) as u32,
        _ => debug_assert!(false, "mftb spr {spr}"),
    }
    // next instruction
    ppc_interpreter_next_instruction(h_cpu);
}

/// `PPCInterpreter_TW`. The debugger and GDB stub traps (`DEBUGGER_BP_T_*`) are not ported.
pub fn PPCInterpreter_TW<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let (to, _rA, _rB) = ppc_opc_templ_x(opcode);
    debug_assert!(to == 0);
    if to != 0 {
        ppc_interpreter_next_instruction(h_cpu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::espresso::interpreter::ppc_interpreter_impl::PPCItpCafeOSUsermode as U;

    #[test]
    fn bat_numbers() {
        assert_eq!(bat_of(536), Some(Bat::DU(0)));
        assert_eq!(bat_of(543), Some(Bat::DL(3)));
        assert_eq!(bat_of(575), Some(Bat::DL(7)));
        assert_eq!(bat_of(560), Some(Bat::IU(4)));
        assert_eq!(bat_of(535), Some(Bat::IL(3)));
        assert_eq!(bat_of(544), None);
    }

    #[test]
    fn mtlr_mflr_and_ugqr() {
        let mut c = PPCInterpreter_t::default();
        c.gpr[0] = 0x1234;
        // mtlr r0
        PPCInterpreter_MTSPR::<U>(&mut c, 0x7C08_03A6);
        assert_eq!(c.spr.LR, 0x1234);
        // mflr r3
        PPCInterpreter_MFSPR::<U>(&mut c, 0x7C68_02A6);
        assert_eq!(c.gpr[3], 0x1234);
        // mtspr UGQR2 (898), r0
        PPCInterpreter_MTSPR::<U>(&mut c, 0x7C02_E3A6);
        assert_eq!(c.spr.UGQR[2], 0x1234);
    }
}
