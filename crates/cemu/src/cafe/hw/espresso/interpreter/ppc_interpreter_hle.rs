//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterHLE.cpp`.
use super::ppc_interpreter_main::ppc_interpreter_next_instruction;
use crate::cafe::hw::espresso::ppc_state::{HLECALL, HLEIDX, PPCInterpreter_t};
use crate::cafe::hw::mmu::mmu::memory_get_pointer_from_virtual_offset;
use crate::cemu::logging::cemu_logging::LogType;
use std::collections::HashSet;
use std::ffi::CStr;
use std::sync::Mutex;

/// `s_unsupportedHLECalls`
static S_UNSUPPORTED_HLE_CALLS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// `PPCInterpreter_handleUnsupportedHLECall`
pub fn ppc_interpreter_handle_unsupported_hle_call(h_cpu: &mut PPCInterpreter_t) {
    let lib_func_name = unsafe {
        CStr::from_ptr(
            memory_get_pointer_from_virtual_offset(h_cpu.instruction_pointer.wrapping_add(8))
                .cast(),
        )
    };
    let temp_string = format!("Unsupported lib call: {}", lib_func_name.to_string_lossy());
    let first = S_UNSUPPORTED_HLE_CALLS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(temp_string.clone());
    if first {
        cemu_log!(LogType::UnsupportedAPI, "{}", temp_string);
    }
    h_cpu.gpr[3] = 0;
    ppc_interpreter_next_instruction(h_cpu);
}

const HLE_TABLE_CAPACITY: usize = 0x4000;

/// `s_ppcHleTable` with `s_ppcHleTableWriteIndex` as its length, under `s_ppcHleTableMutex`
static S_PPC_HLE_TABLE: Mutex<Vec<HLECALL>> = Mutex::new(Vec::new());

/// `PPCInterpreter_registerHLECall`
pub fn ppc_interpreter_register_hle_call(hle_call: HLECALL, _hle_name: &str) -> HLEIDX {
    let mut table = S_PPC_HLE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
    if table.len() >= HLE_TABLE_CAPACITY {
        cemu_log!(LogType::Force, "HLE table is full");
        panic!("HLE table is full");
    }
    if let Some(i) = table.iter().position(|&f| std::ptr::fn_addr_eq(f, hle_call)) {
        return i as HLEIDX;
    }
    table.push(hle_call);
    table.len().wrapping_sub(1) as HLEIDX
}

/// `PPCInterpreter_getHLECall`
pub fn ppc_interpreter_get_hle_call(func_index: HLEIDX) -> Option<HLECALL> {
    if func_index < 0 || func_index as usize >= HLE_TABLE_CAPACITY {
        return None;
    }
    let table = S_PPC_HLE_TABLE.lock().unwrap_or_else(|e| e.into_inner());
    table.get(func_index as usize).copied()
}

/// `s_hleLogMutex`
static S_HLE_LOG_MUTEX: Mutex<()> = Mutex::new(());

/// `PPCInterpreter_virtualHLE`
pub fn ppc_interpreter_virtual_hle(h_cpu: &mut PPCInterpreter_t, opcode: u32) {
    let hle_func_id = opcode & 0xFFFF;
    if hle_func_id == 0xFFD0 {
        let _l = S_HLE_LOG_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        ppc_interpreter_handle_unsupported_hle_call(h_cpu);
    } else {
        // os lib function
        let Some(hle_call) = ppc_interpreter_get_hle_call(hle_func_id as HLEIDX) else {
            // cemu_assert(hleCall); Cemu then calls the null pointer
            panic!("HLE call {hle_func_id:#x} is not registered");
        };
        hle_call(h_cpu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_r3(h_cpu: &mut PPCInterpreter_t) {
        h_cpu.gpr[3] = 0x1234;
    }

    #[test]
    fn register_twice_gives_same_index() {
        let a = ppc_interpreter_register_hle_call(set_r3, "set_r3");
        let b = ppc_interpreter_register_hle_call(set_r3, "set_r3");
        assert_eq!(a, b);
        let mut c = PPCInterpreter_t::default();
        ppc_interpreter_virtual_hle(&mut c, 0x0400_0000 | a as u32);
        assert_eq!(c.gpr[3], 0x1234);
        assert!(ppc_interpreter_get_hle_call(-1).is_none());
    }
}
