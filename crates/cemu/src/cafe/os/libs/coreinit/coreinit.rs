//! Port of `src/Cafe/OS/libs/coreinit/coreinit.cpp` (so far: `InitializeCore`, the static data and
//! the start of `RPLMapped`).
use crate::cafe::hw::espresso::r#const::CORE_COUNT;
use crate::cafe::hw::espresso::interpreter::ppc_interpreter_main::ppc_interpreter_get_current_instance;
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::memory_get_pointer_from_virtual_offset;
use crate::cafe::os::common::os_common::{osLib_addFunction, osLib_returnFromFunction};
use crate::cafe_export_register;
use crate::common::betype::uint32be;
use crate::common::cafe_static_var::{CafeStaticData, CafeStaticVarBase, Mode};
use crate::cafe::os::common::os_common::osLib_addVirtualPointer;
use crate::cafe::os::libs::coreinit::coreinit_mem::coreinit_allocFromSysArea;
use crate::cafe::os::libs::coreinit::coreinit_scheduler::InitializeSchedulerLock;
use crate::cafe::os::libs::coreinit::coreinit_sys_heap::InitializeSysHeap;
use crate::cafe::os::rpl::cos_module::COSModule;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU32, Ordering};
use crate::cemu::logging::cemu_logging::LogType;

fn current() -> &'static PPCInterpreter_t {
    let p = ppc_interpreter_get_current_instance();
    assert!(!p.is_null(), "coreinit: no PPC instance on this thread");
    // SAFETY: the instance of the calling PPC thread
    unsafe { &*p }
}

/// `PPCInterpreter_getCoreIndex`
fn core_index(hCPU: &PPCInterpreter_t) -> u32 {
    hCPU.spr.UPIR
}

/// `OSGetCoreId`
pub fn OSGetCoreId() -> i32 {
    core_index(current()).cast_signed()
}

/// `OSGetCoreCount`
pub fn OSGetCoreCount() -> u32 {
    CORE_COUNT.cast_unsigned()
}

/// `OSIsDebuggerInitialized`
pub const fn OSIsDebuggerInitialized() -> u32 {
    0
}

/// `OSIsDebuggerPresent`
pub const fn OSIsDebuggerPresent() -> u32 {
    0
}

/// `OSGetConsoleType`
pub const fn OSGetConsoleType() -> u32 {
    0x0300_0050
}

/// `OSGetMainCoreId`
pub const fn OSGetMainCoreId() -> u32 {
    1
}

/// `OSIsMainCore`
pub fn OSIsMainCore() -> bool {
    OSGetCoreId().cast_unsigned() == OSGetMainCoreId()
}

/// `OSGetStackPointer`
pub fn OSGetStackPointer() -> u32 {
    current().gpr[1]
}

/// `coreinitExport_ENVGetEnvironmentVariable`
pub fn coreinitExport_ENVGetEnvironmentVariable(hCPU: &mut PPCInterpreter_t) {
    let outputString = memory_get_pointer_from_virtual_offset(hCPU.gpr[4]);
    let outputStringMaxLen = hCPU.gpr[5].cast_signed();
    // also return the string "" just in case
    if outputStringMaxLen > 0 {
        // SAFETY: the guest passes a buffer of outputStringMaxLen bytes
        unsafe { outputString.write(0) };
    }
    osLib_returnFromFunction(hCPU, 1);
}

/// `OSIsOffBoot`
pub const fn OSIsOffBoot() -> bool {
    true
}

/// `OSGetBootPMFlags`
pub fn OSGetBootPMFlags() -> u32 {
    cemu_log_debug!(LogType::Force, "OSGetBootPMFlags() - placeholder");
    0
}

/// `OSGetSystemMode`
pub fn OSGetSystemMode() -> u32 {
    cemu_log_debug!(LogType::Force, "OSGetSystemMode() - placeholder");
    // if this returns 2, barista softlocks shortly after boot
    0
}

/// `OSPanic(file, lineNumber, msg)`. Cemu also logs a stack trace of the current thread.
pub fn OSPanic(
    file: crate::cafe::os::common::os_util::MEMPTR,
    lineNumber: i32,
    msg: crate::cafe::os::common::os_util::MEMPTR,
) {
    let s = |p: crate::cafe::os::common::os_util::MEMPTR| {
        // SAFETY: guest C strings
        unsafe { std::ffi::CStr::from_ptr(memory_get_pointer_from_virtual_offset(p.0).cast()) }
            .to_string_lossy()
            .into_owned()
    };
    cemu_log!(LogType::Force, "OSPanic!");
    cemu_log!(LogType::Force, "File: {}:{}", s(file), lineNumber);
    cemu_log!(LogType::Force, "Msg: {}", s(msg));
}

/// `coreinit::InitializeCore`
pub fn InitializeCore() {
    cafe_export_register!("coreinit", OSGetCoreId, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetCoreCount, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSIsDebuggerInitialized, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSIsDebuggerPresent, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetConsoleType, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetMainCoreId, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSIsMainCore, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetStackPointer, LogType::CoreinitThread);

    osLib_addFunction(
        "coreinit",
        "ENVGetEnvironmentVariable",
        coreinitExport_ENVGetEnvironmentVariable,
    );

    cafe_export_register!("coreinit", OSIsOffBoot, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetBootPMFlags, LogType::CoreinitThread);
    cafe_export_register!("coreinit", OSGetSystemMode, LogType::CoreinitThread);

    cafe_export_register!("coreinit", OSPanic, LogType::Placeholder);
}

/// Declares the placeholder variables and lists all variables in order. `use path;` lists a
/// variable defined in its ported file.
macro_rules! static_vars {
    (@list [$($acc:expr,)*]) => { &[$($acc,)*] };
    (@list [$($acc:expr,)*] $name:ident = $init:expr; $($rest:tt)*) => {
        static_vars!(@list [$($acc,)* &$name,] $($rest)*)
    };
    (@list [$($acc:expr,)*] use $path:path; $($rest:tt)*) => {
        static_vars!(@list [$($acc,)* $path.base(),] $($rest)*)
    };
    (@decl) => {};
    (@decl $name:ident = $init:expr; $($rest:tt)*) => {
        static $name: CafeStaticVarBase = $init;
        static_vars!(@decl $($rest)*);
    };
    (@decl use $path:path; $($rest:tt)*) => { static_vars!(@decl $($rest)*); };
    ($list:ident: $($body:tt)*) => {
        static_vars!(@decl $($body)*);
        static $list: &[&CafeStaticVarBase] = static_vars!(@list [] $($body)*);
    };
}

// The static variables of coreinit in Cemu's link order (`CEMU_SYSAREA` capture of BotW: 68
// variables, 0x38d9a0 bytes). Placeholders stand for files that are not ported yet.
static_vars! { COREINIT_STATIC_VARS:
    // coreinit_Thread.cpp
    g_activeThreadQueue = CafeStaticVarBase::placeholder(0x10, 32);
    g_coreRunQueue = CafeStaticVarBase::placeholder(0x30, 32);
    s_defaultThreads = CafeStaticVarBase::placeholder(0x13e0, 32);
    s_stack = CafeStaticVarBase::placeholder(0x30_0000, 32);
    terminatorThread0 = CafeStaticVarBase::placeholder(0x6a0, 32);
    threadStack0 = CafeStaticVarBase::placeholder(0x4000, 32);
    threadName0 = CafeStaticVarBase::placeholder(0x40, 32);
    semaphoreQueuedDeallocators0 = CafeStaticVarBase::placeholder(0x20, 32);
    terminatorThread1 = CafeStaticVarBase::placeholder(0x6a0, 32);
    threadStack1 = CafeStaticVarBase::placeholder(0x4000, 32);
    threadName1 = CafeStaticVarBase::placeholder(0x40, 32);
    semaphoreQueuedDeallocators1 = CafeStaticVarBase::placeholder(0x20, 32);
    terminatorThread2 = CafeStaticVarBase::placeholder(0x6a0, 32);
    threadStack2 = CafeStaticVarBase::placeholder(0x4000, 32);
    threadName2 = CafeStaticVarBase::placeholder(0x40, 32);
    semaphoreQueuedDeallocators2 = CafeStaticVarBase::placeholder(0x20, 32);
    _defaultThreadName = CafeStaticVarBase::placeholder(0xc0, 32);
    // coreinit_IPC.cpp
    s_ipcResourceBuffers = CafeStaticVarBase::placeholder(0x4800, 0x40);
    s_ipcDriver = CafeStaticVarBase::placeholder(0x27c0, 0x40);
    gIPCThread = CafeStaticVarBase::placeholder(0x13e0, 32);
    _gIPCThreadStack = CafeStaticVarBase::placeholder(0xc000, 32);
    _gIPCThreadNameStorage = CafeStaticVarBase::placeholder(0x48, 32);
    gIPCThreadMsgQueue = CafeStaticVarBase::placeholder(0xb4, 32);
    _gIPCThreadSemaphoreStorage = CafeStaticVarBase::placeholder(0x900, 32);
    // coreinit_Alarm.cpp
    g_alarmEvent = CafeStaticVarBase::placeholder(0x24, 32);
    g_alarmThread = CafeStaticVarBase::placeholder(0x6a0, 32);
    _g_alarmThreadStack = CafeStaticVarBase::placeholder(0x2_0000, 32);
    _g_alarmThreadName = CafeStaticVarBase::placeholder(0x20, 32);
    // coreinit_Init.cpp
    g_preinitUserParam = CafeStaticVarBase::placeholder(0xc, 32);
    // coreinit_MEM.cpp
    use super::coreinit_mem::gHeapGlobalLock;
    gDefaultHeapAllocator = CafeStaticVarBase::placeholder(0x8, 32);
    // coreinit_GHS.cpp
    g_ghs_data = CafeStaticVarBase::placeholder(0x7dc, 32);
    _flockMutexArray = CafeStaticVarBase::placeholder(0x1130, 32);
    // coreinit_Synchronization.cpp
    g_rendezvousEvent = CafeStaticVarBase::placeholder(0x24, 32);
    // coreinit_MessageQueue.cpp
    g_systemMessageQueue = CafeStaticVarBase::placeholder(0x3c, 32);
    _systemMessageQueueArray = CafeStaticVarBase::placeholder(0x100, 32);
    // coreinit_FS.cpp
    s_fsGlobalMutex = CafeStaticVarBase::placeholder(0x2c, 32);
    _tempFSSpace = CafeStaticVarBase::placeholder(0x80, 0x40);
    s_fsaIpcPool = CafeStaticVarBase::placeholder(0x8, 32); // a host pointer in Cemu
    s_fsaIpcPoolBuffer = CafeStaticVarBase::placeholder(0x3_7500, 32);
    s_fsaIpcPoolBufferNumItems = CafeStaticVarBase::placeholder(0x4, 32);
    s_fsaStr_OK = CafeStaticVarBase::string(b"FSA_STATUS_OK\0");
    s_fsaStr_NOT_INIT = CafeStaticVarBase::string(b"FSA_STATUS_NOT_INIT\0");
    s_fsaStr_END_OF_DIRECTORY = CafeStaticVarBase::string(b"FSA_STATUS_END_OF_DIRECTORY\0");
    s_fsaStr_END_OF_FILE = CafeStaticVarBase::string(b"FSA_STATUS_END_OF_FILE\0");
    s_fsaStr_MAX_CLIENTS = CafeStaticVarBase::string(b"FSA_STATUS_MAX_CLIENTS\0");
    s_fsaStr_MAX_FILES = CafeStaticVarBase::string(b"FSA_STATUS_MAX_FILES\0");
    s_fsaStr_MAX_DIRS = CafeStaticVarBase::string(b"FSA_STATUS_MAX_DIRS\0");
    s_fsaStr_ALREADY_EXISTS = CafeStaticVarBase::string(b"FSA_STATUS_ALREADY_EXISTS\0");
    s_fsaStr_NOT_FOUND = CafeStaticVarBase::string(b"FSA_STATUS_NOT_FOUND\0");
    s_fsaStr_PERMISSION_ERROR = CafeStaticVarBase::string(b"FSA_STATUS_PERMISSION_ERROR\0");
    s_fsaStr_INVALID_PARAM = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_PARAM\0");
    s_fsaStr_INVALID_PATH = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_PATH\0");
    s_fsaStr_INVALID_BUFFER = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_BUFFER\0");
    s_fsaStr_INVALID_ALIGNMENT = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_ALIGNMENT\0");
    s_fsaStr_INVALID_CLIENT_HANDLE = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_CLIENT_HANDLE\0");
    s_fsaStr_INVALID_FILE_HANDLE = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_FILE_HANDLE\0");
    s_fsaStr_INVALID_DIR_HANDLE = CafeStaticVarBase::string(b"FSA_STATUS_INVALID_DIR_HANDLE\0");
    s_fsaStr_NOT_FILE = CafeStaticVarBase::string(b"FSA_STATUS_NOT_FILE\0");
    s_fsaStr_NOT_DIR = CafeStaticVarBase::string(b"FSA_STATUS_NOT_DIR\0");
    s_fsaStr_OUT_OF_RESOURCES = CafeStaticVarBase::string(b"FSA_STATUS_OUT_OF_RESOURCES\0");
    s_fsaStr_UNKNOWN = CafeStaticVarBase::string(b"FSA_STATUS_???\0");
    // coreinit_SystemInfo.cpp
    g_system_info = CafeStaticVarBase::placeholder(0x20, 32);
    // coreinit_MEM_ExpHeap.cpp
    gExpHeapDefaultAllocator = CafeStaticVarBase::placeholder(0x8, 32);
    // coreinit_Callbacks.cpp
    g_coreinitCallbackThread = CafeStaticVarBase::placeholder(0x6a0, 32);
    _g_coreinitCallbackThreadStack = CafeStaticVarBase::placeholder(0x1_0000, 32);
    g_asyncCallbackAsync = CafeStaticVarBase::placeholder(0x20, 32);
    _g_coreinitCBThreadName = CafeStaticVarBase::placeholder(0x20, 32);
}

/// `coreinit::g_coreinitStaticData`
pub static g_coreinitStaticData: CafeStaticData = CafeStaticData::new(Mode::COS, COREINIT_STATIC_VARS);

/// `CoreinitSharedData`: coreinit shared memory
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct CoreinitSharedData {
    pub MEMAllocFromDefaultHeap: uint32be,
    pub MEMAllocFromDefaultHeapEx: uint32be,
    pub MEMFreeToDefaultHeap: uint32be,
    pub __atexit_cleanup: uint32be,
    pub __stdio_cleanup: uint32be,
    pub __cpp_exception_init_ptr: uint32be,
    pub __cpp_exception_cleanup_ptr: uint32be,
}
const _: () = assert!(size_of::<CoreinitSharedData>() == 0x1c);

/// `gCoreinitData` (allocated once, kept across titles)
pub static gCoreinitData: AtomicU32 = AtomicU32::new(0);

/// `class : public COSModule` of coreinit.cpp
struct CoreinitModule;

impl COSModule for CoreinitModule {
    fn GetName(&self) -> &'static str {
        "coreinit"
    }

    fn RPLMapped(&self) {
        g_coreinitStaticData.Allocate();
        InitializeCore();
        InitializeSchedulerLock();
        InitializeSysHeap();

        // allocate coreinit global data
        if gCoreinitData.load(Ordering::Acquire) == 0 {
            gCoreinitData.store(
                coreinit_allocFromSysArea(size_of::<CoreinitSharedData>() as u32, 32),
                Ordering::Release,
            );
        }
        let data = gCoreinitData.load(Ordering::Acquire);
        // SAFETY: the shared data block in the system area
        unsafe {
            memory_get_pointer_from_virtual_offset(data)
                .cast::<CoreinitSharedData>()
                .write(CoreinitSharedData::default());
        }

        // coreinit weak links
        let field = |offset: usize| data.wrapping_add(offset as u32);
        osLib_addVirtualPointer("coreinit", "MEMAllocFromDefaultHeap", field(offset_of!(CoreinitSharedData, MEMAllocFromDefaultHeap)));
        osLib_addVirtualPointer("coreinit", "MEMAllocFromDefaultHeapEx", field(offset_of!(CoreinitSharedData, MEMAllocFromDefaultHeapEx)));
        osLib_addVirtualPointer("coreinit", "MEMFreeToDefaultHeap", field(offset_of!(CoreinitSharedData, MEMFreeToDefaultHeap)));
        osLib_addVirtualPointer("coreinit", "__atexit_cleanup", field(offset_of!(CoreinitSharedData, __atexit_cleanup)));
        osLib_addVirtualPointer("coreinit", "__stdio_cleanup", field(offset_of!(CoreinitSharedData, __stdio_cleanup)));
        osLib_addVirtualPointer("coreinit", "__cpp_exception_cleanup_ptr", field(offset_of!(CoreinitSharedData, __cpp_exception_cleanup_ptr)));
        osLib_addVirtualPointer("coreinit", "__cpp_exception_init_ptr", field(offset_of!(CoreinitSharedData, __cpp_exception_init_ptr)));

        // Not ported yet: PrepareGHSRuntime, MapThreadExports, the reset of activeThreadCount and
        // the submodules from InitializeMEM to InitializeOSScreen, expheap_load, miscInit,
        // OSGetSharedData, UCReadSysConfig. None of them allocates from the system area.
    }

    fn RPLUnmapped(&self) {
        // Not ported yet: ResetAsyncCallback, ResetFS
        g_coreinitStaticData.Deallocate();
    }
}

static COREINIT_MODULE: CoreinitModule = CoreinitModule;

/// `coreinit::GetModule`
pub fn GetModule() -> &'static dyn COSModule {
    &COREINIT_MODULE
}
