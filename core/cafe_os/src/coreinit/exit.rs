//! Process termination.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ game quits         │   │ coreinit/exit.rs         │   │ emulation stops    │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ process exit             │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Ends the game process when the game asks to quit. Terms such as HLE, JIT or shader are
//! explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;

use crate::hle::{HleContext, HleError};

fn terminate(ctx: &mut HleContext<'_>, code: i32) {
    log::info!("guest exited with status {code}");
    ctx.os.exit_code = Some(code);
    ctx.os.frame_done = true;
}

#[hle_export(lib = "coreinit", name = "exit")]
fn exit(ctx: &mut HleContext<'_>, code: i32) {
    terminate(ctx, code);
}

/// The process ends with `status` (what `exit` does after the C runtime's cleanup).
#[hle_export(lib = "coreinit", name = "__PPCExit")]
fn ppc_exit(ctx: &mut HleContext<'_>, status: i32) {
    terminate(ctx, status);
}

#[hle_export(lib = "coreinit", name = "_Exit")]
fn underscore_exit(ctx: &mut HleContext<'_>, code: i32) {
    terminate(ctx, code);
}

/// Starts the running title again, as Cemu's `__LaunchByTitleId` with the foreground title.
fn relaunch(ctx: &mut HleContext<'_>) {
    ctx.os.relaunch = true;
    terminate(ctx, 0);
}

#[hle_export(lib = "coreinit", name = "OSRestartGame")]
pub(crate) fn os_restart_game(ctx: &mut HleContext<'_>, _argc: u32, _argv: u32) -> u32 {
    relaunch(ctx);
    0
}

/// Launches the title at `path` (its `code/app.xml` names it). Only the running title is
/// here, so it is started again; another title fails as a missing `app.xml` does in Cemu.
#[hle_export(lib = "coreinit", name = "OSLaunchTitleByPathl")]
pub(crate) fn os_launch_title_by_pathl(
    ctx: &mut HleContext<'_>,
    path: u32,
    length: u32,
    _argc: u32,
) -> Result<u32, HleError> {
    const FAILED: u32 = 0x8000_0000;
    let path = ctx.memory.read_c_string(path, length.min(1024))?;
    let app = format!("{path}/code/app.xml");
    let Ok(xml) = ctx.iosu.fsa.vfs().read(&app) else { return Ok(FAILED) };
    let xml = String::from_utf8_lossy(&xml);
    let title = xml
        .split_once("<title_id")
        .and_then(|(_, rest)| rest.split_once('>'))
        .and_then(|(_, rest)| rest.split_once('<'))
        .and_then(|(id, _)| u64::from_str_radix(id.trim(), 16).ok())
        .unwrap_or(0);
    if title == 0 || title != ctx.os.title_id {
        log::warn!("OSLaunchTitleByPathl: cannot launch title {title:016x} from {app}");
        return Ok(FAILED);
    }
    relaunch(ctx);
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "OSFatal")]
fn os_fatal(ctx: &mut HleContext<'_>, message: GuestPtr<u8>) -> Result<(), HleError> {
    let message = ctx.memory.read_c_string(message.address(), 0x1000)?;
    Err(HleError::Fatal(message))
}

#[cfg(test)]
mod tests {
    use crate::hle::{
        dispatch,
        test_env::{SCRATCH, TestEnv},
    };

    /// Intent: `exit` ends the title with its status and ends the frame, so the front end
    /// can show that the title quit.
    /// Pass: the exit code is kept and the frame is marked done.
    #[test]
    fn exit_keeps_the_status() {
        let mut env = TestEnv::new();
        env.call("coreinit", "exit", &[3]);
        assert_eq!(env.os.exit_code, Some(3));
        assert!(env.os.frame_done);
    }

    /// Intent: `OSFatal` stops emulation with the title's own message.
    /// Pass: the call fails with a fatal error that carries the guest string.
    #[test]
    fn fatal_carries_the_guest_message() {
        let mut env = TestEnv::new();
        env.memory.write_c_string(SCRATCH, "disc read error").unwrap();
        env.cpu.gpr[3] = SCRATCH;
        let index = env.os.registry.function_index("coreinit", "OSFatal").unwrap();
        let error = dispatch(&mut env.ctx(), index).unwrap_err();
        assert!(error.to_string().contains("disc read error"));
    }
}
