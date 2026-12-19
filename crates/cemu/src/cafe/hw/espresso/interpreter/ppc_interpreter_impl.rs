//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterImpl.cpp`.
//!
//! Cemu instantiates `PPCInterpreterContainer<ppcItpCtrl>` with two memory interfaces:
//! `PPCItpCafeOSUsermode` (HLE: linear memory, user mode) and `PPCItpSupervisorWithMMU` (LLE:
//! BAT / page table translation). The port makes `ppcItpCtrl` the trait [`PpcItpCtrl`]; the
//! container's members are generic functions over it.
use super::ppc_interpreter_helper::{convert_to_double_no_ftz, convert_to_single_no_ftz};
use super::ppc_interpreter_internal::{MSR_DR, MSR_IR, get_msr_bit};
use super::ppc_interpreter_main::ppc_interpreter_get_main_core_cycle_counter;
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::memory_base;
use crate::cemu::logging::cemu_logging::LogType;
use std::sync::atomic::{AtomicU32, Ordering};

/// Raw big-endian access at `memory_base + addr`.
#[inline]
fn read_be32(addr: u32) -> u32 {
    u32::from_be(unsafe { memory_base().add(addr as usize).cast::<u32>().read_unaligned() })
}

#[inline]
fn write_be32(addr: u32, v: u32) {
    unsafe { memory_base().add(addr as usize).cast::<u32>().write_unaligned(v.to_be()) };
}

#[inline]
fn read_be16(addr: u32) -> u16 {
    u16::from_be(unsafe { memory_base().add(addr as usize).cast::<u16>().read_unaligned() })
}

#[inline]
fn write_be16(addr: u32, v: u16) {
    unsafe { memory_base().add(addr as usize).cast::<u16>().write_unaligned(v.to_be()) };
}

#[inline]
fn read_be64(addr: u32) -> u64 {
    u64::from_be(unsafe { memory_base().add(addr as usize).cast::<u64>().read_unaligned() })
}

#[inline]
fn write_be64(addr: u32, v: u64) {
    unsafe { memory_base().add(addr as usize).cast::<u64>().write_unaligned(v.to_be()) };
}

#[inline]
fn read_u8(addr: u32) -> u8 {
    unsafe { memory_base().add(addr as usize).read() }
}

#[inline]
fn write_u8(addr: u32, v: u8) {
    unsafe { memory_base().add(addr as usize).write(v) };
}

/// `ppcItpCtrl`: the memory interface a `PPCInterpreterContainer` is instantiated with.
pub trait PpcItpCtrl {
    const allowSupervisorMode: bool;
    const allowDSI: bool;

    fn memory_readCodeU32(h_cpu: &mut PPCInterpreter_t, address: u32) -> u32;

    fn ppcMem_writeDataDouble(h_cpu: &mut PPCInterpreter_t, address: u32, vf: f64);
    fn ppcMem_writeDataU64(h_cpu: &mut PPCInterpreter_t, address: u32, v: u64);
    fn ppcMem_writeDataU32(h_cpu: &mut PPCInterpreter_t, address: u32, v: u32);
    fn ppcMem_writeDataU16(h_cpu: &mut PPCInterpreter_t, address: u32, v: u16);
    fn ppcMem_writeDataU8(h_cpu: &mut PPCInterpreter_t, address: u32, v: u8);

    fn ppcMem_readDataDouble(h_cpu: &mut PPCInterpreter_t, address: u32) -> f64;
    fn ppcMem_readDataFloat(h_cpu: &mut PPCInterpreter_t, address: u32) -> f32;
    fn ppcMem_readDataU64(h_cpu: &mut PPCInterpreter_t, address: u32) -> u64;
    fn ppcMem_readDataU32(h_cpu: &mut PPCInterpreter_t, address: u32) -> u32;
    fn ppcMem_readDataU16(h_cpu: &mut PPCInterpreter_t, address: u32) -> u16;
    fn ppcMem_readDataU8(h_cpu: &mut PPCInterpreter_t, address: u32) -> u8;

    /// Untranslated: Cemu reads `memory_base + addr` in both interfaces.
    #[inline]
    fn ppcMem_readDataFloatEx(_h_cpu: &mut PPCInterpreter_t, addr: u32) -> u64 {
        convert_to_double_no_ftz(read_be32(addr))
    }

    /// Untranslated: Cemu writes `memory_base + addr` in both interfaces.
    #[inline]
    fn ppcMem_writeDataFloatEx(_h_cpu: &mut PPCInterpreter_t, addr: u32, value: u64) {
        write_be32(addr, convert_to_single_no_ftz(value));
    }

    fn getTB(h_cpu: &mut PPCInterpreter_t) -> u64;

    /// `ppcMem_translateVirtualDataToPhysicalAddr`. Only `PPCItpSupervisorWithMMU` has it in
    /// Cemu, and only code under `if constexpr(ppcItpCtrl::allowSupervisorMode)` calls it.
    #[inline]
    fn translate_data_addr(_h_cpu: &mut PPCInterpreter_t, v_addr: u32) -> u32 {
        v_addr
    }
}

/// `class PPCItpCafeOSUsermode`
pub struct PPCItpCafeOSUsermode;

impl PpcItpCtrl for PPCItpCafeOSUsermode {
    const allowSupervisorMode: bool = false;
    const allowDSI: bool = false;

    #[inline]
    fn memory_readCodeU32(_h_cpu: &mut PPCInterpreter_t, address: u32) -> u32 {
        read_be32(address)
    }

    #[inline]
    fn ppcMem_writeDataDouble(_h_cpu: &mut PPCInterpreter_t, address: u32, vf: f64) {
        write_be64(address, vf.to_bits());
    }

    #[inline]
    fn ppcMem_writeDataU64(_h_cpu: &mut PPCInterpreter_t, address: u32, v: u64) {
        write_be64(address, v);
    }

    #[inline]
    fn ppcMem_writeDataU32(_h_cpu: &mut PPCInterpreter_t, address: u32, v: u32) {
        write_be32(address, v);
    }

    #[inline]
    fn ppcMem_writeDataU16(_h_cpu: &mut PPCInterpreter_t, address: u32, v: u16) {
        write_be16(address, v);
    }

    #[inline]
    fn ppcMem_writeDataU8(_h_cpu: &mut PPCInterpreter_t, address: u32, v: u8) {
        write_u8(address, v);
    }

    #[inline]
    fn ppcMem_readDataDouble(_h_cpu: &mut PPCInterpreter_t, address: u32) -> f64 {
        f64::from_bits(read_be64(address))
    }

    #[inline]
    fn ppcMem_readDataFloat(_h_cpu: &mut PPCInterpreter_t, address: u32) -> f32 {
        f32::from_bits(read_be32(address))
    }

    #[inline]
    fn ppcMem_readDataU64(_h_cpu: &mut PPCInterpreter_t, address: u32) -> u64 {
        read_be64(address)
    }

    #[inline]
    fn ppcMem_readDataU32(_h_cpu: &mut PPCInterpreter_t, address: u32) -> u32 {
        read_be32(address)
    }

    #[inline]
    fn ppcMem_readDataU16(_h_cpu: &mut PPCInterpreter_t, address: u32) -> u16 {
        read_be16(address)
    }

    #[inline]
    fn ppcMem_readDataU8(_h_cpu: &mut PPCInterpreter_t, address: u32) -> u8 {
        read_u8(address)
    }

    #[inline]
    fn getTB(_h_cpu: &mut PPCInterpreter_t) -> u64 {
        ppc_interpreter_get_main_core_cycle_counter()
    }
}

/// `debug_lastTranslatedHit`
pub static DEBUG_LAST_TRANSLATED_HIT: AtomicU32 = AtomicU32::new(0);

/// `generateDSIException`
pub fn generate_dsi_exception(h_cpu: &mut PPCInterpreter_t, data_address: u32) {
    // todo - check if we are already inside an interrupt handler (in which case the DSI
    // exception is queued and not executed immediately?)

    // set flag to cancel current instruction
    h_cpu.memory_exception = true;

    h_cpu.spr_extended.srr0 = h_cpu.instruction_pointer;
    h_cpu.spr_extended.srr1 = h_cpu.spr_extended.msr & 0x87C0FFFF;

    h_cpu.spr_extended.dar = data_address;

    h_cpu.spr_extended.msr &= !0x04EF36;

    h_cpu.instruction_pointer = 0xFFF00300;

    // set if no TLB/BAT match found
    let dsisr = 1_u32.wrapping_shl(30);

    h_cpu.spr_extended.dsisr = dsisr;
}

/// The BAT lookup shared by data and code translation. `Some(physical)` on a match.
fn translate_bat(bat_u: &[u32; 8], bat_l: &[u32; 8], v_addr: u32) -> Option<u32> {
    // how to determine if BAT is valid:
    // BAT_entry_valid = (Vs & ~MSR[PR]) | (Vp & MSR[PR]) (The entry has separate enable flags
    // for usermode and supervisor mode)
    for i in 0..8 {
        // upper
        let bat_u = bat_u[i];
        let BEPI = (bat_u.wrapping_shr(17) & 0x7FFF).wrapping_shl(17);
        let Vs = bat_u.wrapping_shr(1) & 1;
        let mut BL = ((bat_u.wrapping_shr(2) & 0x7FF) ^ 0x7FF).wrapping_shl(17);
        BL |= 0xF0000000;
        if Vs == 0 {
            continue; // todo - check if in supervisor/usermode
        }
        // lower
        let bat_l = bat_l[i];
        let BRPN = (bat_l.wrapping_shr(17) & 0x7FFF).wrapping_shl(17);

        // check for match
        if (v_addr & BL) == BEPI {
            // match
            let v_addr = (v_addr & !BL) | (BRPN & BL);
            DEBUG_LAST_TRANSLATED_HIT.store(v_addr, Ordering::Relaxed);
            return Some(v_addr);
        }
    }
    None
}

/// `class PPCItpSupervisorWithMMU`
pub struct PPCItpSupervisorWithMMU;

impl PPCItpSupervisorWithMMU {
    /// `ppcMem_translateVirtualDataToPhysicalAddr`
    pub fn ppcMem_translateVirtualDataToPhysicalAddr(
        h_cpu: &mut PPCInterpreter_t,
        mut v_addr: u32,
    ) -> u32 {
        // check if address translation is disabled for data accesses
        if !get_msr_bit(h_cpu, MSR_DR) {
            return v_addr;
        }

        debug_assert!(!h_cpu.memory_exception, "should not be set anymore");

        let (dbat_u, dbat_l) = (h_cpu.spr_extended.dbatU, h_cpu.spr_extended.dbatL);
        if let Some(p_addr) = translate_bat(&dbat_u, &dbat_l, v_addr) {
            return p_addr;
        }

        // no match
        DEBUG_LAST_TRANSLATED_HIT.store(0xFFFFFFFF, Ordering::Relaxed);

        // find segment
        let segment_index = v_addr.wrapping_shr(28);
        let page_index = v_addr.wrapping_shr(17) & 0x7FF; // for 128KB pages
        let sr_value = h_cpu.spr_extended.sr[segment_index as usize];
        let sr_vsid = sr_value & 0xFFFFFF;

        // look up in page table
        let mut lookup_hash = (sr_vsid ^ page_index) & 0x7FFFF;

        let page_table_addr = h_cpu.spr_extended.sdr1 & 0xFFFF0000;
        let page_table_mask = h_cpu.spr_extended.sdr1 & 0x1FF;

        for ch in 0..2_u32 {
            let pteg_select_low = lookup_hash & 0x3FF;
            let mask_or = lookup_hash.wrapping_shr(10) & page_table_mask;

            let mut pteg = (page_table_addr | mask_or.wrapping_shl(16))
                .wrapping_add(pteg_select_low.wrapping_mul(64));
            for _ in 0..8 {
                let w0 = read_be32(pteg);
                let w1 = read_be32(pteg.wrapping_add(4));
                pteg = pteg.wrapping_add(8);
                if (w0 & 0x80000000) == 0 {
                    continue; // entry not valid
                }

                let ab_page_index = w0 & 0x3F;
                let h = w0.wrapping_shr(6) & 1;
                let pteg_vsid = w0.wrapping_shr(7) & 0xFFFFFF;

                if ab_page_index == page_index.wrapping_shr(5) && pteg_vsid == sr_vsid && h == ch {
                    debug_assert!(ch != 1);
                    // match
                    let pteg_physical_page = w1.wrapping_shr(12) & 0xFFFFF;
                    // replace page (128KB)
                    v_addr = (v_addr & !0xFFFE0000) | pteg_physical_page.wrapping_shl(12);
                    return v_addr;
                }
            }
            // calculate hash 2
            lookup_hash = !lookup_hash;
        }

        crate::cemu_log_debug!(
            LogType::Force,
            "DSI exception at 0x{:08x} DataAddress {:08x}",
            h_cpu.instruction_pointer,
            v_addr
        );

        generate_dsi_exception(h_cpu, v_addr);

        v_addr
    }

    /// `ppcMem_translateVirtualCodeToPhysicalAddr`
    pub fn ppcMem_translateVirtualCodeToPhysicalAddr(
        h_cpu: &mut PPCInterpreter_t,
        v_addr: u32,
    ) -> u32 {
        // check if address translation is disabled for instruction accesses
        if !get_msr_bit(h_cpu, MSR_IR) {
            return v_addr;
        }
        let (ibat_u, ibat_l) = (h_cpu.spr_extended.ibatU, h_cpu.spr_extended.ibatL);
        if let Some(p_addr) = translate_bat(&ibat_u, &ibat_l, v_addr) {
            return p_addr;
        }
        // Cemu: assert_dbg(). no match; todo - throw exception if translation is enabled?
        debug_assert!(false, "no IBAT match for {v_addr:08x}");
        v_addr
    }

    /// `ppcMem_getDataPtr`, as a guest physical address.
    #[inline]
    fn ppcMem_getDataAddr(h_cpu: &mut PPCInterpreter_t, v_addr: u32) -> u32 {
        Self::ppcMem_translateVirtualDataToPhysicalAddr(h_cpu, v_addr)
    }
}

impl PpcItpCtrl for PPCItpSupervisorWithMMU {
    const allowSupervisorMode: bool = true;
    const allowDSI: bool = true;

    fn memory_readCodeU32(h_cpu: &mut PPCInterpreter_t, address: u32) -> u32 {
        read_be32(Self::ppcMem_translateVirtualCodeToPhysicalAddr(h_cpu, address))
    }

    fn ppcMem_writeDataDouble(h_cpu: &mut PPCInterpreter_t, address: u32, vf: f64) {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        write_be64(p, vf.to_bits());
    }

    fn ppcMem_writeDataU64(h_cpu: &mut PPCInterpreter_t, address: u32, v: u64) {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        write_be64(p, v);
    }

    fn ppcMem_writeDataU32(h_cpu: &mut PPCInterpreter_t, address: u32, v: u32) {
        let p_addr = Self::ppcMem_translateVirtualDataToPhysicalAddr(h_cpu, address);
        if h_cpu.memory_exception {
            return;
        }
        if (0x0c000000..0x0d100000).contains(&p_addr) {
            unimplemented!("MMIO write u32 {p_addr:08x}");
        }
        write_be32(p_addr, v);
    }

    fn ppcMem_writeDataU16(h_cpu: &mut PPCInterpreter_t, address: u32, v: u16) {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        write_be16(p, v);
    }

    fn ppcMem_writeDataU8(h_cpu: &mut PPCInterpreter_t, address: u32, v: u8) {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        write_u8(p, v);
    }

    fn ppcMem_readDataDouble(h_cpu: &mut PPCInterpreter_t, address: u32) -> f64 {
        // Cemu translates `address` and then reads the 8 bytes at the translated pointer.
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        f64::from_bits(read_be64(p))
    }

    fn ppcMem_readDataFloat(h_cpu: &mut PPCInterpreter_t, address: u32) -> f32 {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        f32::from_bits(read_be32(p))
    }

    fn ppcMem_readDataU64(h_cpu: &mut PPCInterpreter_t, address: u32) -> u64 {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        read_be64(p)
    }

    fn ppcMem_readDataU32(h_cpu: &mut PPCInterpreter_t, address: u32) -> u32 {
        let p_addr = Self::ppcMem_translateVirtualDataToPhysicalAddr(h_cpu, address);
        if h_cpu.memory_exception {
            return 0;
        }
        if (0x01FFF000..0x02000000).contains(&p_addr) {
            crate::cemu_log_debug!(
                LogType::Force,
                "Access u32 boot param block 0x{:08x} (org {:08x}) IP {:08x}",
                p_addr,
                address,
                h_cpu.instruction_pointer
            );
        }
        if (0xFFEB73B0..0xFFEB77BC).contains(&p_addr) {
            crate::cemu_log_debug!(
                LogType::Force,
                "Access cached u32 boot param block 0x{:08x} (org {:08x}) IP {:08x}",
                p_addr,
                address,
                h_cpu.instruction_pointer
            );
        }
        if (0x0c000000..0x0d100000).contains(&p_addr) {
            unimplemented!("MMIO read u32 {p_addr:08x}");
        }
        read_be32(p_addr)
    }

    fn ppcMem_readDataU16(h_cpu: &mut PPCInterpreter_t, address: u32) -> u16 {
        let p = Self::ppcMem_getDataAddr(h_cpu, address);
        read_be16(p)
    }

    fn ppcMem_readDataU8(h_cpu: &mut PPCInterpreter_t, address: u32) -> u8 {
        let p_addr = Self::ppcMem_translateVirtualDataToPhysicalAddr(h_cpu, address);
        if (0x0c000000..0x0d100000).contains(&p_addr) {
            unimplemented!("MMIO read u8 {p_addr:08x}");
        }
        read_u8(p_addr)
    }

    fn getTB(h_cpu: &mut PPCInterpreter_t) -> u64 {
        unsafe { (*h_cpu.global).tb.wrapping_div(20) }
    }

    fn translate_data_addr(h_cpu: &mut PPCInterpreter_t, v_addr: u32) -> u32 {
        Self::ppcMem_translateVirtualDataToPhysicalAddr(h_cpu, v_addr)
    }
}

// `PPCInterpreterContainer<ppcItpCtrl>::executeInstruction`

use super::ppc_interpreter_alu::*;
use super::ppc_interpreter_fpu::*;
use super::ppc_interpreter_helper::ppc_get_bits;
use super::ppc_interpreter_hle::ppc_interpreter_virtual_hle;
use super::ppc_interpreter_load_store::*;
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use super::ppc_interpreter_opc::*;
use super::ppc_interpreter_ps::*;
use super::ppc_interpreter_spr::*;

/// `cemu_assert_unimplemented()` after an unknown opcode. A no-op in Cemu release builds.
#[inline]
fn unknown_opcode() {}

/// `PPCInterpreterContainer<ppcItpCtrl>::executeInstruction`
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
pub fn execute_instruction<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t) {
    if C::allowSupervisorMode {
        let global = unsafe { &mut *h_cpu.global };
        global.tb = global.tb.wrapping_add(1);
    }

    let opcode = C::memory_readCodeU32(h_cpu, h_cpu.instruction_pointer);

    match opcode.wrapping_shr(26) {
        0 => {
            cemu_log_debug!(LogType::Force, "ZERO[NOP] | 0x{:08X}", h_cpu.instruction_pointer);
            h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
        }
        // virtual HLE
        1 => ppc_interpreter_virtual_hle(h_cpu, opcode),
        3 => {
            cemu_log_debug!(
                LogType::Force,
                "Unsupported TWI instruction executed at {:08x}",
                h_cpu.instruction_pointer
            );
            ppc_interpreter_next_instruction(h_cpu);
        }
        4 => match ppc_get_bits(opcode, 30, 5) {
            // subcategory compare
            0 => match ppc_get_bits(opcode, 25, 5) {
                // Sonic All Stars Racing
                0 => PPCInterpreter_PS_CMPU0(h_cpu, opcode),
                1 => PPCInterpreter_PS_CMPO0(h_cpu, opcode),
                // Assassin's Creed 3, Sonic All Stars Racing
                2 => PPCInterpreter_PS_CMPU1(h_cpu, opcode),
                x => {
                    cemu_log_debug!(
                        LogType::Force,
                        "Unknown execute {:04x} as [4->0] at {:08x}",
                        x,
                        h_cpu.instruction_pointer
                    );
                    unknown_opcode();
                    h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
                }
            },
            6 => PPCInterpreter_PSQ_LX::<C>(h_cpu, opcode),
            7 => PPCInterpreter_PSQ_STX::<C>(h_cpu, opcode),
            8 => match ppc_get_bits(opcode, 25, 5) {
                1 => PPCInterpreter_PS_NEG(h_cpu, opcode),
                2 => PPCInterpreter_PS_MR(h_cpu, opcode),
                4 => PPCInterpreter_PS_NABS(h_cpu, opcode),
                8 => PPCInterpreter_PS_ABS(h_cpu, opcode),
                x => {
                    cemu_log_debug!(
                        LogType::Force,
                        "Unknown execute {:04x} as [4->8] at {:08x}",
                        x,
                        h_cpu.instruction_pointer
                    );
                    unknown_opcode();
                    h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
                }
            },
            10 => PPCInterpreter_PS_SUM0(h_cpu, opcode),
            11 => PPCInterpreter_PS_SUM1(h_cpu, opcode),
            12 => PPCInterpreter_PS_MULS0(h_cpu, opcode),
            13 => PPCInterpreter_PS_MULS1(h_cpu, opcode),
            14 => PPCInterpreter_PS_MADDS0(h_cpu, opcode),
            15 => PPCInterpreter_PS_MADDS1(h_cpu, opcode),
            // sub category - merge
            16 => match ppc_get_bits(opcode, 25, 5) {
                16 => PPCInterpreter_PS_MERGE00(h_cpu, opcode),
                17 => PPCInterpreter_PS_MERGE01(h_cpu, opcode),
                18 => PPCInterpreter_PS_MERGE10(h_cpu, opcode),
                19 => PPCInterpreter_PS_MERGE11(h_cpu, opcode),
                x => {
                    cemu_log_debug!(
                        LogType::Force,
                        "Unknown execute {:04x} as [4->16] at {:08x}",
                        x,
                        h_cpu.instruction_pointer
                    );
                    unknown_opcode();
                    h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
                }
            },
            18 => PPCInterpreter_PS_DIV(h_cpu, opcode),
            20 => PPCInterpreter_PS_SUB(h_cpu, opcode),
            21 => PPCInterpreter_PS_ADD(h_cpu, opcode),
            22 => PPCInterpreter_DCBZL(h_cpu, opcode),
            23 => PPCInterpreter_PS_SEL(h_cpu, opcode),
            24 => PPCInterpreter_PS_RES(h_cpu, opcode),
            25 => PPCInterpreter_PS_MUL(h_cpu, opcode),
            // sub category with only one entry - RSQRTE
            26 => PPCInterpreter_PS_RSQRTE(h_cpu, opcode),
            28 => PPCInterpreter_PS_MSUB(h_cpu, opcode),
            29 => PPCInterpreter_PS_MADD(h_cpu, opcode),
            30 => PPCInterpreter_PS_NMSUB(h_cpu, opcode),
            31 => PPCInterpreter_PS_NMADD(h_cpu, opcode),
            x => {
                cemu_log_debug!(
                    LogType::Force,
                    "Unknown execute {:04x} as [4] at {:08x}",
                    x,
                    h_cpu.instruction_pointer
                );
                unknown_opcode();
                h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
            }
        },
        7 => PPCInterpreter_MULLI(h_cpu, opcode),
        8 => PPCInterpreter_SUBFIC(h_cpu, opcode),
        10 => PPCInterpreter_CMPLI(h_cpu, opcode),
        11 => PPCInterpreter_CMPI(h_cpu, opcode),
        12 => PPCInterpreter_ADDIC(h_cpu, opcode),
        13 => PPCInterpreter_ADDIC_(h_cpu, opcode),
        14 => PPCInterpreter_ADDI(h_cpu, opcode),
        15 => PPCInterpreter_ADDIS(h_cpu, opcode),
        16 => PPCInterpreter_BCX(h_cpu, opcode),
        17 => {
            if ppc_get_bits(opcode, 30, 1) == 1 {
                PPCInterpreter_SC(h_cpu, opcode);
            } else {
                cemu_log_debug!(LogType::Force, "Unsupported Opcode [0x17 --> 0x0]");
                unknown_opcode();
                h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
            }
        }
        18 => PPCInterpreter_BX(h_cpu, opcode),
        // opcode category
        19 => match ppc_get_bits(opcode, 30, 10) {
            0 => PPCInterpreter_MCRF(h_cpu, opcode),
            16 => PPCInterpreter_BCLRX(h_cpu, opcode),
            33 => PPCInterpreter_CRNOR(h_cpu, opcode),
            50 => PPCInterpreter_RFI(h_cpu, opcode),
            129 => PPCInterpreter_CRANDC(h_cpu, opcode),
            150 => PPCInterpreter_ISYNC(h_cpu, opcode),
            193 => PPCInterpreter_CRXOR(h_cpu, opcode),
            225 => PPCInterpreter_CRNAND(h_cpu, opcode),
            257 => PPCInterpreter_CRAND(h_cpu, opcode),
            289 => PPCInterpreter_CREQV(h_cpu, opcode),
            417 => PPCInterpreter_CRORC(h_cpu, opcode),
            449 => PPCInterpreter_CROR(h_cpu, opcode),
            528 => PPCInterpreter_BCCTR(h_cpu, opcode),
            x => {
                cemu_log_debug!(
                    LogType::Force,
                    "Unknown execute {:04x} as [19] at {:08x}\n",
                    x,
                    h_cpu.instruction_pointer
                );
                unknown_opcode();
                h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
            }
        },
        20 => PPCInterpreter_RLWIMI(h_cpu, opcode),
        21 => PPCInterpreter_RLWINM(h_cpu, opcode),
        23 => PPCInterpreter_RLWNM(h_cpu, opcode),
        24 => PPCInterpreter_ORI(h_cpu, opcode),
        25 => PPCInterpreter_ORIS(h_cpu, opcode),
        26 => PPCInterpreter_XORI(h_cpu, opcode),
        27 => PPCInterpreter_XORIS(h_cpu, opcode),
        28 => PPCInterpreter_ANDI_(h_cpu, opcode),
        29 => PPCInterpreter_ANDIS_(h_cpu, opcode),
        // opcode category
        31 => execute_category_31::<C>(h_cpu, opcode),
        32 => PPCInterpreter_LWZ::<C>(h_cpu, opcode),
        33 => PPCInterpreter_LWZU::<C>(h_cpu, opcode),
        34 => PPCInterpreter_LBZ::<C>(h_cpu, opcode),
        35 => PPCInterpreter_LBZU::<C>(h_cpu, opcode),
        36 => PPCInterpreter_STW::<C>(h_cpu, opcode),
        37 => PPCInterpreter_STWU::<C>(h_cpu, opcode),
        38 => PPCInterpreter_STB::<C>(h_cpu, opcode),
        39 => PPCInterpreter_STBU::<C>(h_cpu, opcode),
        40 => PPCInterpreter_LHZ::<C>(h_cpu, opcode),
        41 => PPCInterpreter_LHZU::<C>(h_cpu, opcode),
        42 => PPCInterpreter_LHA::<C>(h_cpu, opcode),
        43 => PPCInterpreter_LHAU::<C>(h_cpu, opcode),
        44 => PPCInterpreter_STH::<C>(h_cpu, opcode),
        45 => PPCInterpreter_STHU::<C>(h_cpu, opcode),
        46 => PPCInterpreter_LMW::<C>(h_cpu, opcode),
        47 => PPCInterpreter_STMW::<C>(h_cpu, opcode),
        48 => PPCInterpreter_LFS::<C>(h_cpu, opcode),
        49 => PPCInterpreter_LFSU::<C>(h_cpu, opcode),
        50 => PPCInterpreter_LFD::<C>(h_cpu, opcode),
        51 => PPCInterpreter_LFDU::<C>(h_cpu, opcode),
        52 => PPCInterpreter_STFS::<C>(h_cpu, opcode),
        53 => PPCInterpreter_STFSU::<C>(h_cpu, opcode),
        54 => PPCInterpreter_STFD::<C>(h_cpu, opcode),
        55 => PPCInterpreter_STFDU::<C>(h_cpu, opcode),
        56 => PPCInterpreter_PSQ_L::<C>(h_cpu, opcode),
        57 => PPCInterpreter_PSQ_LU::<C>(h_cpu, opcode),
        // opcode category
        59 => match ppc_get_bits(opcode, 30, 5) {
            18 => PPCInterpreter_FDIVS(h_cpu, opcode),
            20 => PPCInterpreter_FSUBS(h_cpu, opcode),
            21 => PPCInterpreter_FADDS(h_cpu, opcode),
            24 => PPCInterpreter_FRES(h_cpu, opcode),
            25 => PPCInterpreter_FMULS(h_cpu, opcode),
            28 => PPCInterpreter_FMSUBS(h_cpu, opcode),
            29 => PPCInterpreter_FMADDS(h_cpu, opcode),
            30 => PPCInterpreter_FNMSUBS(h_cpu, opcode),
            31 => PPCInterpreter_FNMADDS(h_cpu, opcode),
            _ => {
                cemu_log_debug!(
                    LogType::Force,
                    "Unknown execute {:04x} as [59] at {:08x}\n",
                    ppc_get_bits(opcode, 30, 10),
                    h_cpu.instruction_pointer
                );
                unknown_opcode();
                h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
            }
        },
        60 => PPCInterpreter_PSQ_ST::<C>(h_cpu, opcode),
        61 => PPCInterpreter_PSQ_STU::<C>(h_cpu, opcode),
        // opcode category
        63 => match ppc_get_bits(opcode, 30, 5) {
            0 => PPCInterpreter_FCMPU(h_cpu, opcode),
            12 => PPCInterpreter_FRSP(h_cpu, opcode),
            15 => PPCInterpreter_FCTIWZ(h_cpu, opcode),
            18 => PPCInterpreter_FDIV(h_cpu, opcode),
            20 => PPCInterpreter_FSUB(h_cpu, opcode),
            21 => PPCInterpreter_FADD(h_cpu, opcode),
            23 => PPCInterpreter_FSEL(h_cpu, opcode),
            25 => PPCInterpreter_FMUL(h_cpu, opcode),
            26 => PPCInterpreter_FRSQRTE(h_cpu, opcode),
            28 => PPCInterpreter_FMSUB(h_cpu, opcode),
            29 => PPCInterpreter_FMADD(h_cpu, opcode),
            30 => PPCInterpreter_FNMSUB(h_cpu, opcode),
            31 => PPCInterpreter_FNMADD(h_cpu, opcode),
            _ => match ppc_get_bits(opcode, 30, 10) {
                14 => PPCInterpreter_FCTIW(h_cpu, opcode),
                32 => PPCInterpreter_FCMPO(h_cpu, opcode),
                38 => PPCInterpreter_MTFSB1X(h_cpu, opcode),
                40 => PPCInterpreter_FNEG(h_cpu, opcode),
                72 => PPCInterpreter_FMR(h_cpu, opcode),
                // Darksiders 2
                136 => PPCInterpreter_FNABS(h_cpu, opcode),
                264 => PPCInterpreter_FABS(h_cpu, opcode),
                583 => PPCInterpreter_MFFS(h_cpu, opcode),
                711 => PPCInterpreter_MTFSF(h_cpu, opcode),
                x => {
                    cemu_log_debug!(
                        LogType::Force,
                        "Unknown execute {:04x} as [63] at {:08x}\n",
                        x,
                        h_cpu.instruction_pointer
                    );
                    unknown_opcode();
                    ppc_interpreter_next_instruction(h_cpu);
                }
            },
        },
        _ => {
            // Cemu leaves the instruction pointer alone here
            cemu_log_debug!(
                LogType::Force,
                "Unknown execute {:04x} at {:08x}\n",
                ppc_get_bits(opcode, 5, 6),
                h_cpu.instruction_pointer
            );
            unknown_opcode();
        }
    }
}

/// `case 31` of `executeInstruction`, split out only to keep the function readable.
#[inline]
#[allow(clippy::too_many_lines)]
fn execute_category_31<C: PpcItpCtrl>(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    match ppc_get_bits(opcode, 30, 10) {
        0 => PPCInterpreter_CMP(h_cpu, opcode),
        4 => PPCInterpreter_TW::<C>(h_cpu, opcode),
        8 => PPCInterpreter_SUBFC(h_cpu, opcode),
        10 => PPCInterpreter_ADDC(h_cpu, opcode),
        11 => PPCInterpreter_MULHWU_(h_cpu, opcode),
        19 => PPCInterpreter_MFCR(h_cpu, opcode),
        20 => PPCInterpreter_LWARX::<C>(h_cpu, opcode),
        23 => PPCInterpreter_LWZX::<C>(h_cpu, opcode),
        24 => PPCInterpreter_SLWX(h_cpu, opcode),
        26 => PPCInterpreter_CNTLZW(h_cpu, opcode),
        28 => PPCInterpreter_ANDX(h_cpu, opcode),
        32 => PPCInterpreter_CMPL(h_cpu, opcode),
        40 => PPCInterpreter_SUBF(h_cpu, opcode),
        54 => PPCInterpreter_DCBST(h_cpu, opcode),
        55 => PPCInterpreter_LWZXU::<C>(h_cpu, opcode),
        60 => PPCInterpreter_ANDCX(h_cpu, opcode),
        75 => PPCInterpreter_MULHW_(h_cpu, opcode),
        83 => PPCInterpreter_MFMSR(h_cpu, opcode),
        86 => PPCInterpreter_DCBF(h_cpu, opcode),
        87 => PPCInterpreter_LBZX::<C>(h_cpu, opcode),
        104 => PPCInterpreter_NEG(h_cpu, opcode),
        // Sonic Lost World
        119 => PPCInterpreter_LBZXU::<C>(h_cpu, opcode),
        124 => PPCInterpreter_NORX(h_cpu, opcode),
        136 => PPCInterpreter_SUBFE(h_cpu, opcode),
        138 => PPCInterpreter_ADDE(h_cpu, opcode),
        144 => PPCInterpreter_MTCRF(h_cpu, opcode),
        146 => PPCInterpreter_MTMSR(h_cpu, opcode),
        150 => PPCInterpreter_STWCX::<C>(h_cpu, opcode),
        151 => PPCInterpreter_STWX::<C>(h_cpu, opcode),
        183 => PPCInterpreter_STWUX::<C>(h_cpu, opcode),
        200 => PPCInterpreter_SUBFZE(h_cpu, opcode),
        202 => PPCInterpreter_ADDZE(h_cpu, opcode),
        210 => PPCInterpreter_MTSR::<C>(h_cpu, opcode),
        215 => PPCInterpreter_STBX::<C>(h_cpu, opcode),
        // Trine 2
        232 => PPCInterpreter_SUBFME(h_cpu, opcode),
        234 => PPCInterpreter_ADDME(h_cpu, opcode),
        235 => PPCInterpreter_MULLW(h_cpu, opcode),
        247 => PPCInterpreter_STBUX::<C>(h_cpu, opcode),
        266 => PPCInterpreter_ADD(h_cpu, opcode),
        278 => PPCInterpreter_DCBT(h_cpu, opcode),
        279 => PPCInterpreter_LHZX::<C>(h_cpu, opcode),
        284 => PPCInterpreter_EQV(h_cpu, opcode),
        306 => PPCInterpreter_TLBIE(h_cpu, opcode),
        // Wii U Menu v177 (US)
        311 => PPCInterpreter_LHZUX::<C>(h_cpu, opcode),
        316 => PPCInterpreter_XOR(h_cpu, opcode),
        339 => PPCInterpreter_MFSPR::<C>(h_cpu, opcode),
        343 => PPCInterpreter_LHAX::<C>(h_cpu, opcode),
        371 => PPCInterpreter_MFTB::<C>(h_cpu, opcode),
        // Wii U Menu v177 (US)
        375 => PPCInterpreter_LHAUX::<C>(h_cpu, opcode),
        407 => PPCInterpreter_STHX::<C>(h_cpu, opcode),
        412 => PPCInterpreter_ORC(h_cpu, opcode),
        439 => PPCInterpreter_STHUX::<C>(h_cpu, opcode),
        444 => PPCInterpreter_OR(h_cpu, opcode),
        459 => PPCInterpreter_DIVWU(h_cpu, opcode),
        467 => PPCInterpreter_MTSPR::<C>(h_cpu, opcode),
        470 => PPCInterpreter_DCBI(h_cpu, opcode),
        476 => PPCInterpreter_NANDX(h_cpu, opcode),
        491 => PPCInterpreter_DIVW(h_cpu, opcode),
        512 => PPCInterpreter_MCRXR(h_cpu, opcode),
        // Affordable Space Adventures + other Unity games
        520 => PPCInterpreter_SUBFCO(h_cpu, opcode),
        522 => PPCInterpreter_ADDCO(h_cpu, opcode),
        // 11 | OE: OE is ignored
        523 => PPCInterpreter_MULHWU_(h_cpu, opcode),
        533 => PPCInterpreter_LSWX::<C>(h_cpu, opcode),
        534 => PPCInterpreter_LWBRX::<C>(h_cpu, opcode),
        535 => PPCInterpreter_LFSX::<C>(h_cpu, opcode),
        536 => PPCInterpreter_SRWX(h_cpu, opcode),
        552 => PPCInterpreter_SUBFO(h_cpu, opcode),
        566 => PPCInterpreter_TLBSYNC(h_cpu, opcode),
        567 => PPCInterpreter_LFSUX::<C>(h_cpu, opcode),
        // 75 | OE: OE is ignored for MULHW
        587 => PPCInterpreter_MULHW_(h_cpu, opcode),
        595 => PPCInterpreter_MFSR::<C>(h_cpu, opcode),
        597 => PPCInterpreter_LSWI::<C>(h_cpu, opcode),
        598 => PPCInterpreter_SYNC(h_cpu, opcode),
        599 => PPCInterpreter_LFDX::<C>(h_cpu, opcode),
        616 => PPCInterpreter_NEGO(h_cpu, opcode),
        631 => PPCInterpreter_LFDUX::<C>(h_cpu, opcode),
        // 136 | OE
        648 => PPCInterpreter_SUBFEO(h_cpu, opcode),
        // 138 | OE
        650 => PPCInterpreter_ADDEO(h_cpu, opcode),
        662 => PPCInterpreter_STWBRX::<C>(h_cpu, opcode),
        663 => PPCInterpreter_STFSX::<C>(h_cpu, opcode),
        661 => PPCInterpreter_STSWX::<C>(h_cpu, opcode),
        695 => PPCInterpreter_STFSUX::<C>(h_cpu, opcode),
        // 200 | OE
        712 => PPCInterpreter_SUBFZEO(h_cpu, opcode),
        // 202 | OE
        714 => PPCInterpreter_ADDZEO(h_cpu, opcode),
        725 => PPCInterpreter_STSWI::<C>(h_cpu, opcode),
        727 => PPCInterpreter_STFDX::<C>(h_cpu, opcode),
        // 232 | OE
        744 => PPCInterpreter_SUBFMEO(h_cpu, opcode),
        // 234 | OE
        746 => PPCInterpreter_ADDMEO(h_cpu, opcode),
        747 => PPCInterpreter_MULLWO(h_cpu, opcode),
        759 => PPCInterpreter_STFDUX::<C>(h_cpu, opcode),
        778 => PPCInterpreter_ADDO(h_cpu, opcode),
        790 => PPCInterpreter_LHBRX::<C>(h_cpu, opcode),
        792 => PPCInterpreter_SRAW(h_cpu, opcode),
        824 => PPCInterpreter_SRAWI(h_cpu, opcode),
        854 => PPCInterpreter_EIEIO(h_cpu, opcode),
        918 => PPCInterpreter_STHBRX::<C>(h_cpu, opcode),
        922 => PPCInterpreter_EXTSH(h_cpu, opcode),
        954 => PPCInterpreter_EXTSB(h_cpu, opcode),
        971 => PPCInterpreter_DIVWUO(h_cpu, opcode),
        982 => PPCInterpreter_ICBI(h_cpu, opcode),
        983 => PPCInterpreter_STFIWX::<C>(h_cpu, opcode),
        1003 => PPCInterpreter_DIVWO(h_cpu, opcode),
        1014 => PPCInterpreter_DCBZ::<C>(h_cpu, opcode),
        x => {
            cemu_log_debug!(
                LogType::Force,
                "Unknown execute {:04x} as [31] at {:08x}\n",
                x,
                h_cpu.instruction_pointer
            );
            unknown_opcode();
            h_cpu.instruction_pointer = h_cpu.instruction_pointer.wrapping_add(4);
        }
    }
}

/// `PPCInterpreterSlim_executeInstruction`
///
/// Slim interpreter, trades some features for extra performance. Used when emulator runs in
/// CafeOS HLE mode. Assumes the following:
/// - No MMU (linear memory with 1:1 mapping of physical to virtual)
/// - No interrupts
/// - Always runs in user mode
/// - Paired single mode is always enabled
pub fn PPCInterpreterSlim_executeInstruction(h_cpu: &mut PPCInterpreter_t) {
    execute_instruction::<PPCItpCafeOSUsermode>(h_cpu);
}

/// `PPCInterpreterFull_executeInstruction`
///
/// Full interpreter, supports most PowerPC features. Used when emulator runs in LLE mode.
pub fn PPCInterpreterFull_executeInstruction(h_cpu: &mut PPCInterpreter_t) {
    execute_instruction::<PPCItpSupervisorWithMMU>(h_cpu);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::mmu::mmu::{MMU_RANGE_CEMU_AREA, memory_init, memory_write_u32};

    #[test]
    fn slim_runs_a_small_loop() {
        memory_init();
        let base = MMU_RANGE_CEMU_AREA.get_base().wrapping_add(0x11_0000);
        // li r3, 0; li r4, 5; loop: addi r3, r3, 3; addic. r4, r4, -1; bne loop
        let code = [0x3860_0000, 0x3880_0005, 0x3863_0003, 0x3484_FFFF, 0x4082_FFF8_u32];
        for (i, op) in code.iter().enumerate() {
            memory_write_u32(base.wrapping_add((i as u32).wrapping_mul(4)), *op);
        }
        let mut c = PPCInterpreter_t { instruction_pointer: base, ..Default::default() };
        let end = base.wrapping_add(20);
        let mut steps = 0_u32;
        while c.instruction_pointer != end && steps < 100 {
            PPCInterpreterSlim_executeInstruction(&mut c);
            steps = steps.wrapping_add(1);
        }
        assert_eq!(c.gpr[3], 15);
        assert_eq!(c.gpr[4], 0);
        assert_eq!(steps, 2 + 5 * 3);
    }
}

/// Replays instructions recorded by Cemu (`xtask/cemu/trace.patch`) one at a time: each starts
/// from Cemu's register state with the memory values Cemu read, and must end in Cemu's state
/// with the same memory written.
#[cfg(test)]
mod cemu_trace_tests {
    use super::super::ppc_interpreter_internal::{SPR_CTR, SPR_LR, SPR_UGQR0, SPR_UGQR7, SPR_XER};
    use super::*;
    use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::{
        ppc_interpreter_get_xer, ppc_interpreter_set_xer,
    };
    use crate::cafe::hw::mmu::mmu::memory_init;
    use crate::util::mem_mapper::mem_mapper::{PagePermission, allocate_memory};
    use cemu_ref::trace::{Access, State, Step};
    use std::collections::BTreeMap;

    const PAGE: u32 = 0x1000;

    fn commit(addr: u32, size: u32) {
        let first = addr & !(PAGE - 1);
        let last = addr.wrapping_add(size.saturating_sub(1)) & !(PAGE - 1);
        let mut page = first;
        loop {
            let p = unsafe { memory_base().add(page as usize) };
            assert!(!allocate_memory(p, PAGE as usize, PagePermission::P_RW, true).is_null());
            if page == last {
                break;
            }
            page = page.wrapping_add(PAGE);
        }
    }

    fn write_be(a: &Access) {
        commit(a.addr, u32::from(a.size));
        let p = unsafe { memory_base().add(a.addr as usize) };
        let bytes = a.value.to_be_bytes();
        let n = usize::from(a.size);
        unsafe { std::ptr::copy_nonoverlapping(bytes[8_usize.wrapping_sub(n)..].as_ptr(), p, n) };
    }

    fn read_be(addr: u32, size: u8) -> u64 {
        let p = unsafe { memory_base().add(addr as usize) };
        let mut bytes = [0_u8; 8];
        let n = usize::from(size);
        unsafe {
            std::ptr::copy_nonoverlapping(p, bytes[8_usize.wrapping_sub(n)..].as_mut_ptr(), n);
        };
        u64::from_be_bytes(bytes)
    }

    fn load(c: &mut PPCInterpreter_t, s: &State) {
        c.instruction_pointer = s.ip;
        c.gpr = s.gpr;
        for (f, v) in c.fpr.iter_mut().zip(&s.fpr) {
            f.fp0int = v[0];
            f.fp1int = v[1];
        }
        for (i, b) in c.cr.iter_mut().enumerate() {
            *b = (s.cr.wrapping_shr(31_u32.wrapping_sub(i as u32)) & 1) as u8;
        }
        ppc_interpreter_set_xer(c, s.xer);
        c.spr.LR = s.lr;
        c.spr.CTR = s.ctr;
        c.fpscr = s.fpscr;
        c.spr.UGQR = s.ugqr;
        c.reserved_mem_addr = s.reserved_mem_addr;
        c.reserved_mem_value = s.reserved_mem_value;
    }

    fn save(c: &PPCInterpreter_t) -> State {
        let mut s = State { ip: c.instruction_pointer, gpr: c.gpr, ..State::default() };
        for (v, f) in s.fpr.iter_mut().zip(&c.fpr) {
            *v = [f.fp0int, f.fp1int];
        }
        for (i, b) in c.cr.iter().enumerate() {
            s.cr |= u32::from(*b & 1).wrapping_shl(31_u32.wrapping_sub(i as u32));
        }
        s.xer = ppc_interpreter_get_xer(c);
        s.lr = c.spr.LR;
        s.ctr = c.spr.CTR;
        s.fpscr = c.fpscr;
        s.ugqr = c.spr.UGQR;
        s.reserved_mem_addr = c.reserved_mem_addr;
        s.reserved_mem_value = c.reserved_mem_value;
        s
    }

    /// Instructions whose result depends on something outside the record.
    fn skipped(opcode: u32) -> bool {
        let primary = opcode.wrapping_shr(26);
        let xo = ppc_get_bits(opcode, 30, 10);
        // the SPR field of mfspr / mtspr, halves swapped
        let spr =
            (opcode.wrapping_shr(16) & 0x1F) | (opcode.wrapping_shr(11) & 0x1F).wrapping_shl(5);
        let recorded_spr = matches!(spr, SPR_XER | SPR_LR | SPR_CTR | SPR_UGQR0..=SPR_UGQR7);
        // HLE calls, sc, mftb, mfspr / mtspr of registers the trace does not record
        primary == 1
            || primary == 17
            || (primary == 31 && (xo == 371 || (matches!(xo, 339 | 467) && !recorded_spr)))
    }

    /// The path of `case` labels that `execute_instruction` takes for `opcode`, `d` for
    /// `default`.
    fn kind(opcode: u32) -> String {
        let primary = opcode.wrapping_shr(26);
        let x5 = ppc_get_bits(opcode, 30, 5);
        let x10 = ppc_get_bits(opcode, 30, 10);
        match primary {
            4 if matches!(x5, 0 | 8 | 16) => format!("4/{x5}/{}", ppc_get_bits(opcode, 25, 5)),
            4 | 59 => format!("{primary}/{x5}"),
            63 if matches!(x5, 0 | 12 | 15 | 18 | 20 | 21 | 23 | 25 | 26 | 28..=31) => {
                format!("63/{x5}")
            }
            63 => format!("63/d/{x10}"),
            19 | 31 => format!("{primary}/{x10}"),
            _ => format!("{primary}"),
        }
    }

    /// Every `case` of Cemu's `executeInstruction` that calls an instruction, as (path, name).
    /// Generated from `PPCInterpreterImpl.cpp`.
    const DISPATCH: &[(&str, &str)] = &[
        ("1", "PPCInterpreter_virtualHLE"),
        ("4/0/0", "PPCInterpreter_PS_CMPU0"),
        ("4/0/1", "PPCInterpreter_PS_CMPO0"),
        ("4/0/2", "PPCInterpreter_PS_CMPU1"),
        ("4/6", "PPCInterpreter_PSQ_LX"),
        ("4/7", "PPCInterpreter_PSQ_STX"),
        ("4/8/1", "PPCInterpreter_PS_NEG"),
        ("4/8/2", "PPCInterpreter_PS_MR"),
        ("4/8/4", "PPCInterpreter_PS_NABS"),
        ("4/8/8", "PPCInterpreter_PS_ABS"),
        ("4/10", "PPCInterpreter_PS_SUM0"),
        ("4/11", "PPCInterpreter_PS_SUM1"),
        ("4/12", "PPCInterpreter_PS_MULS0"),
        ("4/13", "PPCInterpreter_PS_MULS1"),
        ("4/14", "PPCInterpreter_PS_MADDS0"),
        ("4/15", "PPCInterpreter_PS_MADDS1"),
        ("4/16/16", "PPCInterpreter_PS_MERGE00"),
        ("4/16/17", "PPCInterpreter_PS_MERGE01"),
        ("4/16/18", "PPCInterpreter_PS_MERGE10"),
        ("4/16/19", "PPCInterpreter_PS_MERGE11"),
        ("4/18", "PPCInterpreter_PS_DIV"),
        ("4/20", "PPCInterpreter_PS_SUB"),
        ("4/21", "PPCInterpreter_PS_ADD"),
        ("4/22", "PPCInterpreter_DCBZL"),
        ("4/23", "PPCInterpreter_PS_SEL"),
        ("4/24", "PPCInterpreter_PS_RES"),
        ("4/25", "PPCInterpreter_PS_MUL"),
        ("4/26", "PPCInterpreter_PS_RSQRTE"),
        ("4/28", "PPCInterpreter_PS_MSUB"),
        ("4/29", "PPCInterpreter_PS_MADD"),
        ("4/30", "PPCInterpreter_PS_NMSUB"),
        ("4/31", "PPCInterpreter_PS_NMADD"),
        ("7", "PPCInterpreter_MULLI"),
        ("8", "PPCInterpreter_SUBFIC"),
        ("10", "PPCInterpreter_CMPLI"),
        ("11", "PPCInterpreter_CMPI"),
        ("12", "PPCInterpreter_ADDIC"),
        ("13", "PPCInterpreter_ADDIC_"),
        ("14", "PPCInterpreter_ADDI"),
        ("15", "PPCInterpreter_ADDIS"),
        ("16", "PPCInterpreter_BCX"),
        ("17", "PPCInterpreter_SC"),
        ("18", "PPCInterpreter_BX"),
        ("19/0", "PPCInterpreter_MCRF"),
        ("19/16", "PPCInterpreter_BCLRX"),
        ("19/33", "PPCInterpreter_CRNOR"),
        ("19/50", "PPCInterpreter_RFI"),
        ("19/129", "PPCInterpreter_CRANDC"),
        ("19/150", "PPCInterpreter_ISYNC"),
        ("19/193", "PPCInterpreter_CRXOR"),
        ("19/225", "PPCInterpreter_CRNAND"),
        ("19/257", "PPCInterpreter_CRAND"),
        ("19/289", "PPCInterpreter_CREQV"),
        ("19/417", "PPCInterpreter_CRORC"),
        ("19/449", "PPCInterpreter_CROR"),
        ("19/528", "PPCInterpreter_BCCTR"),
        ("20", "PPCInterpreter_RLWIMI"),
        ("21", "PPCInterpreter_RLWINM"),
        ("23", "PPCInterpreter_RLWNM"),
        ("24", "PPCInterpreter_ORI"),
        ("25", "PPCInterpreter_ORIS"),
        ("26", "PPCInterpreter_XORI"),
        ("27", "PPCInterpreter_XORIS"),
        ("28", "PPCInterpreter_ANDI_"),
        ("29", "PPCInterpreter_ANDIS_"),
        ("31/0", "PPCInterpreter_CMP"),
        ("31/4", "PPCInterpreter_TW"),
        ("31/8", "PPCInterpreter_SUBFC"),
        ("31/10", "PPCInterpreter_ADDC"),
        ("31/11", "PPCInterpreter_MULHWU_"),
        ("31/19", "PPCInterpreter_MFCR"),
        ("31/20", "PPCInterpreter_LWARX"),
        ("31/23", "PPCInterpreter_LWZX"),
        ("31/24", "PPCInterpreter_SLWX"),
        ("31/26", "PPCInterpreter_CNTLZW"),
        ("31/28", "PPCInterpreter_ANDX"),
        ("31/32", "PPCInterpreter_CMPL"),
        ("31/40", "PPCInterpreter_SUBF"),
        ("31/54", "PPCInterpreter_DCBST"),
        ("31/55", "PPCInterpreter_LWZXU"),
        ("31/60", "PPCInterpreter_ANDCX"),
        ("31/75", "PPCInterpreter_MULHW_"),
        ("31/83", "PPCInterpreter_MFMSR"),
        ("31/86", "PPCInterpreter_DCBF"),
        ("31/87", "PPCInterpreter_LBZX"),
        ("31/104", "PPCInterpreter_NEG"),
        ("31/119", "PPCInterpreter_LBZXU"),
        ("31/124", "PPCInterpreter_NORX"),
        ("31/136", "PPCInterpreter_SUBFE"),
        ("31/138", "PPCInterpreter_ADDE"),
        ("31/144", "PPCInterpreter_MTCRF"),
        ("31/146", "PPCInterpreter_MTMSR"),
        ("31/150", "PPCInterpreter_STWCX"),
        ("31/151", "PPCInterpreter_STWX"),
        ("31/183", "PPCInterpreter_STWUX"),
        ("31/200", "PPCInterpreter_SUBFZE"),
        ("31/202", "PPCInterpreter_ADDZE"),
        ("31/210", "PPCInterpreter_MTSR"),
        ("31/215", "PPCInterpreter_STBX"),
        ("31/232", "PPCInterpreter_SUBFME"),
        ("31/234", "PPCInterpreter_ADDME"),
        ("31/235", "PPCInterpreter_MULLW"),
        ("31/247", "PPCInterpreter_STBUX"),
        ("31/266", "PPCInterpreter_ADD"),
        ("31/278", "PPCInterpreter_DCBT"),
        ("31/279", "PPCInterpreter_LHZX"),
        ("31/284", "PPCInterpreter_EQV"),
        ("31/306", "PPCInterpreter_TLBIE"),
        ("31/311", "PPCInterpreter_LHZUX"),
        ("31/316", "PPCInterpreter_XOR"),
        ("31/339", "PPCInterpreter_MFSPR"),
        ("31/343", "PPCInterpreter_LHAX"),
        ("31/371", "PPCInterpreter_MFTB"),
        ("31/375", "PPCInterpreter_LHAUX"),
        ("31/407", "PPCInterpreter_STHX"),
        ("31/412", "PPCInterpreter_ORC"),
        ("31/439", "PPCInterpreter_STHUX"),
        ("31/444", "PPCInterpreter_OR"),
        ("31/459", "PPCInterpreter_DIVWU"),
        ("31/467", "PPCInterpreter_MTSPR"),
        ("31/470", "PPCInterpreter_DCBI"),
        ("31/476", "PPCInterpreter_NANDX"),
        ("31/491", "PPCInterpreter_DIVW"),
        ("31/512", "PPCInterpreter_MCRXR"),
        ("31/520", "PPCInterpreter_SUBFCO"),
        ("31/522", "PPCInterpreter_ADDCO"),
        ("31/523", "PPCInterpreter_MULHWU_"),
        ("31/533", "PPCInterpreter_LSWX"),
        ("31/534", "PPCInterpreter_LWBRX"),
        ("31/535", "PPCInterpreter_LFSX"),
        ("31/536", "PPCInterpreter_SRWX"),
        ("31/552", "PPCInterpreter_SUBFO"),
        ("31/566", "PPCInterpreter_TLBSYNC"),
        ("31/567", "PPCInterpreter_LFSUX"),
        ("31/587", "PPCInterpreter_MULHW_"),
        ("31/595", "PPCInterpreter_MFSR"),
        ("31/597", "PPCInterpreter_LSWI"),
        ("31/598", "PPCInterpreter_SYNC"),
        ("31/599", "PPCInterpreter_LFDX"),
        ("31/616", "PPCInterpreter_NEGO"),
        ("31/631", "PPCInterpreter_LFDUX"),
        ("31/648", "PPCInterpreter_SUBFEO"),
        ("31/650", "PPCInterpreter_ADDEO"),
        ("31/662", "PPCInterpreter_STWBRX"),
        ("31/663", "PPCInterpreter_STFSX"),
        ("31/661", "PPCInterpreter_STSWX"),
        ("31/695", "PPCInterpreter_STFSUX"),
        ("31/712", "PPCInterpreter_SUBFZEO"),
        ("31/714", "PPCInterpreter_ADDZEO"),
        ("31/725", "PPCInterpreter_STSWI"),
        ("31/727", "PPCInterpreter_STFDX"),
        ("31/744", "PPCInterpreter_SUBFMEO"),
        ("31/746", "PPCInterpreter_ADDMEO"),
        ("31/747", "PPCInterpreter_MULLWO"),
        ("31/759", "PPCInterpreter_STFDUX"),
        ("31/778", "PPCInterpreter_ADDO"),
        ("31/790", "PPCInterpreter_LHBRX"),
        ("31/792", "PPCInterpreter_SRAW"),
        ("31/824", "PPCInterpreter_SRAWI"),
        ("31/854", "PPCInterpreter_EIEIO"),
        ("31/918", "PPCInterpreter_STHBRX"),
        ("31/922", "PPCInterpreter_EXTSH"),
        ("31/954", "PPCInterpreter_EXTSB"),
        ("31/971", "PPCInterpreter_DIVWUO"),
        ("31/982", "PPCInterpreter_ICBI"),
        ("31/983", "PPCInterpreter_STFIWX"),
        ("31/1003", "PPCInterpreter_DIVWO"),
        ("31/1014", "PPCInterpreter_DCBZ"),
        ("32", "PPCInterpreter_LWZ"),
        ("33", "PPCInterpreter_LWZU"),
        ("34", "PPCInterpreter_LBZ"),
        ("35", "PPCInterpreter_LBZU"),
        ("36", "PPCInterpreter_STW"),
        ("37", "PPCInterpreter_STWU"),
        ("38", "PPCInterpreter_STB"),
        ("39", "PPCInterpreter_STBU"),
        ("40", "PPCInterpreter_LHZ"),
        ("41", "PPCInterpreter_LHZU"),
        ("42", "PPCInterpreter_LHA"),
        ("43", "PPCInterpreter_LHAU"),
        ("44", "PPCInterpreter_STH"),
        ("45", "PPCInterpreter_STHU"),
        ("46", "PPCInterpreter_LMW"),
        ("47", "PPCInterpreter_STMW"),
        ("48", "PPCInterpreter_LFS"),
        ("49", "PPCInterpreter_LFSU"),
        ("50", "PPCInterpreter_LFD"),
        ("51", "PPCInterpreter_LFDU"),
        ("52", "PPCInterpreter_STFS"),
        ("53", "PPCInterpreter_STFSU"),
        ("54", "PPCInterpreter_STFD"),
        ("55", "PPCInterpreter_STFDU"),
        ("56", "PPCInterpreter_PSQ_L"),
        ("57", "PPCInterpreter_PSQ_LU"),
        ("59/18", "PPCInterpreter_FDIVS"),
        ("59/20", "PPCInterpreter_FSUBS"),
        ("59/21", "PPCInterpreter_FADDS"),
        ("59/24", "PPCInterpreter_FRES"),
        ("59/25", "PPCInterpreter_FMULS"),
        ("59/28", "PPCInterpreter_FMSUBS"),
        ("59/29", "PPCInterpreter_FMADDS"),
        ("59/30", "PPCInterpreter_FNMSUBS"),
        ("59/31", "PPCInterpreter_FNMADDS"),
        ("60", "PPCInterpreter_PSQ_ST"),
        ("61", "PPCInterpreter_PSQ_STU"),
        ("63/0", "PPCInterpreter_FCMPU"),
        ("63/12", "PPCInterpreter_FRSP"),
        ("63/15", "PPCInterpreter_FCTIWZ"),
        ("63/18", "PPCInterpreter_FDIV"),
        ("63/20", "PPCInterpreter_FSUB"),
        ("63/21", "PPCInterpreter_FADD"),
        ("63/23", "PPCInterpreter_FSEL"),
        ("63/25", "PPCInterpreter_FMUL"),
        ("63/26", "PPCInterpreter_FRSQRTE"),
        ("63/28", "PPCInterpreter_FMSUB"),
        ("63/29", "PPCInterpreter_FMADD"),
        ("63/30", "PPCInterpreter_FNMSUB"),
        ("63/31", "PPCInterpreter_FNMADD"),
        ("63/d/14", "PPCInterpreter_FCTIW"),
        ("63/d/32", "PPCInterpreter_FCMPO"),
        ("63/d/38", "PPCInterpreter_MTFSB1X"),
        ("63/d/40", "PPCInterpreter_FNEG"),
        ("63/d/72", "PPCInterpreter_FMR"),
        ("63/d/136", "PPCInterpreter_FNABS"),
        ("63/d/264", "PPCInterpreter_FABS"),
        ("63/d/583", "PPCInterpreter_MFFS"),
        ("63/d/711", "PPCInterpreter_MTFSF"),
    ];

    fn differences(want: &State, got: &State) -> Vec<String> {
        let mut d = Vec::new();
        macro_rules! cmp {
            ($name:expr, $w:expr, $g:expr) => {
                if $w != $g {
                    d.push(format!("{} want {:x?} got {:x?}", $name, $w, $g));
                }
            };
        }
        cmp!("ip", want.ip, got.ip);
        for i in 0..32 {
            cmp!(format!("r{i}"), want.gpr[i], got.gpr[i]);
            cmp!(format!("f{i}"), want.fpr[i], got.fpr[i]);
        }
        cmp!("cr", want.cr, got.cr);
        cmp!("xer", want.xer, got.xer);
        cmp!("lr", want.lr, got.lr);
        cmp!("ctr", want.ctr, got.ctr);
        cmp!("fpscr", want.fpscr, got.fpscr);
        cmp!("ugqr", want.ugqr, got.ugqr);
        cmp!("reserved", want.reserved_mem_addr, got.reserved_mem_addr);
        cmp!("reserved value", want.reserved_mem_value, got.reserved_mem_value);
        d
    }

    fn replay(step: &Step) -> Vec<String> {
        commit(step.pre.ip, 4);
        write_be(&Access {
            write: false,
            size: 4,
            addr: step.pre.ip,
            value: u64::from(step.opcode),
        });
        // Poison every written range first, so a store that misses its target cannot pass on a
        // value an earlier step left there. Reads come after: STWCX reads what it then writes.
        for a in step.accesses.iter().filter(|a| a.write) {
            // the pages around too, so a store that misses lands somewhere and is reported
            commit(a.addr.wrapping_sub(PAGE), PAGE.wrapping_mul(3));
            write_be(&Access { value: !a.value, ..*a });
        }
        for a in step.accesses.iter().filter(|a| !a.write) {
            write_be(a);
        }
        let mut c = PPCInterpreter_t::default();
        load(&mut c, &step.pre);
        PPCInterpreterSlim_executeInstruction(&mut c);
        let mut d = differences(&step.post, &save(&c));
        for a in step.accesses.iter().filter(|a| a.write) {
            let got = read_be(a.addr, a.size);
            if got != a.value {
                d.push(format!("mem {:08x}/{} want {:x} got {got:x}", a.addr, a.size, a.value));
            }
        }
        d
    }

    #[test]
    fn a_changed_register_is_reported() {
        let pre = State::default();
        let post = State { ip: 4, gpr: [1; 32], ..State::default() };
        assert_eq!(differences(&post, &pre).len(), 33);
    }

    #[test]
    fn instructions_match_cemu() {
        let traces = cemu_ref::trace::traces();
        cemu_ref::require!(traces.first(), "no cemu_ref/*/trace.bin captured");
        memory_init();
        let mut failures: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut checked = 0_usize;
        let mut kinds = std::collections::BTreeSet::new();
        for path in &traces {
            for step in cemu_ref::trace::read(path).unwrap() {
                kinds.insert(kind(step.opcode));
            }
        }
        let unseen: Vec<&str> =
            DISPATCH.iter().filter(|(p, _)| !kinds.contains(*p)).map(|(_, n)| *n).collect();
        eprintln!("not in any trace ({}): {}", unseen.len(), unseen.join(" "));
        for path in &traces {
            let steps = cemu_ref::trace::read(path).unwrap();
            for step in steps.iter().filter(|s| !skipped(s.opcode)) {
                checked = checked.wrapping_add(1);
                let d = replay(step);
                if !d.is_empty() {
                    let e = failures.entry(kind(step.opcode)).or_insert_with(|| {
                        (0, format!("{:08x} @{:08x}: {}", step.opcode, step.pre.ip, d.join(", ")))
                    });
                    e.0 = e.0.wrapping_add(1);
                }
            }
        }
        let report: Vec<String> =
            failures.iter().map(|(k, (n, first))| format!("{n:>7}x {k:<9} {first}")).collect();
        assert!(failures.is_empty(), "{checked} checked\n{}", report.join("\n"));
        eprintln!("{checked} instructions ({} kinds) match Cemu", kinds.len());
    }
}
