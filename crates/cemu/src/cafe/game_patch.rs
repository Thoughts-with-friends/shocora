//! Port of `src/Cafe/GamePatch.cpp` (so far: the HLE functions registered at boot).
//!
//! Their registration (`_loadGamePatchAPI`, a `RunAtCemuBoot`) comes first of all exports, so
//! they hold HLE indices 0..=3 in Cemu ([`GamePatch_registerHLE`]).
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::{
    memory_get_pointer_from_virtual_offset, memory_read_u8, memory_read_u32,
};
use crate::cafe::os::common::os_common::{osLib_addFunction, osLib_returnFromFunction};

/// `hleExport_breathOfTheWild_busyLoop`
pub fn hleExport_breathOfTheWild_busyLoop(hCPU: &mut PPCInterpreter_t) {
    busy_loop(hCPU, 6);
}

/// `hleExport_breathOfTheWild_busyLoop2`
pub fn hleExport_breathOfTheWild_busyLoop2(hCPU: &mut PPCInterpreter_t) {
    busy_loop(hCPU, 12);
}

fn busy_loop(hCPU: &mut PPCInterpreter_t, dst: usize) {
    let queue7C = memory_read_u32(hCPU.gpr[24].wrapping_add(0x7C));
    let queue80b = memory_read_u8(hCPU.gpr[24].wrapping_add(0x80));
    if !(queue80b == 0 || hCPU.gpr[22] != 0 || queue7C > 0) {
        // PPCInterpreter_relinquishTimeslice comes with the PPC scheduler
        unimplemented!("PPCInterpreter_relinquishTimeslice is not ported");
    }
    hCPU.gpr[dst] = hCPU.gpr[29];
    hCPU.instruction_pointer = hCPU.instruction_pointer.wrapping_add(4);
}

/// `hleExport_ffl_swapEndianFloatArray`
pub fn hleExport_ffl_swapEndianFloatArray(hCPU: &mut PPCInterpreter_t) {
    let valueArray = hCPU.gpr[3];
    #[allow(clippy::cast_possible_wrap)]
    let valueCount = hCPU.gpr[4] as i32;
    let p = memory_get_pointer_from_virtual_offset(valueArray).cast::<u32>();
    for i in 0..usize::try_from(valueCount.max(0)).unwrap_or(0) {
        // SAFETY: the guest passes valueCount words at valueArray
        unsafe { p.add(i).write_unaligned(p.add(i).read_unaligned().swap_bytes()) };
    }
    osLib_returnFromFunction(hCPU, 0);
}

/// `hleExport_xcx_enterCriticalSection`
pub fn hleExport_xcx_enterCriticalSection(_hCPU: &mut PPCInterpreter_t) {
    // needs coreinit::OSGetCurrentThread and PPCCore_switchToScheduler
    unimplemented!("hleExport_xcx_enterCriticalSection: the PPC scheduler is not ported");
}

/// `_loadGamePatchAPI`
pub fn GamePatch_registerHLE() {
    osLib_addFunction("hle", "h000000001", hleExport_breathOfTheWild_busyLoop);
    osLib_addFunction("hle", "h000000002", hleExport_breathOfTheWild_busyLoop2);
    osLib_addFunction("hle", "h000000003", hleExport_ffl_swapEndianFloatArray);
    osLib_addFunction("hle", "h000000004", hleExport_xcx_enterCriticalSection);
}
