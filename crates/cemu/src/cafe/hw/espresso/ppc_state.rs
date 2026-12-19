//! Port of `src/Cafe/HW/Espresso/PPCState.h`.
//!
//! The functions this header declares live where Cemu defines them, mostly in
//! `interpreter::ppc_interpreter_main` (`PPCInterpreterMain.cpp`).
use crate::cafe::hw::mmu::mmu::{
    memory_get_pointer_from_virtual_offset_allow_null, memory_read_u32,
};

pub const CPUException_NOTHING: u32 = 0;
pub const CPUException_FPUUNAVAILABLE: u32 = 1;
pub const CPUException_EXTERNAL: u32 = 2;
pub const CPUException_SYSTEMCALL: u32 = 3;

pub const PPC_LWARX_RESERVATION_MAX: u32 = 4;

/// `union FPR_t`. Cemu reads the same 16 bytes as `double fp0, fp1` or `uint64 fp0int,
/// fp1int`; the port stores the bits and converts on access, which is the same thing.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct FPR_t {
    pub fp0int: u64,
    pub fp1int: u64,
}

impl FPR_t {
    /// `fpr` / `fp0`
    #[inline]
    pub fn fp0(&self) -> f64 {
        f64::from_bits(self.fp0int)
    }

    /// `fp1`
    #[inline]
    pub fn fp1(&self) -> f64 {
        f64::from_bits(self.fp1int)
    }

    #[inline]
    pub fn set_fp0(&mut self, v: f64) {
        self.fp0int = v.to_bits();
    }

    #[inline]
    pub fn set_fp1(&mut self, v: f64) {
        self.fp1int = v.to_bits();
    }

    /// `fpr`, the same as `fp0`
    #[inline]
    pub fn fpr(&self) -> f64 {
        self.fp0()
    }

    /// `guint`, the same as `fp0int`
    #[inline]
    pub const fn guint(&self) -> u64 {
        self.fp0int
    }
}

/// `PPCInterpreterGlobal_t::sprGlobal`
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SprGlobal {
    pub scr: u32,
    pub car: u32,
}

/// `PPCInterpreterGlobal_t`
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct PPCInterpreterGlobal_t {
    pub spr_global: SprGlobal,
    pub tb: u64,
}

/// `PPCInterpreter_t::spr`
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Spr {
    pub LR: u32,
    pub CTR: u32,
    pub XER: u32,
    pub UPIR: u32,
    pub UGQR: [u32; 8],
}

/// `PPCInterpreter_t::sprExtended`: values not used by Cafe OS usermode
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct SprExtended {
    /// is this the same register as fpscr ?
    pub fpecr: u32,
    pub DEC: u32,
    pub srr0: u32,
    pub srr1: u32,
    pub PVR: u32,
    pub msr: u32,
    pub sprg: [u32; 4],
    // DSI/ISI
    pub dar: u32,
    pub dsisr: u32,
    // DMA
    pub dmaU: u32,
    pub dmaL: u32,
    // MMU
    pub dbatU: [u32; 8],
    pub dbatL: [u32; 8],
    pub ibatU: [u32; 8],
    pub ibatL: [u32; 8],
    pub sr: [u32; 16],
    pub sdr1: u32,
}

/// `struct PPCInterpreter_t`
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PPCInterpreter_t {
    pub instruction_pointer: u32,
    pub gpr: [u32; 32],
    pub fpr: [FPR_t; 32],
    pub fpscr: u32,
    /// 0 -> bit not set, 1 -> bit set (upper 7 bits of each byte must always be zero)
    /// (cr0 starts at index 0, cr1 at index 4 ..)
    pub cr: [u8; 32],
    /// carry from xer
    pub xer_ca: u8,
    pub xer_so: u8,
    pub xer_ov: u8,
    // thread remaining cycles
    /// if this value goes below zero, the next thread is scheduled
    pub remaining_cycles: i32,
    /// number of skipped cycles
    pub skipped_cycles: i32,
    pub spr: Spr,
    // LWARX and STWCX
    pub reserved_mem_addr: u32,
    pub reserved_mem_value: u32,
    // temporary storage for recompiler
    pub temporary_fpr: [FPR_t; 8],
    /// deprecated, refactor backend dependency on this away
    pub temporary_gpr: [u32; 4],
    pub temporary_gpr_reg: [u32; 4],
    pub spr_extended: SprExtended,
    pub LSQE: u8,
    pub PSE: u8,
    // global CPU values
    pub global: *mut PPCInterpreterGlobal_t,
    // interpreter control
    pub memory_exception: bool,
    /// core context (starts at 0xFFFFFF00?) 0xFFFFFFE4
    pub core_interrupt_mask: u32,
    // extra variables for recompiler
    pub rsp_temp: *mut u8,
}

impl Default for PPCInterpreter_t {
    /// `memset(0)`
    fn default() -> Self {
        Self {
            instruction_pointer: 0,
            gpr: [0; 32],
            fpr: [FPR_t::default(); 32],
            fpscr: 0,
            cr: [0; 32],
            xer_ca: 0,
            xer_so: 0,
            xer_ov: 0,
            remaining_cycles: 0,
            skipped_cycles: 0,
            spr: Spr::default(),
            reserved_mem_addr: 0,
            reserved_mem_value: 0,
            temporary_fpr: [FPR_t::default(); 8],
            temporary_gpr: [0; 4],
            temporary_gpr_reg: [0; 4],
            spr_extended: SprExtended::default(),
            LSQE: 0,
            PSE: 0,
            global: std::ptr::null_mut(),
            memory_exception: false,
            core_interrupt_mask: 0,
            rsp_temp: std::ptr::null_mut(),
        }
    }
}

// parameter access (legacy C style)

/// `PPCInterpreter_getCallParamU32`
pub fn ppc_interpreter_get_call_param_u32(h_cpu: &PPCInterpreter_t, index: u32) -> u32 {
    if index >= 8 {
        return memory_read_u32(
            h_cpu.gpr[1].wrapping_add(8).wrapping_add(index.wrapping_sub(8).wrapping_mul(4)),
        );
    }
    h_cpu.gpr[3_usize.wrapping_add(index as usize)]
}

/// `PPCInterpreter_getCallParamU64`
pub fn ppc_interpreter_get_call_param_u64(h_cpu: &PPCInterpreter_t, index: u32) -> u64 {
    let mut v = u64::from(ppc_interpreter_get_call_param_u32(h_cpu, index)).wrapping_shl(32);
    v |= u64::from(ppc_interpreter_get_call_param_u32(h_cpu, index.wrapping_add(1)));
    v
}

/// `ppcGetCallParamStruct` / `ppcDefineParamPtr`: the guest pointer parameter as a host pointer
/// (null for guest null).
pub fn ppc_get_call_param_ptr<T>(h_cpu: &PPCInterpreter_t, index: u32) -> *mut T {
    memory_get_pointer_from_virtual_offset_allow_null(ppc_interpreter_get_call_param_u32(
        h_cpu, index,
    ))
    .cast()
}

// GPR constants

pub const GPR_SP: usize = 1;

// Wii U clocks (deprecated. Moved to Espresso/Const.h)
pub const ESPRESSO_CORE_CLOCK: u64 = 1243125000;
pub const ESPRESSO_BUS_CLOCK: u64 = 248625000;
/// 62156250
pub const ESPRESSO_TIMER_CLOCK: u64 = ESPRESSO_BUS_CLOCK / 4;

/// `ESPRESSO_CORE_CLOCK_TO_TIMER_CLOCK`
pub const fn espresso_core_clock_to_timer_clock(cc: u64) -> u64 {
    cc.wrapping_div(20)
}

// interrupt vectors
pub const CPU_EXCEPTION_DSI: u32 = 0x00000300;
/// todo: validate
pub const CPU_EXCEPTION_INTERRUPT: u32 = 0x00000500;
/// todo: validate
pub const CPU_EXCEPTION_FPUUNAVAIL: u32 = 0x00000800;
/// todo: validate
pub const CPU_EXCEPTION_SYSTEMCALL: u32 = 0x00000C00;
/// todo: validate
pub const CPU_EXCEPTION_DECREMENTER: u32 = 0x00000900;

/// `flushDenormalToZero`: Cemu's version returns the value unchanged.
#[inline]
pub const fn flush_denormal_to_zero(f: f32) -> f32 {
    f
}

/// `HLECALL`
pub type HLECALL = fn(&mut PPCInterpreter_t);
/// `HLEIDX`
pub type HLEIDX = i32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fpr_bits_round_trip() {
        let mut f = FPR_t::default();
        f.set_fp0(1.5);
        f.set_fp1(-2.0);
        assert_eq!(f.fp0int, 0x3FF8_0000_0000_0000);
        assert_eq!(f.fp1(), -2.0);
        assert_eq!(f.fpr(), 1.5);
    }

    #[test]
    fn register_params_come_from_r3() {
        let mut cpu = PPCInterpreter_t::default();
        cpu.gpr[3] = 0x1111_1111;
        cpu.gpr[4] = 0x2222_2222;
        assert_eq!(ppc_interpreter_get_call_param_u64(&cpu, 0), 0x1111_1111_2222_2222);
        assert_eq!(espresso_core_clock_to_timer_clock(ESPRESSO_CORE_CLOCK), 62156250);
    }
}
