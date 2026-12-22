//! Fixed addresses inside coreinit's static data block.
//!
//! Cemu puts coreinit's `CafeStaticVar`s in one block at the start of the OS
//! area, in declaration order. The OS objects a title can see (default
//! threads, their stacks, `OSSystemInfo`) sit at the same addresses here, so
//! pointers returned to the title match Cemu's.

use wiiu_mem_addr::HLE;

/// Start of the block (`g_coreinitStaticData`).
pub const BASE: u32 = HLE.start;
/// `s_defaultThreads[3]`.
pub const DEFAULT_THREADS: u32 = BASE + 0x60;
/// `s_stack`: one 1 MiB default stack per core.
pub const DEFAULT_STACKS: u32 = BASE + 0x1440;
/// Size of each default thread stack.
pub const DEFAULT_STACK_SIZE: u32 = 0x10_0000;
/// `_defaultThreadName[3]`, 64 bytes each.
pub const DEFAULT_THREAD_NAMES: u32 = BASE + 0x30_E940;
/// `g_system_info`.
pub const SYSTEM_INFO: u32 = BASE + 0x37_D280;
/// `_g_coreinitCallbackThreadStack`.
pub const CALLBACK_STACK: u32 = BASE + 0x37_D960;
/// Size of the callback thread stack.
pub const CALLBACK_STACK_SIZE: u32 = 0x1_0000;
/// First byte after the block.
pub const END: u32 = BASE + 0x38_D9A0;

/// Default thread of `core`.
#[must_use]
pub const fn default_thread(core: u32) -> u32 {
    DEFAULT_THREADS + core * super::thread::OS_THREAD_SIZE
}

/// Lowest address of the default stack of `core`.
#[must_use]
pub const fn default_stack(core: u32) -> u32 {
    DEFAULT_STACKS + core * DEFAULT_STACK_SIZE
}

/// Name buffer of the default thread of `core`.
#[must_use]
pub const fn default_thread_name(core: u32) -> u32 {
    DEFAULT_THREAD_NAMES + core * 0x40
}
