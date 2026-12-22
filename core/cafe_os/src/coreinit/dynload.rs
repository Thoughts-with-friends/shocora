//! `OSDynLoad`: run-time symbol lookup. Every system RPL is HLE, so lookups
//! resolve to HLE stubs (or a logged placeholder for unimplemented exports).
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ "find function X"  │   │ coreinit/dynload.rs      │   │ function addresses │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ run-time library lookup  │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Games can look up OS functions by name while running; this returns the matching emulated
//! function. Terms such as HLE, JIT or shader are explained in `docs/guide/wiiu_term.md`.
use wiiu_hle_macros::hle_export;
use wiiu_memory::GuestPtr;

use crate::{
    hle::{HleContext, HleError},
    process::INTERNAL_LIBRARY,
};

/// With a notify callback registered, Cemu's `OSDynLoad_AcquireInternal` allocates the
/// callback's `OSDynLoad_NotifyData` through the title's allocator, finds no RPL module for an
/// HLE library and stops there, keeping the block. Core does the same allocation, so the
/// title's heap stays as in Cemu.
#[hle_export(lib = "coreinit", name = "OSDynLoad_Acquire")]
fn os_dyn_load_acquire(
    ctx: &mut HleContext<'_>,
    name: GuestPtr<u8>,
    out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    let library = ctx.memory.read_c_string(name.address(), 256)?;
    let handle = ctx.os.registry.library_handle(&library);
    if !out.is_null() {
        out.write(ctx.memory, handle)?;
    }
    let alloc = ctx.os.coreinit.dynload_allocator.0;
    if alloc != 0 && !ctx.os.coreinit.dynload_notify.is_empty() {
        let stub =
            ctx.os.registry.function_stub(INTERNAL_LIBRARY, DYN_LOAD_NOTIFY_ALLOC_RETURN.name);
        ctx.os.registry.commit(ctx.memory)?;
        let thread = ctx.os.coreinit.threads.current;
        let sp = ctx.cpu.gpr[1];
        ctx.os.coreinit.dynload_pending.insert(thread, (ctx.cpu.lr, sp));
        // A frame for the pointer the allocator writes back.
        let frame = sp.wrapping_sub(0x20);
        ctx.memory.write_u32(frame, sp)?;
        ctx.cpu.gpr[1] = frame;
        ctx.cpu.gpr[4] = 4;
        ctx.cpu.gpr[5] = frame + 0x10;
        ctx.cpu.lr = stub;
        ctx.cpu.pc = alloc;
        return Ok(NOTIFY_DATA_SIZE.cast_signed());
    }
    Ok(0)
}

/// The title's allocator returned to `OSDynLoad_Acquire`: back to its caller with success.
#[hle_export(lib = "shocora", name = "__shocora_DynLoadNotifyAllocReturn")]
fn dyn_load_notify_alloc_return(ctx: &mut HleContext<'_>) -> Result<i32, HleError> {
    let thread = ctx.os.coreinit.threads.current;
    let (lr, sp) = ctx
        .os
        .coreinit
        .dynload_pending
        .remove(&thread)
        .ok_or_else(|| HleError::Fatal("OSDynLoad allocator returned with no caller".into()))?;
    ctx.cpu.gpr[1] = sp;
    ctx.cpu.lr = lr;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_FindExport")]
fn os_dyn_load_find_export(
    ctx: &mut HleContext<'_>,
    handle: u32,
    is_data: bool,
    name: GuestPtr<u8>,
    out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    let symbol = ctx.memory.read_c_string(name.address(), 256)?;
    let Some(library) = ctx.os.registry.library_name(handle).map(str::to_owned) else {
        return Ok(-1);
    };
    let address = if is_data {
        ctx.os.registry.data_address(&library, &symbol)
    } else {
        ctx.os.registry.function_stub(&library, &symbol)
    };
    ctx.os.registry.commit(ctx.memory)?;
    out.write(ctx.memory, address)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_Release")]
fn os_dyn_load_release(_ctx: &mut HleContext<'_>, _handle: u32) {}

/// Stores the allocator the RPL loader would use for module memory.
#[hle_export(lib = "coreinit", name = "OSDynLoad_SetAllocator")]
fn os_dyn_load_set_allocator(ctx: &mut HleContext<'_>, alloc: u32, free: u32) -> i32 {
    ctx.os.coreinit.dynload_allocator = (alloc, free);
    0
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_GetAllocator")]
fn os_dyn_load_get_allocator(
    ctx: &mut HleContext<'_>,
    alloc_out: GuestPtr<u32>,
    free_out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    let (alloc, free) = ctx.os.coreinit.dynload_allocator;
    if !alloc_out.is_null() {
        alloc_out.write(ctx.memory, alloc)?;
    }
    if !free_out.is_null() {
        free_out.write(ctx.memory, free)?;
    }
    Ok(0)
}

/// Kept for `OSDynLoad_GetTLSAllocator`; no module is loaded later to use it.
#[hle_export(lib = "coreinit", name = "OSDynLoad_SetTLSAllocator")]
fn os_dyn_load_set_tls_allocator(ctx: &mut HleContext<'_>, alloc: u32, free: u32) -> i32 {
    ctx.os.coreinit.dynload_tls_allocator = (alloc, free);
    0
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_GetTLSAllocator")]
fn os_dyn_load_get_tls_allocator(
    ctx: &mut HleContext<'_>,
    alloc_out: GuestPtr<u32>,
    free_out: GuestPtr<u32>,
) -> Result<(), HleError> {
    let (alloc, free) = ctx.os.coreinit.dynload_tls_allocator;
    alloc_out.write(ctx.memory, alloc)?;
    free_out.write(ctx.memory, free)?;
    Ok(())
}

/// `OSDynLoad_IsModuleLoaded(name, out)`: as `OSDynLoad_Acquire` for the HLE libraries,
/// which are always loaded; -1 for others.
#[hle_export(lib = "coreinit", name = "OSDynLoad_IsModuleLoaded")]
fn os_dyn_load_is_module_loaded(
    ctx: &mut HleContext<'_>,
    name: GuestPtr<u8>,
    out: GuestPtr<u32>,
) -> Result<i32, HleError> {
    let library = ctx.memory.read_c_string(name.address(), 256)?;
    if !ctx.os.registry.knows_library(&library) {
        return Ok(-1);
    }
    let handle = ctx.os.registry.library_handle(&library);
    if !out.is_null() {
        out.write(ctx.memory, handle)?;
    }
    Ok(0)
}

/// `OSDynLoad_GetModuleName(handle, buffer, size)`: copies up to `*size` bytes, as `strncpy`.
#[hle_export(lib = "coreinit", name = "OSDynLoad_GetModuleName")]
fn os_dyn_load_get_module_name(
    ctx: &mut HleContext<'_>,
    handle: u32,
    buffer: u32,
    size: GuestPtr<i32>,
) -> Result<u32, HleError> {
    let name = ctx.os.registry.library_name(handle).unwrap_or_default().to_owned();
    let size = usize::try_from(size.read(ctx.memory)?).unwrap_or(0);
    let mut bytes = name.into_bytes();
    bytes.resize(size, 0);
    ctx.memory.write_bytes(buffer, &bytes)?;
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_GetNumberOfRPLs")]
fn os_dyn_load_get_number_of_rpls(ctx: &mut HleContext<'_>) -> i32 {
    i32::try_from(ctx.os.registry.loaded_libraries().len()).unwrap_or(i32::MAX)
}

/// Size of `OSDynLoad_NotifyData`: name, then address, offset and size of text, data and
/// read-only data.
const NOTIFY_DATA_SIZE: u32 = 0x28;

/// `OSDynLoad_GetRPLInfo(first, count, out)`: the libraries' names. They are HLE, with no
/// sections in guest memory, so the section fields are 0.
#[hle_export(lib = "coreinit", name = "OSDynLoad_GetRPLInfo")]
fn os_dyn_load_get_rpl_info(
    ctx: &mut HleContext<'_>,
    first: u32,
    count: u32,
    out: u32,
) -> Result<u32, HleError> {
    if count == 0 {
        return Ok(1);
    }
    let names: Vec<String> = ctx.os.registry.loaded_libraries().to_vec();
    for i in 0..count {
        let entry = out + i * NOTIFY_DATA_SIZE;
        ctx.memory.fill(entry, NOTIFY_DATA_SIZE, 0)?;
        if let Some(name) = names.get((first + i) as usize) {
            let text = ctx.os.registry.allocate_data(name.len() as u32 + 1, 4);
            ctx.memory.write_c_string(text, name)?;
            ctx.memory.write_u32(entry, text)?;
        }
    }
    Ok(0)
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_AddNotifyCallback")]
fn os_dyn_load_add_notify_callback(ctx: &mut HleContext<'_>, function: u32, context: u32) -> u32 {
    if function == 0 {
        return 0xBAD1_000E;
    }
    ctx.os.coreinit.dynload_notify.push((function, context));
    0
}

#[hle_export(lib = "coreinit", name = "OSDynLoad_DelNotifyCallback")]
fn os_dyn_load_del_notify_callback(ctx: &mut HleContext<'_>, function: u32, context: u32) -> u32 {
    ctx.os.coreinit.dynload_notify.retain(|&entry| entry != (function, context));
    0
}

#[cfg(test)]
mod tests {
    use wiiu_cpu::encode_hle_call;

    use crate::hle::test_env::{SCRATCH, TestEnv};

    #[test]
    fn finds_hle_exports() {
        let mut env = TestEnv::new();
        env.memory.write_c_string(SCRATCH, "coreinit.rpl").unwrap();
        env.memory.write_c_string(SCRATCH + 0x20, "OSGetCoreId").unwrap();
        assert_eq!(env.call("coreinit", "OSDynLoad_Acquire", &[SCRATCH, SCRATCH + 0x40]), 0);
        let handle = env.memory.read_u32(SCRATCH + 0x40).unwrap();
        assert_eq!(
            env.call(
                "coreinit",
                "OSDynLoad_FindExport",
                &[handle, 0, SCRATCH + 0x20, SCRATCH + 0x44]
            ),
            0
        );
        let stub = env.memory.read_u32(SCRATCH + 0x44).unwrap();
        let index = env.os.registry.function_index("coreinit", "OSGetCoreId").unwrap();
        assert_eq!(env.memory.read_u32(stub).unwrap(), encode_hle_call(index));
    }
}
