//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterMain.cpp`.
use super::ppc_interpreter_internal::{XER_BIT_CA, XER_BIT_OV, XER_BIT_SO};
use crate::cafe::hw::espresso::ppc_state::{GPR_SP, PPCInterpreter_t};
use crate::cafe::hw::espresso::ppc_timer::ppc_timer_get_from_rdtsc;
use crate::cafe::hw::mmu::mmu::memory_get_pointer_from_virtual_offset;
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    /// `ppcInterpreterCurrentInstance`
    static PPC_INTERPRETER_CURRENT_INSTANCE: Cell<*mut PPCInterpreter_t> =
        const { Cell::new(std::ptr::null_mut()) };
}

// main thread instruction counter and timing
/// `ppcMainThreadDECCycleValue`: value that was set to dec register
pub static PPC_MAIN_THREAD_DEC_CYCLE_VALUE: AtomicU64 = AtomicU64::new(0);
/// `ppcMainThreadDECCycleStart`: at which cycle the dec register was set, if == 0 -> dec is 0
pub static PPC_MAIN_THREAD_DEC_CYCLE_START: AtomicU64 = AtomicU64::new(0);
/// `ppcCyclesSince2000`
pub static PPC_CYCLES_SINCE_2000: AtomicU64 = AtomicU64::new(0);
/// `ppcCyclesSince2000TimerClock`
pub static PPC_CYCLES_SINCE_2000_TIMER_CLOCK: AtomicU64 = AtomicU64::new(0);
/// `ppcCyclesSince2000_UTC`
pub static PPC_CYCLES_SINCE_2000_UTC: AtomicU64 = AtomicU64::new(0);

/// Bytes Cemu allocates in front of the interpreter struct: the recompiler uses them as stack
/// area (specifically when the exception handler is called).
const PREFIX_AREA_SIZE: usize = 0x6000;

/// `PPCInterpreter_createInstance`. The instance is leaked like Cemu's `malloc`.
pub fn ppc_interpreter_create_instance(entrypoint: u32) -> *mut PPCInterpreter_t {
    // create instance
    let size = std::mem::size_of::<PPCInterpreter_t>().wrapping_add(PREFIX_AREA_SIZE);
    let layout = std::alloc::Layout::from_size_align(size, 16).unwrap_or_else(|_| unreachable!());
    let p_data = unsafe {
        std::alloc::alloc_zeroed(layout).add(PREFIX_AREA_SIZE).cast::<PPCInterpreter_t>()
    };
    unsafe {
        p_data.write(PPCInterpreter_t::default());
        // set instruction pointer to entrypoint
        (*p_data).instruction_pointer = entrypoint;
        // set initial register values
        (*p_data).gpr[GPR_SP] = 0x00000000;
        (*p_data).spr.LR = 0;
    }
    p_data
}

/// `PPCInterpreter_getCurrentInstance`
pub fn ppc_interpreter_get_current_instance() -> *mut PPCInterpreter_t {
    PPC_INTERPRETER_CURRENT_INSTANCE.with(Cell::get)
}

/// `PPCInterpreter_setCurrentInstance`
pub fn ppc_interpreter_set_current_instance(h_cpu: *mut PPCInterpreter_t) {
    PPC_INTERPRETER_CURRENT_INSTANCE.with(|c| c.set(h_cpu));
}

/// `PPCInterpreter_getMainCoreCycleCounter`
pub fn ppc_interpreter_get_main_core_cycle_counter() -> u64 {
    ppc_timer_get_from_rdtsc()
}

/// `PPCInterpreter_nextInstruction`
#[inline]
pub fn ppc_interpreter_next_instruction(cpu_interpreter: &mut PPCInterpreter_t) {
    cpu_interpreter.instruction_pointer = cpu_interpreter.instruction_pointer.wrapping_add(4);
}

/// `PPCInterpreter_jumpToInstruction`
#[inline]
pub fn ppc_interpreter_jump_to_instruction(cpu_interpreter: &mut PPCInterpreter_t, new_ip: u32) {
    cpu_interpreter.instruction_pointer = new_ip;
}

/// `PPCInterpreter_setDEC`
pub fn ppc_interpreter_set_dec(h_cpu: &mut PPCInterpreter_t, new_value: u32) {
    h_cpu.spr_extended.DEC = new_value;
    PPC_MAIN_THREAD_DEC_CYCLE_START
        .store(ppc_interpreter_get_main_core_cycle_counter(), Ordering::Relaxed);
    PPC_MAIN_THREAD_DEC_CYCLE_VALUE.store(u64::from(new_value), Ordering::Relaxed);
}

/// `PPCInterpreter_getXER`
pub fn ppc_interpreter_get_xer(h_cpu: &PPCInterpreter_t) -> u32 {
    let mut xer_value = h_cpu.spr.XER;
    xer_value &= !1_u32.wrapping_shl(XER_BIT_CA);
    xer_value &= !1_u32.wrapping_shl(XER_BIT_SO);
    xer_value &= !1_u32.wrapping_shl(XER_BIT_OV);
    if h_cpu.xer_ca != 0 {
        xer_value |= 1_u32.wrapping_shl(XER_BIT_CA);
    }
    if h_cpu.xer_so != 0 {
        xer_value |= 1_u32.wrapping_shl(XER_BIT_SO);
    }
    if h_cpu.xer_ov != 0 {
        xer_value |= 1_u32.wrapping_shl(XER_BIT_OV);
    }
    xer_value
}

/// `PPCInterpreter_setXER`
pub fn ppc_interpreter_set_xer(h_cpu: &mut PPCInterpreter_t, v: u32) {
    // some bits are masked out. Figure out which ones exactly
    const XER_MASK: u32 = 0xE0FFFFFF;
    h_cpu.spr.XER = v & XER_MASK;
    h_cpu.xer_ca = (v.wrapping_shr(XER_BIT_CA) & 1) as u8;
    h_cpu.xer_so = (v.wrapping_shr(XER_BIT_SO) & 1) as u8;
    h_cpu.xer_ov = (v.wrapping_shr(XER_BIT_OV) & 1) as u8;
}

/// `PPCInterpreter_getCoreIndex`
pub const fn ppc_interpreter_get_core_index(h_cpu: &PPCInterpreter_t) -> u32 {
    h_cpu.spr.UPIR
}

/// `PPCInterpreter_getCurrentCoreIndex`
pub fn ppc_interpreter_get_current_core_index() -> u32 {
    unsafe { (*ppc_interpreter_get_current_instance()).spr.UPIR }
}

/// `PPCInterpreterGetStackPointer`
pub fn ppc_interpreter_get_stack_pointer() -> *mut u8 {
    memory_get_pointer_from_virtual_offset(unsafe {
        (*ppc_interpreter_get_current_instance()).gpr[1]
    })
}

/// `PPCInterpreter_PushAndReturnStackPointer`
pub fn ppc_interpreter_push_and_return_stack_pointer(offset: i32) -> *mut u8 {
    let h_cpu = unsafe { &mut *ppc_interpreter_get_current_instance() };
    let result = memory_get_pointer_from_virtual_offset(h_cpu.gpr[1].wrapping_sub(offset as u32));
    h_cpu.gpr[1] = h_cpu.gpr[1].wrapping_sub(offset as u32);
    result
}

/// `PPCInterpreterModifyStackPointer`
pub fn ppc_interpreter_modify_stack_pointer(offset: i32) {
    let h_cpu = unsafe { &mut *ppc_interpreter_get_current_instance() };
    h_cpu.gpr[1] = h_cpu.gpr[1].wrapping_sub(offset as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xer_round_trip() {
        let mut cpu = PPCInterpreter_t::default();
        ppc_interpreter_set_xer(&mut cpu, 0xFFFF_FFFF);
        assert_eq!((cpu.xer_ca, cpu.xer_so, cpu.xer_ov), (1, 1, 1));
        assert_eq!(cpu.spr.XER, 0xE0FF_FFFF);
        assert_eq!(ppc_interpreter_get_xer(&cpu), 0xE0FF_FFFF);
        ppc_interpreter_set_xer(&mut cpu, 0x2000_0000);
        assert_eq!(ppc_interpreter_get_xer(&cpu), 0x2000_0000);
    }

    #[test]
    fn instance_starts_at_entrypoint() {
        let cpu = ppc_interpreter_create_instance(0x0200_0000);
        ppc_interpreter_set_current_instance(cpu);
        assert_eq!(
            unsafe { (*ppc_interpreter_get_current_instance()).instruction_pointer },
            0x0200_0000
        );
    }
}
