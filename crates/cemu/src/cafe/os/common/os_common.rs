//! Port of `src/Cafe/OS/common/OSCommon.cpp`: the HLE export tables that the RPL loader maps
//! imports to.
//!
//! The HLE index of a function (the low bits of the `(1 << 26) | index` opcode written into guest
//! memory) is its registration order, so libraries must register in Cemu's order.
use crate::cafe::hw::espresso::interpreter::ppc_interpreter_hle::ppc_interpreter_register_hle_call;
use crate::cafe::hw::espresso::ppc_state::{HLECALL, HLEIDX, PPCInterpreter_t};
use std::sync::{Mutex, PoisonError};

/// `osFunctionEntry_t`
struct osFunctionEntry_t {
    libHashA: u32,
    libHashB: u32,
    funcHashA: u32,
    funcHashB: u32,
    name: String,
    hleFunc: HLEIDX,
}

/// `osPointerEntry_t`
struct osPointerEntry_t {
    libHashA: u32,
    libHashB: u32,
    funcHashA: u32,
    funcHashB: u32,
    vPtr: u32,
}

/// `s_osFunctionTable`
static S_OS_FUNCTION_TABLE: Mutex<Vec<osFunctionEntry_t>> = Mutex::new(Vec::new());
/// `osDataTable`
static OS_DATA_TABLE: Mutex<Vec<osPointerEntry_t>> = Mutex::new(Vec::new());

/// `osLib_generateHashFromName`. `(uint32)*name` sign-extends a `char` of 0x80 or more (MSVC
/// `char` is signed).
pub fn osLib_generateHashFromName(name: &[u8]) -> (u32, u32) {
    let mut h1: u32 = 0x688B_A2BA;
    let mut h2: u32 = 0xF64A_71D5;
    for &b in name {
        #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
        let c = i32::from(b as i8) as u32;
        h1 = h1.wrapping_add(c);
        h1 = h1.rotate_left(3);
        h2 ^= c;
        h2 = h2.rotate_left(7);
        h1 = h1.wrapping_add(h2);
        h2 = h2.wrapping_add(c);
        h2 = h2.rotate_left(3);
    }
    (h1, h2)
}

fn hashes(libraryName: &str, functionName: &str) -> (u32, u32, u32, u32) {
    let (la, lb) = osLib_generateHashFromName(libraryName.as_bytes());
    let (fa, fb) = osLib_generateHashFromName(functionName.as_bytes());
    (la, lb, fa, fb)
}

/// `osLib_addFunctionInternal`
pub fn osLib_addFunction(libraryName: &str, functionName: &str, osFunction: HLECALL) {
    let (libHashA, libHashB, funcHashA, funcHashB) = hashes(libraryName, functionName);
    let hleName = format!("{libraryName}.{functionName}");
    let mut table = S_OS_FUNCTION_TABLE.lock().unwrap_or_else(PoisonError::into_inner);
    // if entry already exists, update it
    if let Some(it) = table.iter_mut().find(|it| {
        it.libHashA == libHashA
            && it.libHashB == libHashB
            && it.funcHashA == funcHashA
            && it.funcHashB == funcHashB
    }) {
        it.hleFunc = ppc_interpreter_register_hle_call(osFunction, &hleName);
        return;
    }
    let hleFunc = ppc_interpreter_register_hle_call(osFunction, &hleName);
    table.push(osFunctionEntry_t {
        libHashA,
        libHashB,
        funcHashA,
        funcHashB,
        name: hleName,
        hleFunc,
    });
}

/// `osLib_getFunctionIndex`
pub fn osLib_getFunctionIndex(libraryName: &str, functionName: &str) -> HLEIDX {
    let (libHashA, libHashB, funcHashA, funcHashB) = hashes(libraryName, functionName);
    S_OS_FUNCTION_TABLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|it| {
            it.libHashA == libHashA
                && it.libHashB == libHashB
                && it.funcHashA == funcHashA
                && it.funcHashB == funcHashB
        })
        .map_or(-1, |it| it.hleFunc)
}

/// `osLib_addVirtualPointer`
pub fn osLib_addVirtualPointer(libraryName: &str, functionName: &str, vPtr: u32) {
    let (libHashA, libHashB, funcHashA, funcHashB) = hashes(libraryName, functionName);
    let mut table = OS_DATA_TABLE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(it) = table.iter_mut().find(|it| {
        it.libHashA == libHashA
            && it.libHashB == libHashB
            && it.funcHashA == funcHashA
            && it.funcHashB == funcHashB
    }) {
        it.vPtr = vPtr;
        return;
    }
    table.push(osPointerEntry_t { libHashA, libHashB, funcHashA, funcHashB, vPtr });
}

/// `osLib_getPointer`: 0xFFFFFFFF if not found
pub fn osLib_getPointer(libraryName: &str, functionName: &str) -> u32 {
    let (libHashA, libHashB, funcHashA, funcHashB) = hashes(libraryName, functionName);
    OS_DATA_TABLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|it| {
            it.libHashA == libHashA
                && it.libHashB == libHashB
                && it.funcHashA == funcHashA
                && it.funcHashB == funcHashB
        })
        .map_or(0xFFFF_FFFF, |it| it.vPtr)
}

/// The function table in registration order: (`lib.func`, HLE index). For comparing with the
/// table Cemu dumps (`CEMU_EXPORTS`).
pub fn osLib_functionTable() -> Vec<(String, HLEIDX)> {
    S_OS_FUNCTION_TABLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|it| (it.name.clone(), it.hleFunc))
        .collect()
}

/// `osLib_returnFromFunction`
pub fn osLib_returnFromFunction(hCPU: &mut PPCInterpreter_t, returnValue: u32) {
    hCPU.gpr[3] = returnValue;
    hCPU.instruction_pointer = hCPU.spr.LR;
}

/// `osLib_returnFromFunction64`
pub fn osLib_returnFromFunction64(hCPU: &mut PPCInterpreter_t, returnValue64: u64) {
    let [hi, lo] = [(returnValue64.checked_shr(32).unwrap_or(0)) as u32, returnValue64 as u32];
    hCPU.gpr[3] = hi;
    hCPU.gpr[4] = lo;
    hCPU.instruction_pointer = hCPU.spr.LR;
}

/// Serializes tests that register exports (HLE indices are global and ordered).
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_sign_extends_high_bytes() {
        let (a, b) = osLib_generateHashFromName(b"");
        assert_eq!((a, b), (0x688B_A2BA, 0xF64A_71D5));
        let (a1, _) = osLib_generateHashFromName(&[0x80]);
        let c: u32 = 0xFFFF_FF80;
        let h1 = 0x688B_A2BA_u32.wrapping_add(c).rotate_left(3);
        let h2 = (0xF64A_71D5_u32 ^ c).rotate_left(7);
        assert_eq!(a1, h1.wrapping_add(h2));
    }

    fn stub(_: &mut PPCInterpreter_t) {}

    #[test]
    fn function_and_pointer_tables() {
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        osLib_addFunction("os_common_test", "f", stub);
        assert!(osLib_getFunctionIndex("os_common_test", "f") >= 0);
        assert_eq!(osLib_getFunctionIndex("os_common_test", "g"), -1);
        osLib_addVirtualPointer("os_common_test", "d", 0x1234);
        assert_eq!(osLib_getPointer("os_common_test", "d"), 0x1234);
        assert_eq!(osLib_getPointer("os_common_test", "e"), 0xFFFF_FFFF);
    }

    /// Our registrations so far follow Cemu's export table (cemu_ref/*/exports.txt): same
    /// names in the same order, and the same index steps.
    #[test]
    fn registration_order_matches_cemu() {
        let _lock = test_lock();
        let Some(path) =
            cemu_ref::captures().into_iter().map(|d| d.join("exports.txt")).find(|p| p.is_file())
        else {
            eprintln!("no cemu_ref/*/exports.txt; skipped");
            return;
        };
        let cemu: Vec<(String, i32)> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .filter_map(|l| {
                let mut it = l.split(' ');
                (it.next()? == "F").then_some(())?;
                let idx = it.next()?.parse().ok()?;
                Some((it.next()?.to_owned(), idx))
            })
            .collect();
        let before = osLib_functionTable().len();
        crate::cafe::game_patch::GamePatch_registerHLE();
        crate::cafe::os::libs::coreinit::coreinit::InitializeCore();
        crate::cafe::os::libs::coreinit::coreinit_scheduler::InitializeSchedulerLock();
        crate::cafe::os::libs::coreinit::coreinit_sys_heap::InitializeSysHeap();
        let ours = &osLib_functionTable()[before..];
        // (when the table already held these names, entries were updated in place)
        if ours.is_empty() {
            eprintln!("exports already registered by another test; skipped");
            return;
        }
        let base_ours = ours[0].1;
        let base_cemu = cemu[0].1;
        for (i, (name, idx)) in ours.iter().enumerate() {
            let (cname, cidx) = &cemu[i];
            assert_eq!(name, cname, "export #{i}");
            assert_eq!(idx - base_ours, cidx - base_cemu, "HLE index of {name}");
        }
        eprintln!("{} exports match Cemu's order ({} in Cemu)", ours.len(), cemu.len());
    }
}
