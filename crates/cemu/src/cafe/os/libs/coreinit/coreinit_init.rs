//! Port of `src/Cafe/OS/libs/coreinit/coreinit_Init.cpp` (so far: the global system allocator).
use super::coreinit_mem::{coreinit_allocFromSysArea, coreinit_freeToSysArea};
use crate::cafe::hw::mmu::mmu::MPTR;

/// `OSAllocFromSystem` (the global one in coreinit_Init.cpp, not `coreinit::OSAllocFromSystem`
/// of coreinit_SysHeap.cpp, which allocates from the guest's system ExpHeap)
pub fn OSAllocFromSystem(size: u32, alignment: u32) -> MPTR {
    coreinit_allocFromSysArea(size, alignment)
}

/// `OSFreeToSystem`
pub fn OSFreeToSystem(mem: MPTR) {
    coreinit_freeToSysArea(mem);
}
