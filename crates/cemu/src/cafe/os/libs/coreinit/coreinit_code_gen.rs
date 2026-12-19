//! Port of `src/Cafe/OS/libs/coreinit/coreinit_CodeGen.h` (only what the interpreter calls).

/// `coreinit::codeGenHandleICBI`: invalidates recompiled code of the JIT code area. Nothing
/// is recompiled yet, so there is nothing to invalidate.
#[inline]
pub fn code_gen_handle_icbi(_ea: u32) {}
