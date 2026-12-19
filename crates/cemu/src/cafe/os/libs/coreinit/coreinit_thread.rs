//! Port of `src/Cafe/OS/libs/coreinit/coreinit_Thread.h` / `coreinit_Thread.cpp`.
//!
//! So far: the guest structures, the current thread of each core and the priority update used by
//! spinlocks. The scheduler (thread creation, run queues, fibers) is not ported yet.
//!
//! Guest pointers (`MEMPTR`) and `betype` members are big endian; members Cemu declares as plain
//! `uint32` / `MPTR` / `uint64` are stored in host order, as in Cemu.
use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::ppc_interpreter_get_current_instance;
use crate::cafe::hw::espresso::r#const::CORE_COUNT;
use crate::cafe::hw::mmu::mmu::{MPTR, memory_get_pointer_from_virtual_offset};
use crate::common::betype::{sint32be, uint16be, uint32be, uint64be};
use std::mem::offset_of;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const CORES: usize = CORE_COUNT as usize;

/// `OSContextRegFPSCR_t`: FPSCR is a 32bit register but it's stored as a 64bit double
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSContextRegFPSCR_t {
    pub padding: uint32be,
    pub fpscr: uint32be,
}

/// `OSContext_t`
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct OSContext_t {
    /* +0x000 */ pub magic0: uint32be,
    /* +0x004 */ pub magic1: uint32be,
    /* +0x008 */ pub gpr: [u32; 32],
    /* +0x088 */ pub cr: u32,
    /* +0x08C */ pub lr: u32,
    /* +0x090 */ pub ctr: u32,
    /* +0x094 */ pub xer: u32,
    /* +0x098 */ pub srr0: u32,
    /* +0x09C */ pub srr1: u32,
    /* +0x0A0 */ pub dsi_dsisr: u32,
    /* +0x0A4 */ pub dsi_dar: u32,
    /* +0x0A8 */ pub ukn0A8: u32,
    /* +0x0AC */ pub ukn0AC: u32,
    /* +0x0B0 */ pub fpscr: OSContextRegFPSCR_t,
    /* +0x0B8 */ pub fp_ps0: [uint64be; 32],
    /* +0x1B8 */ pub boostCount: uint16be,
    /* +0x1BA */ pub state: u16, // OS_CONTEXT_STATE_*
    /* +0x1BC */ pub gqr: [u32; 8], // GQR/UGQR
    /* +0x1DC */ pub upir: uint32be, // set to current core index
    /* +0x1E0 */ pub fp_ps1: [uint64be; 32],
    /* +0x2E0 */ pub coretime: [uint64be; 3],
    /* +0x2F8 */ pub starttime: uint64be,
    /* +0x300 */ pub ghs_errno: sint32be, // returned by __gh_errno_ptr() (used by socketlasterr)
    /* +0x304 */ pub affinity: uint32be,
    /* +0x308 */ pub upmc1: uint32be,
    /* +0x30C */ pub upmc2: uint32be,
    /* +0x310 */ pub upmc3: uint32be,
    /* +0x314 */ pub upmc4: uint32be,
    /* +0x318 */ pub ummcr0: uint32be,
    /* +0x31C */ pub ummcr1: uint32be,
}
const _: () = assert!(size_of::<OSContext_t>() == 0x320);
const _: () = assert!(offset_of!(OSContext_t, boostCount) == 0x1B8);
const _: () = assert!(offset_of!(OSContext_t, fp_ps1) == 0x1E0);
const _: () = assert!(offset_of!(OSContext_t, ghs_errno) == 0x300);

impl OSContext_t {
    pub const OS_CONTEXT_MAGIC_0: u32 = 0x4f53_436f; // "OSCo"
    pub const OS_CONTEXT_MAGIC_1: u32 = 0x6e74_7874; // "ntxt"

    /// `checkMagic`
    pub fn checkMagic(&self) -> bool {
        self.magic0.value() == Self::OS_CONTEXT_MAGIC_0 && self.magic1.value() == Self::OS_CONTEXT_MAGIC_1
    }

    /// `SetContextMagic`
    pub fn SetContextMagic(&mut self) {
        self.magic0.set(Self::OS_CONTEXT_MAGIC_0);
        self.magic1.set(Self::OS_CONTEXT_MAGIC_1);
    }

    /// `hasCoreAffinitySet`
    pub fn hasCoreAffinitySet(&self, coreIndex: u32) -> bool {
        (self.affinity.value().wrapping_shr(coreIndex) & 1) != 0
    }

    /// `setAffinity`
    pub fn setAffinity(&mut self, mask: u32) {
        self.affinity.set(mask & 7);
    }

    /// `getAffinity`
    pub fn getAffinity(&self) -> u32 {
        self.affinity.value()
    }
}

/// `crt_t`
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct crt_t {
    /* +0x000 | +0x3A0 */ pub ukn000: [u32; 0x68 / 4],
    /* +0x068 | +0x408 */ pub eh_globals: uint32be,
    /* +0x06C | +0x40C */ pub eh_mem_manage: [u32; 9], // struct
    /* +0x090 | +0x430 */ pub eh_store_globals: [MPTR; 6],
    /* +0x0A8 | +0x448 */ pub eh_store_globals_tdeh: [MPTR; 76],
}
const _: () = assert!(size_of::<crt_t>() == 0x1D8);

/// `OSThreadLink`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSThreadLink {
    pub next: uint32be,
    pub prev: uint32be,
}
const _: () = assert!(size_of::<OSThreadLink>() == 8);

/// `OSThreadQueueInternal` (`OSThreadQueueSmall` has no extra members)
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSThreadQueueInternal {
    pub head: uint32be,
    pub tail: uint32be,
}
const _: () = assert!(size_of::<OSThreadQueueInternal>() == 8);

impl OSThreadQueueInternal {
    /// `isEmpty`
    pub fn isEmpty(&self) -> bool {
        self.head.value() == 0
    }
}

/// `OSThreadQueueSmall`
pub type OSThreadQueueSmall = OSThreadQueueInternal;

/// `OSThreadQueue`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSThreadQueue {
    pub head: uint32be,
    pub tail: uint32be,
    pub userData: uint32be,
    pub ukn0C: uint32be,
}
const _: () = assert!(size_of::<OSThreadQueue>() == 0x10);

/// `OSMutex`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSMutex {
    /* +0x00 */ pub magic: u32,
    /* +0x04 */ pub userData: uint32be,
    /* +0x08 */ pub ukn08: uint32be,
    /* +0x0C */ pub threadQueue: OSThreadQueue,
    /* +0x1C */ pub owner: uint32be,
    /* +0x20 */ pub lockCount: sint32be,
    /* +0x24 */ pub next: uint32be,
    /* +0x28 */ pub prev: uint32be,
}
const _: () = assert!(size_of::<OSMutex>() == 0x2C);

/// `OSMutexQueue`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSMutexQueue {
    pub head: uint32be,
    pub tail: uint32be,
    pub ukn08: uint32be,
    pub ukn0C: uint32be,
}
const _: () = assert!(size_of::<OSMutexQueue>() == 0x10);

/// `OSFastMutexLink`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSFastMutexLink {
    pub next: uint32be,
    pub prev: uint32be,
}

/// `OSFastMutex`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSFastMutex {
    /* +0x00 */ pub magic: uint32be,
    /* +0x04 */ pub userData: uint32be,
    /* +0x08 */ pub contendedState: uint32be, // tracks current contention state
    /* +0x0C */ pub threadQueueSmall: OSThreadQueueSmall,
    /* +0x14 */ pub ownedLink: OSFastMutexLink, // part of thread->fastMutexOwnedQueue
    /* +0x1C */ pub owner: uint32be,
    /* +0x20 */ pub lockCount: uint32be,
    /* +0x24 */ pub contendedLink: OSFastMutexLink,
}
const _: () = assert!(size_of::<OSFastMutex>() == 0x2C);

/// `OSEvent::EVENT_MODE`
pub const EVENT_MODE_MANUAL: u32 = 0;
pub const EVENT_MODE_AUTO: u32 = 1;
/// `OSEvent::EVENT_STATE`
pub const EVENT_STATE_NOT_SIGNALED: u32 = 0;
pub const EVENT_STATE_SIGNALED: u32 = 1;

/// `OSEvent`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSEvent {
    /* +0x00 */ pub magic: uint32be, // 'eVnT'
    /* +0x04 */ pub userData: uint32be,
    /* +0x08 */ pub ukn08: uint32be,
    /* +0x0C */ pub state: uint32be, // EVENT_STATE
    /* +0x10 */ pub threadQueue: OSThreadQueue,
    /* +0x20 */ pub mode: uint32be, // EVENT_MODE
}
const _: () = assert!(size_of::<OSEvent>() == 0x24);

/// `OSRendezvous`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSRendezvous {
    pub coreHit: [uint32be; 3],
    pub userData: uint32be,
}
const _: () = assert!(size_of::<OSRendezvous>() == 0x10);

/// `OSCond`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSCond {
    pub magic: uint32be,
    pub userData: uint32be,
    pub ukn08: uint32be,
    pub threadQueue: OSThreadQueue,
}
const _: () = assert!(size_of::<OSCond>() == 0x1C);

/// `OSSemaphore`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSSemaphore {
    pub magic: uint32be,
    pub userData: uint32be,
    pub ukn08: uint32be,
    pub count: sint32be,
    pub threadQueue: OSThreadQueue,
}
const _: () = assert!(size_of::<OSSemaphore>() == 0x20);

/// `OSFastCond`
pub type OSFastCond = OSCond;

/// `OSTLSBlock`
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct OSTLSBlock {
    pub addr: MPTR,
    pub ukn04: u32,
}
const _: () = assert!(size_of::<OSTLSBlock>() == 8);

/// `OSThread_t::THREAD_TYPE`
pub const TYPE_DRIVER: u32 = 0;
pub const TYPE_IO: u32 = 1;
pub const TYPE_APP: u32 = 2;

/// `OSThread_t::THREAD_STATE`
pub const STATE_NONE: u8 = 0;
pub const STATE_READY: u8 = 1;
pub const STATE_RUNNING: u8 = 2;
pub const STATE_WAITING: u8 = 4;
pub const STATE_MORIBUND: u8 = 8;

/// `OSThread_t::ATTR_BIT`
pub const ATTR_AFFINITY_CORE0: u32 = 0x1;
pub const ATTR_AFFINITY_CORE1: u32 = 0x2;
pub const ATTR_AFFINITY_CORE2: u32 = 0x4;
pub const ATTR_DETACHED: u32 = 0x8;
pub const ATTR_UKN_010: u32 = 0x10;

/// `OSThread_t::REQUEST_FLAG_BIT`
pub const REQUEST_FLAG_NONE: u32 = 0;
pub const REQUEST_FLAG_SUSPEND: u32 = 1;
pub const REQUEST_FLAG_CANCEL: u32 = 2;

/// `OSThread_t`
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct OSThread_t {
    /* +0x000 */ pub context: OSContext_t,
    /* +0x320 */ pub magic: uint32be, // "tHrD" (0x74487244)
    /* +0x324 */ pub state: u8, // THREAD_STATE
    /* +0x325 */ pub attr: u8,
    /* +0x326 */ pub id: uint16be, // Warriors Orochi 3 uses this to identify threads
    /* +0x328 */ pub suspendCounter: sint32be,
    /* +0x32C */ pub effectivePriority: sint32be, // effective priority (lower is higher)
    /* +0x330 */ pub basePriority: sint32be, // base priority (lower is higher)
    /* +0x334 */ pub exitValue: uint32be, // set by OSExitThread() or by returning from the thread entrypoint
    /* +0x338 */ pub currentRunQueue: [uint32be; CORES], // the OSThreadQueue on which this thread is (null if not in queue)
    /* +0x344 */ pub linkRun: [OSThreadLink; CORES],
    // general wait queue / thread dependency queue
    /* +0x35C */ pub currentWaitQueue: uint32be, // shared between OSThreadQueue and OSThreadQueueSmall
    /* +0x360 */ pub waitQueueLink: OSThreadLink,
    /* +0x368 */ pub joinQueue: OSThreadQueue,
    /* +0x378 */ pub waitingForMutex: uint32be, // set when thread is waiting for OSMutex to unlock
    /* +0x37C */ pub mutexQueue: OSMutexQueue,
    /* +0x38C */ pub activeThreadChain: OSThreadLink, // queue of active threads (g_activeThreadQueue)
    /* +0x394 */ pub stackBase: uint32be, // upper limit of stack
    /* +0x398 */ pub stackEnd: uint32be, // lower limit of stack
    /* +0x39C */ pub entrypoint: uint32be,
    /* +0x3A0 */ pub crt: crt_t,
    /* +0x578 */ pub alarmRelatedUkn: i32,
    /* +0x57C */ pub specificArray: [uint32be; 16],
    /* +0x5BC */ pub r#type: uint32be, // THREAD_TYPE
    /* +0x5C0 */ pub threadName: uint32be,
    /* +0x5C4 */ pub waitAlarm: uint32be, // used only by OSWaitEventWithTimeout/OSSignalEvent ?
    /* +0x5C8 */ pub userStackPointer: u32,
    /* +0x5CC */ pub cleanupCallback: uint32be,
    /* +0x5D0 */ pub deallocatorFunc: uint32be,
    /* +0x5D4 */ pub stateFlags: u32, // if 1 -> Cancel/Suspension not allowed, if 0 -> Cancel/Suspension allowed
    /* +0x5D8 */ pub requestFlags: uint32be, // REQUEST_FLAG_BIT
    /* +0x5DC */ pub pendingSuspend: i32,
    /* +0x5E0 */ pub suspendResult: i32,
    /* +0x5E4 */ pub suspendQueue: OSThreadQueue,
    /* +0x5F4 */ pub _padding5F4: u32,
    /* +0x5F8 */ pub quantumTicks: uint64be,
    /* +0x600 */ pub coretimeSumQuantumStart: u64,
    /* +0x608 */ pub wakeUpCount: uint64be, // number of times the thread entered running state
    /* +0x610 */ pub totalCycles: uint64be, // sum of cycles this thread was active since it was created
    /* +0x618 */ pub wakeUpTime: uint64be, // time when thread first became active
    /* +0x620 */ pub wakeTimeRelatedUkn1: u64,
    /* +0x628 */ pub wakeTimeRelatedUkn2: u64,
    // set via OSSetExceptionCallback
    /* +0x630 */ pub dsiCallback: [MPTR; CORES],
    /* +0x63C */ pub isiCallback: [MPTR; CORES],
    /* +0x648 */ pub programCallback: [MPTR; CORES],
    /* +0x654 */ pub perfMonCallback: [MPTR; CORES],
    /* +0x660 */ pub ukn660: u32,
    // TLS
    /* +0x664 */ pub numAllocatedTLSBlocks: u16,
    /* +0x666 */ pub tlsStatus: i16,
    /* +0x668 */ pub tlsBlocks: uint32be,
    /* +0x66C */ pub waitingForFastMutex: uint32be,
    /* +0x670 */ pub contendedFastMutex: OSFastMutexLink,
    /* +0x678 */ pub ownedFastMutex: OSFastMutexLink,
    /* +0x680 */ pub alignmentExceptionCallback: [uint32be; CORES],
    /* +0x68C */ pub padding68C: [u32; 20 / 4],
}
const _: () = assert!(size_of::<OSThread_t>() == 0x6A0);
const _: () = assert!(offset_of!(OSThread_t, linkRun) == 0x344);
const _: () = assert!(offset_of!(OSThread_t, crt) == 0x3A0);
const _: () = assert!(offset_of!(OSThread_t, specificArray) == 0x57C);
const _: () = assert!(offset_of!(OSThread_t, stateFlags) == 0x5D4);
const _: () = assert!(offset_of!(OSThread_t, quantumTicks) == 0x5F8);
const _: () = assert!(offset_of!(OSThread_t, dsiCallback) == 0x630);
const _: () = assert!(offset_of!(OSThread_t, tlsBlocks) == 0x668);
const _: () = assert!(offset_of!(OSThread_t, alignmentExceptionCallback) == 0x680);

impl OSThread_t {
    pub const MAGIC_THREAD: u32 = 0x7448_7244; // "tHrD"

    /// `GetTypePriorityBase`
    pub const fn GetTypePriorityBase(threadType: u32) -> i32 {
        match threadType {
            TYPE_IO => 32,
            TYPE_APP => 64,
            _ => 0,
        }
    }

    /// `SetThreadMagic`
    pub fn SetThreadMagic(&mut self) {
        self.magic.set(Self::MAGIC_THREAD);
    }

    /// `IsValidMagic`
    pub fn IsValidMagic(&self) -> bool {
        self.magic.value() == Self::MAGIC_THREAD && self.context.checkMagic()
    }
}

/// `g_isMulticoreMode`
pub static g_isMulticoreMode: AtomicBool = AtomicBool::new(false);

/// `__CemuIsMulticoreMode`
pub fn __CemuIsMulticoreMode() -> bool {
    g_isMulticoreMode.load(Ordering::Relaxed)
}

/// `__currentCoreThread` (guest addresses instead of host pointers)
static __currentCoreThread: [AtomicU32; CORES] = [const { AtomicU32::new(0) }; CORES];

/// `OSSetCurrentThread`
pub fn OSSetCurrentThread(coreIndex: u32, thread: MPTR) {
    if let Some(slot) = __currentCoreThread.get(coreIndex as usize) {
        slot.store(thread, Ordering::Release);
    }
}

/// `OSGetCurrentThread` (the guest address; 0 without a PPC instance)
pub fn OSGetCurrentThread() -> MPTR {
    let currentInstance = ppc_interpreter_get_current_instance();
    if currentInstance.is_null() {
        return 0;
    }
    // SAFETY: the calling thread's PPC instance
    let upir = unsafe { (*currentInstance).spr.UPIR };
    __currentCoreThread[upir as usize].load(Ordering::Acquire)
}

/// The host view of a guest thread
///
/// # Safety
/// `thread` must be the address of an `OSThread_t` in mapped guest memory that nothing else
/// accesses during the borrow.
pub unsafe fn thread_mut<'a>(thread: MPTR) -> &'a mut OSThread_t {
    // SAFETY: as documented
    unsafe { &mut *memory_get_pointer_from_virtual_offset(thread).cast::<OSThread_t>() }
}

/// `__OSUpdateThreadEffectivePriority`
pub fn __OSUpdateThreadEffectivePriority(thread: &mut OSThread_t) {
    if thread.context.boostCount.value() != 0 {
        // temporarily boosted threads have their priority set to 0 (maximum)
        thread.effectivePriority.set(0);
        return;
    }
    thread.effectivePriority = thread.basePriority;
}

/// `OSYieldThread`. Needs the scheduler (`PPCCore_switchToScheduler`), which is not ported yet.
pub fn OSYieldThread() {
    unimplemented!("OSYieldThread: the coreinit scheduler is not ported yet")
}

/// Test scaffolding: runs `f` on a PPC instance of core 0 whose current guest thread is a zeroed
/// `OSThread_t` in the system area, with coreinit's static data allocated (as after `RPLMapped`).
#[cfg(test)]
pub fn with_test_thread<R>(f: impl FnOnce() -> R) -> R {
    use super::coreinit::g_coreinitStaticData;
    use super::coreinit_mem::{coreinit_allocFromSysArea, coreinit_freeToSysArea};
    use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::ppc_interpreter_set_current_instance;
    use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
    let allocated_here = !g_coreinitStaticData.IsAllocated();
    if allocated_here {
        g_coreinitStaticData.Allocate();
    }
    let thread = coreinit_allocFromSysArea(size_of::<OSThread_t>() as u32, 32);
    // SAFETY: the new block
    unsafe { std::ptr::write_bytes(memory_get_pointer_from_virtual_offset(thread), 0, size_of::<OSThread_t>()) };
    let mut cpu = PPCInterpreter_t { core_interrupt_mask: 1, ..PPCInterpreter_t::default() };
    cpu.spr.UPIR = 0;
    ppc_interpreter_set_current_instance(&raw mut cpu);
    OSSetCurrentThread(0, thread);
    let r = f();
    OSSetCurrentThread(0, 0);
    ppc_interpreter_set_current_instance(std::ptr::null_mut());
    coreinit_freeToSysArea(thread);
    if allocated_here {
        g_coreinitStaticData.Deallocate();
    }
    r
}

/// `sSchedulerActive`
pub static sSchedulerActive: AtomicBool = AtomicBool::new(false);

/// `OSIsSchedulerActive`
pub fn OSIsSchedulerActive() -> bool {
    sSchedulerActive.load(Ordering::SeqCst)
}
