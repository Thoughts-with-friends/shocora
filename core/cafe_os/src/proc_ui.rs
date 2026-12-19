//! `proc_ui.rpl`: process lifecycle (foreground/background/exit) messages.
//!
//! The title never leaves the foreground, so callbacks are recorded but
//! never invoked and message processing always reports "foreground".
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ HOME menu, exit    │   │ proc_ui.rs               │   │ foreground/exit    │
//! │                    │──►│ ──────────────────────── │──►│ messages           │
//! │                    │   │ process lifecycle        │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Tells the game whether it is in the foreground or must quit, as the console does when you
//! press HOME or close it. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::{HleContext, HleExport};

/// `PROCUI_STATUS_IN_FOREGROUND`.
const STATUS_FOREGROUND: u32 = 0;
/// Memory ProcUI asks the title to provide for its pool.
const POOL_SIZE: u32 = 0x1000;

/// ProcUI state.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct ProcUiState {
    pub running: bool,
    /// `ProcUIInit`/`ProcUIInitEx` ran once: Cemu sets ProcUI up only the first time.
    #[serde(default)]
    pub initialized: bool,
    /// Save callback set by `ProcUIInit`/`ProcUIInitEx`/`ProcUISetSaveCallback`.
    pub save_callback: (u32, u32),
}

/// Stack of each ProcUI thread (Cemu's `s_coreThreadStackSize`).
const THREAD_STACK_SIZE: u32 = 0x2000;
/// ProcUI threads: one per core and the background one.
const THREADS: u32 = 4;
/// `sizeof(ProcUIInternalCallbackEntry)`.
const CALLBACK_ENTRY_SIZE: u32 = 0x70;
/// `ProcUICallbackId::COUNT`.
const CALLBACK_TYPES: u32 = 6;

/// Takes `size` bytes from the default heap as `MEMAllocFromDefaultHeap` does (0x40-aligned):
/// ProcUI's memory comes from the title's heap in Cemu, which decides where the title's
/// later blocks land.
fn alloc_from_default_heap(ctx: &mut HleContext<'_>, size: u32) -> u32 {
    ctx.os.coreinit.heaps.default_heap_mut().and_then(|heap| heap.alloc(size, 0x40)).unwrap_or(0)
}

fn init(ctx: &mut HleContext<'_>, save_callback: (u32, u32)) {
    let first = !ctx.os.proc_ui.initialized;
    ctx.os.proc_ui.running = true;
    ctx.os.proc_ui.initialized = true;
    ctx.os.proc_ui.save_callback = save_callback;
    if first {
        // Cemu's `RecreateProcUICoreThreads`: the stacks of its threads.
        for _ in 0..THREADS {
            alloc_from_default_heap(ctx, THREAD_STACK_SIZE);
        }
    }
}

#[hle_export(lib = "proc_ui", name = "ProcUIInit")]
fn proc_ui_init(ctx: &mut HleContext<'_>, save_callback: u32) {
    init(ctx, (save_callback, 0));
}

#[hle_export(lib = "proc_ui", name = "ProcUIInitEx")]
fn proc_ui_init_ex(ctx: &mut HleContext<'_>, save_callback: u32, argument: u32) {
    init(ctx, (save_callback, argument));
}

#[hle_export(lib = "proc_ui", name = "ProcUIShutdown")]
fn proc_ui_shutdown(ctx: &mut HleContext<'_>) {
    ctx.os.proc_ui.running = false;
}

#[hle_export(lib = "proc_ui", name = "ProcUIIsRunning")]
fn proc_ui_is_running(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.proc_ui.running
}

#[hle_export(lib = "proc_ui", name = "ProcUIInForeground")]
fn proc_ui_in_foreground(_ctx: &mut HleContext<'_>) -> bool {
    true
}

#[hle_export(lib = "proc_ui", name = "ProcUIInShutdown")]
fn proc_ui_in_shutdown(_ctx: &mut HleContext<'_>) -> bool {
    false
}

/// Callbacks are not run yet; like Cemu, each takes an entry from the default heap.
#[hle_export(lib = "proc_ui", name = "ProcUIRegisterCallback")]
fn proc_ui_register_callback(
    ctx: &mut HleContext<'_>,
    message: u32,
    _callback: u32,
    _param: u32,
    _priority: u32,
) {
    if message < CALLBACK_TYPES {
        alloc_from_default_heap(ctx, CALLBACK_ENTRY_SIZE);
    }
}

#[hle_export(lib = "proc_ui", name = "ProcUIRegisterCallbackCore")]
fn proc_ui_register_callback_core(
    ctx: &mut HleContext<'_>,
    message: u32,
    _callback: u32,
    _param: u32,
    _priority: u32,
    _core: u32,
) {
    if message < CALLBACK_TYPES {
        alloc_from_default_heap(ctx, CALLBACK_ENTRY_SIZE);
    }
}

#[hle_export(lib = "proc_ui", name = "ProcUIRegisterBackgroundCallback")]
fn proc_ui_register_background_callback(
    ctx: &mut HleContext<'_>,
    _callback: u32,
    _param: u32,
    _ticks: u64,
) {
    alloc_from_default_heap(ctx, CALLBACK_ENTRY_SIZE);
}

#[hle_export(lib = "proc_ui", name = "ProcUIClearCallbacks")]
fn proc_ui_clear_callbacks(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "proc_ui", name = "ProcUISetSaveCallback")]
fn proc_ui_set_save_callback(ctx: &mut HleContext<'_>, callback: u32, argument: u32) {
    ctx.os.proc_ui.save_callback = (callback, argument);
}

#[hle_export(lib = "proc_ui", name = "ProcUISetCallbackStackSize")]
fn proc_ui_set_callback_stack_size(_ctx: &mut HleContext<'_>, _size: u32) {}

#[hle_export(lib = "proc_ui", name = "ProcUICalcMemorySize")]
fn proc_ui_calc_memory_size(_ctx: &mut HleContext<'_>, _count: u32) -> u32 {
    POOL_SIZE
}

#[hle_export(lib = "proc_ui", name = "ProcUISetMemoryPool")]
fn proc_ui_set_memory_pool(_ctx: &mut HleContext<'_>, _pool: u32, _size: u32) -> i32 {
    0
}

#[hle_export(lib = "proc_ui", name = "ProcUISetBucketStorage")]
fn proc_ui_set_bucket_storage(_ctx: &mut HleContext<'_>, _buffer: u32, _size: u32) {}

#[hle_export(lib = "proc_ui", name = "ProcUISetMEM1Storage")]
fn proc_ui_set_mem1_storage(_ctx: &mut HleContext<'_>, _buffer: u32, _size: u32) {}

#[hle_export(lib = "proc_ui", name = "ProcUIDrawDoneRelease")]
fn proc_ui_draw_done_release(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "proc_ui", name = "ProcUIProcessMessages")]
fn proc_ui_process_messages(_ctx: &mut HleContext<'_>, _block: bool) -> u32 {
    STATUS_FOREGROUND
}

#[hle_export(lib = "proc_ui", name = "ProcUISubProcessMessages")]
fn proc_ui_sub_process_messages(_ctx: &mut HleContext<'_>, _block: bool) -> u32 {
    STATUS_FOREGROUND
}

pub const EXPORTS: &[HleExport] = &[
    PROC_UI_INIT,
    PROC_UI_INIT_EX,
    PROC_UI_SHUTDOWN,
    PROC_UI_IS_RUNNING,
    PROC_UI_IN_FOREGROUND,
    PROC_UI_IN_SHUTDOWN,
    PROC_UI_REGISTER_CALLBACK,
    PROC_UI_REGISTER_CALLBACK_CORE,
    PROC_UI_REGISTER_BACKGROUND_CALLBACK,
    PROC_UI_CLEAR_CALLBACKS,
    PROC_UI_SET_SAVE_CALLBACK,
    PROC_UI_SET_CALLBACK_STACK_SIZE,
    PROC_UI_CALC_MEMORY_SIZE,
    PROC_UI_SET_MEMORY_POOL,
    PROC_UI_SET_BUCKET_STORAGE,
    PROC_UI_SET_MEM1_STORAGE,
    PROC_UI_DRAW_DONE_RELEASE,
    PROC_UI_PROCESS_MESSAGES,
    PROC_UI_SUB_PROCESS_MESSAGES,
];

#[cfg(test)]
mod tests {
    use crate::hle::test_env::TestEnv;

    /// Intent: ProcUI tells the title it is running in the foreground until it shuts down;
    /// the emulator never sends it to the background.
    /// Pass: after `ProcUIInit` it is running and messages say foreground (0); after
    /// `ProcUIShutdown` it is not running.
    #[test]
    fn runs_in_the_foreground_until_shutdown() {
        let mut env = TestEnv::new();
        env.call("proc_ui", "ProcUIInit", &[0x0200_0000]);
        assert_eq!(env.call("proc_ui", "ProcUIIsRunning", &[]), 1);
        assert_eq!(env.call("proc_ui", "ProcUIProcessMessages", &[1]), 0);
        assert_eq!(env.os.proc_ui.save_callback.0, 0x0200_0000);
        env.call("proc_ui", "ProcUIShutdown", &[]);
        assert_eq!(env.call("proc_ui", "ProcUIIsRunning", &[]), 0);
    }
}
