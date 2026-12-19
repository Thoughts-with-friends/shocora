//! Port of `src/Cafe/HW/Espresso/Recompiler/PPCRecompiler.h` (only what the interpreter calls).
//!
//! The recompiler itself is not ported yet; the port runs interpreter-only, which is what
//! Cemu does when the recompiler is disabled.
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;

/// `PPCRecompiler_attemptEnter`: switch to recompiled code at `enter_address` if there is
/// some. Without a recompiler there never is.
#[inline]
pub fn ppc_recompiler_attempt_enter(_h_cpu: &mut PPCInterpreter_t, _enter_address: u32) {}

/// `PPCRecompiler_invalidateRange`: nothing is recompiled, so nothing to invalidate.
#[inline]
pub fn ppc_recompiler_invalidate_range(_start_addr: u32, _end_addr: u32) {}

/// `PPCRecompiler_allocateRange`: nothing to reserve without a recompiler.
#[inline]
pub fn ppc_recompiler_allocate_range(_start_address: u32, _size: u32) {}
