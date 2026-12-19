//! Port of `src/Cafe/OS/libs/coreinit/coreinit_SysHeap.cpp`: the guest's system heap (an ExpHeap
//! in the system area). Not the loader's `OSAllocFromSystem` of coreinit_Init.cpp.
use super::coreinit_mem::{MEM_HEAP_OPTION_THREADSAFE, coreinit_allocFromSysArea};
use super::coreinit_mem_exp_heap::{MEMAllocFromExpHeapEx, MEMCreateExpHeapEx, MEMFreeToExpHeap};
use super::coreinit_thread::OSIsSchedulerActive;
use crate::cafe::os::common::os_util::MEMPTR;
use crate::cafe_export_register;
use crate::cemu::logging::cemu_logging::LogType;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

/// `_sysHeapHandle`
static _sysHeapHandle: AtomicU32 = AtomicU32::new(0);
/// `_sysHeapAllocCounter`
static _sysHeapAllocCounter: AtomicI32 = AtomicI32::new(0);
/// `_sysHeapFreeCounter`
static _sysHeapFreeCounter: AtomicI32 = AtomicI32::new(0);

/// `heapBaseAddress`
static heapBaseAddress: AtomicU32 = AtomicU32::new(0);

/// `OSAllocFromSystem`
pub fn OSAllocFromSystem(size: u32, alignment: u32) -> MEMPTR {
    _sysHeapAllocCounter.fetch_add(1, Ordering::Relaxed);
    MEMPTR(MEMAllocFromExpHeapEx(_sysHeapHandle.load(Ordering::Acquire), size, alignment.cast_signed()))
}

/// `OSFreeToSystem`
pub fn OSFreeToSystem(ptr: MEMPTR) {
    _sysHeapFreeCounter.fetch_add(1, Ordering::Relaxed);
    if !OSIsSchedulerActive() {
        return;
    }
    MEMFreeToExpHeap(_sysHeapHandle.load(Ordering::Acquire), ptr.0);
}

/// `InitSysHeap` (called from coreinit_start on a guest thread)
pub fn InitSysHeap() {
    let sysHeapSize = 8 * 1024 * 1024; // actual size is unknown
    if heapBaseAddress.load(Ordering::Acquire) == 0 {
        heapBaseAddress.store(coreinit_allocFromSysArea(sysHeapSize, 0x1000), Ordering::Release);
    }
    _sysHeapHandle.store(
        MEMCreateExpHeapEx(heapBaseAddress.load(Ordering::Acquire), sysHeapSize, MEM_HEAP_OPTION_THREADSAFE),
        Ordering::Release,
    );
    _sysHeapAllocCounter.store(0, Ordering::Relaxed);
    _sysHeapFreeCounter.store(0, Ordering::Relaxed);
}

/// `coreinit::InitializeSysHeap`
pub fn InitializeSysHeap() {
    cafe_export_register!("coreinit", OSAllocFromSystem, LogType::CoreinitMem);
    cafe_export_register!("coreinit", OSFreeToSystem, LogType::CoreinitMem);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 8 MiB system heap in the system area: Cemu's capture has
    /// `A 00800000 00001000 0e50e000` for it.
    #[test]
    fn sys_heap_allocates() {
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::cafe::hw::mmu::mmu::memory_init();
        crate::cafe::os::libs::coreinit::coreinit_thread::with_test_thread(|| {
            InitSysHeap();
            let base = heapBaseAddress.load(Ordering::Acquire);
            assert_eq!(base & 0xFFF, 0);
            let a = OSAllocFromSystem(0x100, 0x40);
            // header 0x54, free block header 0x14, then aligned to 0x40
            assert_eq!(a.0, base.wrapping_add(0x80));
        });
    }
}
