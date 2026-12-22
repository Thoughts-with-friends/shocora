//! `coreinit.rpl`: the core of Cafe OS.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game calls         │   │ coreinit/mod.rs          │   │ threads, memory,   │
//! │ coreinit           │──►│ ──────────────────────── │──►│ files…             │
//! │                    │   │ coreinit: the OS core    │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! coreinit is the heart of Cafe OS: threads, memory heaps, files, timers and time. Its parts
//! live in the files of this folder. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
pub mod alarm;
pub mod atomic;
pub mod cache;
pub mod codegen;
pub mod core;
pub mod coroutine;
pub mod dynload;
pub mod exit;
pub mod fs;
pub mod hw_interface;
pub mod im;
pub mod ios;
pub mod ipc_buf;
pub mod lc;
pub mod mcp;
pub mod mem;
pub mod memory;
pub mod memory_mapping;
pub mod misc;
pub mod mp;
pub mod osscreen;
pub mod printf;
pub mod report;
pub mod settings;
pub mod shared_data;
pub mod static_data;
pub mod system;
pub mod system_info;
pub mod thread;
pub mod time;

use crate::{
    hle::HleExport,
    registry::{DataInit, HleDataExport},
};

/// Library name used in export tables.
pub const LIBRARY: &str = "coreinit";

/// coreinit state outside guest memory.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct CoreinitState {
    pub heaps: mem::HeapTable,
    pub alarms: alarm::Alarms,
    pub fs: fs::FsState,
    /// `OSThread` of the main thread.
    pub main_thread: u32,
    pub threads: thread::Scheduler,
    /// Default thread of each core (core 1's is the main thread).
    pub default_threads: [u32; 3],
    /// `OSGetSystemMessageQueue` result (0 until first call).
    pub system_message_queue: u32,
    /// `OSSystemInfo` returned by `OSGetSystemInfo` (0 until first call).
    pub system_info: u32,
    pub home_button_menu: bool,
    /// `(alloc, free)` function pointers set by `OSDynLoad_SetAllocator`.
    pub dynload_allocator: (u32, u32),
    /// `(alloc, free)` set by `OSDynLoad_SetTLSAllocator`.
    #[serde(default)]
    pub dynload_tls_allocator: (u32, u32),
    /// `(function, context)` pairs of `OSDynLoad_AddNotifyCallback`. No module is loaded
    /// later (every system library is HLE), so they are never called; see
    /// `OSDynLoad_Acquire` for the one allocation they cause.
    #[serde(default)]
    pub dynload_notify: Vec<(u32, u32)>,
    /// `(caller lr, caller sp)` of an `OSDynLoad_Acquire` waiting for the title's allocator,
    /// by thread.
    #[serde(default)]
    pub dynload_pending: std::collections::HashMap<u32, (u32, u32)>,
    pub locked_cache: lc::LockedCache,
    pub shared_data: shared_data::SharedData,
    pub mp: mp::MpState,
    pub unit_heaps: mem::unit_api::UnitHeaps,
    /// Function table of `MEMInitAllocatorForDefaultHeap` (0 until first call).
    pub default_allocator_functions: u32,
    /// Function table of `MEMInitAllocatorForExpHeap` (0 until first call).
    pub exp_allocator_functions: u32,
    pub errno: u32,
    /// Which of the per-file locks are taken.
    #[serde(default)]
    pub ghs_flock_used: [u64; 2],
    /// `OSAllocVirtAddr` ranges.
    #[serde(default)]
    pub virtual_ranges: memory_mapping::VirtualRanges,
    /// `OSScreen` buffers.
    #[serde(default)]
    pub osscreen: osscreen::OsScreen,
    /// Handle of the system heap behind `OSAllocFromSystem` (0 until first call).
    #[serde(default)]
    pub sys_heap: u32,
    /// `MEMSetFillValForHeap` values: allocated, freed, unused memory.
    #[serde(default = "default_heap_fill")]
    pub heap_fill: [u32; 3],
    /// Stack pointer and return address under each thread's running fibers.
    pub fibers: std::collections::HashMap<u32, Vec<(u32, u32)>>,
    pub serial_interface: hw_interface::SerialInterface,
    /// Initial thread-local storage of the RPX, copied per thread by `__tls_get_addr`.
    pub tls_image: Option<wiiu_rpl::TlsImage>,
}

/// Cemu's initial heap fill values.
const fn default_heap_fill() -> [u32; 3] {
    [0xC3C3_C3C3, 0xF3F3_F3F3, 0xD3D3_D3D3]
}

pub const EXPORTS: &[HleExport] = &[
    shared_data::OS_GET_SHARED_DATA,
    lc::LC_GET_MAX_SIZE,
    lc::LC_ALLOC,
    lc::LC_DEALLOC,
    lc::LC_GET_UNALLOCATED,
    lc::LC_GET_ALLOCATABLE_SIZE,
    lc::LC_HARDWARE_IS_AVAILABLE,
    lc::LC_ENABLE_DMA,
    lc::LC_DISABLE_DMA,
    lc::LC_IS_DMA_ENABLED,
    lc::LC_LOAD_DMA_BLOCKS,
    lc::LC_STORE_DMA_BLOCKS,
    lc::LC_WAIT_DMA_QUEUE,
    mp::MP_INIT_TASK,
    mp::MP_TERM_TASK,
    mp::MP_GET_TASK_INFO,
    mp::MP_GET_TASK_USER_DATA,
    mp::MP_SET_TASK_USER_DATA,
    mp::MP_INIT_TASK_Q,
    mp::MP_TERM_TASK_Q,
    mp::MP_RESET_TASK_Q,
    mp::MP_ENQUE_TASK,
    mp::MP_DEQUE_TASKS,
    mp::MP_DEQUE_TASK,
    mp::MP_START_TASK_Q,
    mp::MP_STOP_TASK_Q,
    mp::MP_GET_TASK_Q_INFO,
    mp::MP_WAIT_TASK_Q,
    mp::MP_WAIT_TASK_Q_WITH_TIMEOUT,
    mp::MP_RUN_TASKS_FROM_TASK_Q,
    mp::MP_RUN_TASK,
    mp::MP_TASK_RETURN,
    mem::block_api::MEM_INIT_BLOCK_HEAP,
    mem::block_api::MEM_DESTROY_BLOCK_HEAP,
    mem::block_api::MEM_ADD_BLOCK_HEAP_TRACKING,
    mem::block_api::MEM_GET_TRACKING_LEFT_IN_BLOCK_HEAP,
    mem::block_api::MEM_ALLOC_FROM_BLOCK_HEAP_EX,
    mem::block_api::MEM_FREE_TO_BLOCK_HEAP,
    mem::block_api::MEM_GET_ALLOCATABLE_SIZE_FOR_BLOCK_HEAP_EX,
    mem::block_api::MEM_GET_TOTAL_FREE_SIZE_FOR_BLOCK_HEAP,
    mem::unit_api::MEM_CREATE_UNIT_HEAP_EX,
    mem::unit_api::MEM_DESTROY_UNIT_HEAP,
    mem::unit_api::MEM_ALLOC_FROM_UNIT_HEAP,
    mem::unit_api::MEM_FREE_TO_UNIT_HEAP,
    mem::unit_api::MEM_COUNT_FREE_BLOCK_FOR_UNIT_HEAP,
    mem::unit_api::MEM_CALC_HEAP_SIZE_FOR_UNIT_HEAP,
    mem::unit_api::ALLOCATOR_DEFAULT_ALLOC,
    mem::unit_api::ALLOCATOR_DEFAULT_FREE,
    mem::unit_api::MEM_INIT_ALLOCATOR_FOR_DEFAULT_HEAP,
    mem::unit_api::ALLOCATOR_EXP_ALLOC,
    mem::unit_api::ALLOCATOR_EXP_FREE,
    mem::unit_api::MEM_INIT_ALLOCATOR_FOR_EXP_HEAP,
    mem::unit_api::MEM_ALLOC_FROM_ALLOCATOR,
    mem::unit_api::MEM_FREE_TO_ALLOCATOR,
    system::OS_ENABLE_INTERRUPTS,
    system::OS_IS_ADDRESS_RANGE_DC_VALID,
    system::OS_GET_CURRENT_CONTEXT,
    system::OS_SLEEP_THREAD,
    system::OS_WAKEUP_THREAD,
    system::OS_CONTINUE_THREAD,
    system::GHS_MTX_INIT,
    system::GHS_MTX_DST,
    system::GHS_MTX_LOCK,
    system::GHS_MTX_UNLOCK,
    system::GHS_FLOCK_PTR,
    system::GH_SET_ERRNO,
    system::GH_GET_ERRNO,
    system::GH_ERRNO_PTR,
    system::GET_EH_INIT_BLOCK,
    system::GET_EH_GLOBALS,
    system::GET_EH_MEM_MANAGE,
    system::GET_EH_STORE_GLOBALS,
    system::GET_EH_STORE_GLOBALS_TDEH,
    system::GHS_FLOCK_CREATE,
    system::GHS_FLOCK_DESTROY,
    system::GHS_FLOCK_FILE,
    system::GHS_FUNLOCK_FILE,
    system::OS_SWITCH_FIBER_EX,
    system::OS_SWITCH_FIBER,
    system::FIBER_RETURN,
    system::OS_V_REPORT,
    system::COS_WARN,
    system::COS_V_REPORT,
    system::OS_LOG_PRINTF,
    system::OS_GET_PROCESS_SDK_VERSION,
    system::OS_DRIVER_REGISTER,
    system::OS_DRIVER_DEREGISTER,
    alarm::OS_INIT_ALARM_QUEUE,
    alarm::OS_INIT_ALARM_QUEUE_EX,
    alarm::OS_SET_ALARM_EX,
    alarm::OS_SET_PERIODIC_ALARM_EX,
    alarm::OS_GET_ALARM_FROM_QUEUE,
    alarm::OS_CREATE_ALARM,
    alarm::OS_CREATE_ALARM_EX,
    alarm::OS_SET_ALARM,
    alarm::OS_SET_PERIODIC_ALARM,
    alarm::OS_CANCEL_ALARM,
    alarm::OS_CANCEL_ALARMS,
    alarm::OS_SET_ALARM_TAG,
    alarm::OS_SET_ALARM_USER_DATA,
    alarm::OS_GET_ALARM_USER_DATA,
    hw_interface::OS_READ_REGISTER_32_EX,
    hw_interface::OS_READ_REGISTER_32,
    hw_interface::OS_WRITE_REGISTER_16,
    hw_interface::OS_WRITE_REGISTER_32,
    hw_interface::OS_MODIFY_REGISTER_16,
    hw_interface::OS_WRITE_REGISTER_32_EX,
    hw_interface::OS_READ_REGISTER_16,
    cache::OS_MEMORY_BARRIER,
    cache::OS_COHERENCY_BARRIER,
    cache::OS_IS_DEBUGGER_PRESENT,
    cache::DC_FLUSH_RANGE,
    cache::DC_FLUSH_RANGE_NO_SYNC,
    cache::DC_STORE_RANGE,
    cache::DC_STORE_RANGE_NO_SYNC,
    cache::DC_INVALIDATE_RANGE,
    cache::DC_TOUCH_RANGE,
    cache::IC_INVALIDATE_RANGE,
    cache::DC_ZERO_RANGE,
    cache::OS_ENFORCE_INORDER_IO,
    cache::OS_GET_CONSOLE_TYPE,
    cache::BSP_GET_HARDWARE_VERSION,
    fs::api::FS_SET_CMD_PRIORITY,
    core::OS_GET_CORE_ID,
    core::OS_GET_CORE_COUNT,
    core::OS_GET_MAIN_CORE_ID,
    core::OS_IS_MAIN_CORE,
    core::OS_GET_SYSTEM_INFO,
    core::OS_IS_DEBUGGER_INITIALIZED,
    core::NOP,
    dynload::OS_DYN_LOAD_ACQUIRE,
    dynload::DYN_LOAD_NOTIFY_ALLOC_RETURN,
    dynload::OS_DYN_LOAD_FIND_EXPORT,
    dynload::OS_DYN_LOAD_RELEASE,
    dynload::OS_DYN_LOAD_SET_ALLOCATOR,
    dynload::OS_DYN_LOAD_GET_ALLOCATOR,
    dynload::OS_DYN_LOAD_SET_TLS_ALLOCATOR,
    dynload::OS_DYN_LOAD_GET_TLS_ALLOCATOR,
    dynload::OS_DYN_LOAD_IS_MODULE_LOADED,
    dynload::OS_DYN_LOAD_GET_MODULE_NAME,
    dynload::OS_DYN_LOAD_GET_NUMBER_OF_RPLS,
    dynload::OS_DYN_LOAD_GET_RPL_INFO,
    dynload::OS_DYN_LOAD_ADD_NOTIFY_CALLBACK,
    dynload::OS_DYN_LOAD_DEL_NOTIFY_CALLBACK,
    exit::EXIT,
    exit::UNDERSCORE_EXIT,
    exit::PPC_EXIT,
    exit::OS_FATAL,
    exit::OS_RESTART_GAME,
    exit::OS_LAUNCH_TITLE_BY_PATHL,
    fs::api::FS_INIT,
    fs::api::FS_SHUTDOWN,
    fs::api::FS_ADD_CLIENT,
    fs::api::FS_ADD_CLIENT_EX,
    fs::api::FS_DEL_CLIENT,
    fs::api::FS_GET_CLIENT_NUM,
    fs::api::FS_INIT_CMD_BLOCK,
    fs::api::FS_SET_STATE_CHANGE_NOTIFICATION,
    fs::api::FS_GET_VOLUME_STATE,
    fs::api::FS_GET_LAST_ERROR_CODE_FOR_VIEWER,
    fs::api::FS_GET_CWD,
    fs::api::FS_CHANGE_DIR,
    fs::api::FS_OPEN_FILE,
    fs::api::FS_CLOSE_FILE,
    fs::api::FS_READ_FILE,
    fs::api::FS_READ_FILE_WITH_POS,
    fs::api::FS_WRITE_FILE,
    fs::api::FS_GET_POS_FILE,
    fs::api::FS_SET_POS_FILE,
    fs::api::FS_IS_EOF,
    fs::api::FS_GET_STAT_FILE,
    fs::api::FS_GET_STAT,
    fs::api::FS_OPEN_DIR,
    fs::api::FS_READ_DIR,
    fs::api::FS_REWIND_DIR,
    fs::api::FS_CLOSE_DIR,
    fs::api::FS_GET_ASYNC_RESULT,
    fs::api::FS_OPEN_FILE_ASYNC,
    fs::api::FS_OPEN_FILE_EX,
    fs::api::FS_OPEN_FILE_EX_ASYNC,
    fs::api::FS_APPEND_FILE,
    fs::api::FS_APPEND_FILE_ASYNC,
    fs::api::FS_CHANGE_DIR_ASYNC,
    fs::api::FS_GET_CWD_ASYNC,
    fs::api::FS_GET_POS_FILE_ASYNC,
    fs::api::FS_IS_EOF_ASYNC,
    fs::api::FS_SET_USER_DATA,
    fs::api::FS_GET_USER_DATA,
    fs::api::FS_GET_CURRENT_CMD_BLOCK,
    fs::api::FS_CLOSE_FILE_ASYNC,
    fs::api::FS_READ_FILE_ASYNC,
    fs::api::FS_READ_FILE_WITH_POS_ASYNC,
    fs::api::FS_GET_STAT_ASYNC,
    fs::api::FS_GET_STAT_FILE_ASYNC,
    fs::api::FS_SET_POS_FILE_ASYNC,
    fs::api::FS_OPEN_DIR_ASYNC,
    fs::api::FS_READ_DIR_ASYNC,
    fs::api::FS_CLOSE_DIR_ASYNC,
    fs::api::FS_WRITE_FILE_WITH_POS,
    fs::api::FS_WRITE_FILE_ASYNC,
    fs::api::FS_WRITE_FILE_WITH_POS_ASYNC,
    fs::api::FS_CANCEL_ALL_COMMANDS,
    fs::api::FS_GET_LAST_ERROR,
    fs::api::FS_GET_ERROR_CODE_FOR_VIEWER,
    mem::bounds::OS_GET_MEM_BOUND,
    mem::bounds::OS_GET_FOREGROUND_BUCKET,
    mem::bounds::OS_GET_FOREGROUND_BUCKET_FREE_AREA,
    mem::exp_api::DEFAULT_ALLOC_EX,
    mem::exp_api::DEFAULT_ALLOC,
    mem::exp_api::DEFAULT_FREE,
    mem::exp_api::MEM_GET_BASE_HEAP_HANDLE,
    mem::exp_api::MEM_SET_BASE_HEAP_HANDLE,
    mem::exp_api::MEM_FIND_CONTAIN_HEAP,
    mem::exp_api::MEM_CREATE_EXP_HEAP_EX,
    mem::exp_api::MEM_DESTROY_EXP_HEAP,
    mem::exp_api::MEM_SET_ALLOC_MODE_FOR_EXP_HEAP,
    mem::exp_api::MEM_GET_ALLOC_MODE_FOR_EXP_HEAP,
    mem::exp_api::MEM_SET_GROUP_ID_FOR_EXP_HEAP,
    mem::exp_api::MEM_GET_GROUP_ID_FOR_EXP_HEAP,
    mem::exp_api::MEM_GET_GROUP_ID_FOR_M_BLOCK_EXP_HEAP,
    mem::exp_api::MEM_GET_ALLOC_DIR_FOR_M_BLOCK_EXP_HEAP,
    mem::exp_api::MEM_RESIZE_FOR_M_BLOCK_EXP_HEAP,
    mem::exp_api::MEM_ADJUST_EXP_HEAP,
    mem::exp_api::MEM_CHECK_EXP_HEAP,
    mem::exp_api::MEM_CHECK_FOR_M_BLOCK_EXP_HEAP,
    mem::exp_api::MEM_ALLOC_FROM_EXP_HEAP_EX,
    mem::exp_api::MEM_FREE_TO_EXP_HEAP,
    mem::exp_api::MEM_GET_ALLOCATABLE_SIZE_FOR_EXP_HEAP_EX,
    mem::exp_api::MEM_GET_TOTAL_FREE_SIZE_FOR_EXP_HEAP,
    mem::exp_api::MEM_GET_SIZE_FOR_MBLOCK_EXP_HEAP,
    mem::exp_api::MEM_VISIT_ALLOCATED_FOR_EXP_HEAP,
    mem::frm_api::MEM_CREATE_FRM_HEAP_EX,
    mem::frm_api::MEM_DESTROY_FRM_HEAP,
    mem::frm_api::MEM_ALLOC_FROM_FRM_HEAP_EX,
    mem::frm_api::MEM_FREE_TO_FRM_HEAP,
    mem::frm_api::MEM_GET_ALLOCATABLE_SIZE_FOR_FRM_HEAP_EX,
    mem::frm_api::MEM_I_GET_FREE_START_FOR_FRM_HEAP,
    mem::frm_api::MEM_I_GET_FREE_END_FOR_FRM_HEAP,
    mem::exp_api::MEM_SET_FILL_VAL_FOR_HEAP,
    mem::exp_api::MEM_GET_FILL_VAL_FOR_HEAP,
    mem::exp_api::MEM_CREATE_USER_HEAP_HANDLE,
    mem::frm_api::MEM_RECORD_STATE_FOR_FRM_HEAP,
    mem::frm_api::MEM_FREE_BY_STATE_TO_FRM_HEAP,
    mem::frm_api::MEM_ADJUST_FRM_HEAP,
    mem::frm_api::MEM_RESIZE_FOR_MBLOCK_FRM_HEAP,
    memory::MEMCPY,
    memory::MEMMOVE,
    memory::MEMSET,
    memory::OS_BLOCK_MOVE,
    memory::OS_BLOCK_SET,
    memory::OS_IS_ENABLED_OVERLAY_ARENA,
    memory::OS_ENABLE_OVERLAY_ARENA,
    memory::OS_DISABLE_OVERLAY_ARENA,
    memory::OS_GET_OVERLAY_ARENA_RANGE,
    memory::OS_IS_ADDRESS_VALID,
    coroutine::OS_INIT_COROUTINE,
    coroutine::OS_SWITCH_COROUTINE,
    coroutine::SWITCH_COROUTINE_RESUME,
    atomic::OS_SWAP_ATOMIC,
    atomic::OS_ADD_ATOMIC,
    atomic::OS_COMPARE_AND_SWAP_ATOMIC,
    atomic::OS_COMPARE_AND_SWAP_ATOMIC_EX,
    atomic::OS_GET_ATOMIC64,
    atomic::OS_SET_ATOMIC64,
    atomic::OS_SWAP_ATOMIC64,
    atomic::OS_ADD_ATOMIC64,
    atomic::OS_AND_ATOMIC64,
    atomic::OS_OR_ATOMIC64,
    atomic::OS_COMPARE_AND_SWAP_ATOMIC64,
    atomic::OS_COMPARE_AND_SWAP_ATOMIC_EX64,
    misc::OS_COPY_FROM_CLIPBOARD,
    misc::CORE_INIT_DEFAULT_HEAP,
    misc::OS_BLOCK_THREADS_ON_EXIT,
    misc::OS_ENABLE_HOME_BUTTON_MENU,
    misc::OS_IS_HOME_BUTTON_MENU_ENABLED,
    report::OS_REPORT,
    report::OS_PANIC,
    report::OS_CONSOLE_WRITE,
    report::OS_SNPRINTF,
    settings::MCP_OPEN,
    settings::MCP_CLOSE,
    settings::MCP_GET_SYS_PROD_SETTINGS,
    settings::UC_OPEN,
    settings::UC_CLOSE,
    settings::UC_READ_SYS_CONFIG,
    time::OS_GET_TIME,
    time::OS_GET_SYSTEM_TIME,
    time::OS_GET_TICK,
    time::OS_GET_SYSTEM_TICK,
    time::OS_TICKS_TO_CALENDAR_TIME,
    time::OS_CALENDAR_TIME_TO_TICKS,
    time::FS_TIME_TO_CALENDAR_TIME,
];

/// C runtime hook pointers default to a no-op function.
const NOP_POINTER: DataInit = DataInit::FunctionPointer { library: LIBRARY, name: core::NOP.name };

pub const DATA_EXPORTS: &[HleDataExport] = &[
    HleDataExport {
        library: LIBRARY,
        name: "__gh_FOPEN_MAX",
        init: DataInit::Fixed(static_data::GHS_FOPEN_MAX),
    },
    HleDataExport { library: LIBRARY, name: "_iob", init: DataInit::Fixed(static_data::GHS_IOB) },
    HleDataExport {
        library: LIBRARY,
        name: "environ",
        init: DataInit::Fixed(static_data::GHS_ENVIRON),
    },
    HleDataExport {
        library: LIBRARY,
        name: "errno",
        init: DataInit::Fixed(static_data::GHS_ERRNO),
    },
    HleDataExport { library: LIBRARY, name: "__cpp_exception_init_ptr", init: NOP_POINTER },
    HleDataExport { library: LIBRARY, name: "__cpp_exception_cleanup_ptr", init: NOP_POINTER },
    HleDataExport { library: LIBRARY, name: "__atexit_cleanup", init: NOP_POINTER },
    HleDataExport {
        library: LIBRARY,
        name: "MEMAllocFromDefaultHeapEx",
        init: DataInit::FunctionPointer {
            library: LIBRARY,
            name: mem::exp_api::DEFAULT_ALLOC_EX.name,
        },
    },
    HleDataExport {
        library: LIBRARY,
        name: "MEMAllocFromDefaultHeap",
        init: DataInit::FunctionPointer {
            library: LIBRARY,
            name: mem::exp_api::DEFAULT_ALLOC.name,
        },
    },
    HleDataExport {
        library: LIBRARY,
        name: "MEMFreeToDefaultHeap",
        init: DataInit::FunctionPointer { library: LIBRARY, name: mem::exp_api::DEFAULT_FREE.name },
    },
];

#[cfg(test)]
mod tests {
    use super::{EXPORTS, LIBRARY};

    /// Intent: every function in coreinit's export table is registered under `coreinit`
    /// (or the emulator's own internal library), and only once: a second entry with the
    /// same name would shadow the first.
    /// Pass: no other library appears and the `(library, name)` pairs are unique.
    #[test]
    fn exports_are_unique_coreinit_functions() {
        use crate::process::INTERNAL_LIBRARY;
        let mut names: Vec<(&str, &str)> = EXPORTS.iter().map(|e| (e.library, e.name)).collect();
        assert!(names.iter().all(|(library, _)| [LIBRARY, INTERNAL_LIBRARY].contains(library)));
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "duplicate coreinit exports");
    }
}
