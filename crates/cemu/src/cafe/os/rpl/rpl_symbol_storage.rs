//! Port of `src/Cafe/OS/RPL/rpl_symbol_storage.cpp` (stub: symbols only feed the debugger).

/// `rplSymbolStorage_createJumpProxySymbol`: names the trampoline after its destination for the
/// debugger. The debugger is not ported, so there is nothing to name.
pub fn rplSymbolStorage_createJumpProxySymbol(_jump_addr: u32, _dst_addr: u32) {}

/// `rplSymbolStorage_store`: remembers a symbol name for the debugger (not ported).
pub fn rplSymbolStorage_store(_lib_name: &str, _func_name: &str, _address: u32) {}
