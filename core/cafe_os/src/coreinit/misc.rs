//! Small process-level exports with no further machinery behind them.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ small OS queries   │   │ coreinit/misc.rs         │   │ simple answers     │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ misc. process calls      │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Small process-level functions with nothing behind them but a value to return. Terms such as
//! HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;

use crate::hle::HleContext;

/// Threads are torn down with the process; nothing to block.
/// There is no clipboard: as Cemu, a caller with a buffer gets 0 bytes.
#[hle_export(lib = "coreinit", name = "OSCopyFromClipboard")]
fn os_copy_from_clipboard(
    ctx: &mut HleContext<'_>,
    data: u32,
    size: u32,
) -> Result<bool, crate::hle::HleError> {
    if size == 0 || (ctx.memory.read_u32(size)? == 0 && data == 0) {
        return Ok(false);
    }
    ctx.memory.write_u32(size, 0)?;
    Ok(true)
}

/// Set up by the title's C runtime before `main`; the default heap here exists from boot.
/// Cemu leaves this unimplemented.
#[hle_export(lib = "coreinit", name = "CoreInitDefaultHeap")]
fn core_init_default_heap(_ctx: &mut HleContext<'_>) {}

#[hle_export(lib = "coreinit", name = "OSBlockThreadsOnExit")]
fn os_block_threads_on_exit(_ctx: &mut HleContext<'_>) {}

/// Returns `true` (the setting was applied).
#[hle_export(lib = "coreinit", name = "OSEnableHomeButtonMenu")]
fn os_enable_home_button_menu(ctx: &mut HleContext<'_>, enable: bool) -> bool {
    ctx.os.coreinit.home_button_menu = enable;
    true
}

#[hle_export(lib = "coreinit", name = "OSIsHomeButtonMenuEnabled")]
fn os_is_home_button_menu_enabled(ctx: &mut HleContext<'_>) -> bool {
    ctx.os.coreinit.home_button_menu
}

#[cfg(test)]
mod tests {
    use crate::hle::test_env::TestEnv;

    /// Intent: the HOME button menu switch is remembered for the title to read back.
    /// Pass: after disabling it, `OSIsHomeButtonMenuEnabled` says false; after enabling,
    /// true.
    #[test]
    fn home_button_menu_switch_is_remembered() {
        let mut env = TestEnv::new();
        env.call("coreinit", "OSEnableHomeButtonMenu", &[0]);
        assert_eq!(env.call("coreinit", "OSIsHomeButtonMenuEnabled", &[]), 0);
        env.call("coreinit", "OSEnableHomeButtonMenu", &[1]);
        assert_eq!(env.call("coreinit", "OSIsHomeButtonMenuEnabled", &[]), 1);
    }
}
