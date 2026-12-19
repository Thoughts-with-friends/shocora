//! Port of `src/util/MemMapper/MemMapperWin.cpp`.
use super::mem_mapper::PagePermission;
use std::sync::LazyLock;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE,
    PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree,
};
use windows_sys::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};

/// `sPageSize`
static S_PAGE_SIZE: LazyLock<usize> = LazyLock::new(|| {
    let mut si: SYSTEM_INFO = unsafe { std::mem::zeroed() };
    unsafe { GetSystemInfo(&mut si) };
    si.dwPageSize as usize
});

/// `GetPageSize`
pub fn get_page_size() -> usize {
    *S_PAGE_SIZE
}

/// `GetPageProtection`
fn get_page_protection(permission_flags: PagePermission) -> PAGE_PROTECTION_FLAGS {
    let r = permission_flags.has(PagePermission::P_READ);
    let w = permission_flags.has(PagePermission::P_WRITE);
    let x = permission_flags.has(PagePermission::P_EXECUTE);
    if r && w && x {
        PAGE_EXECUTE_READWRITE
    } else if r && w && !x {
        PAGE_READWRITE
    } else if r && !w && !x {
        PAGE_READONLY
    } else {
        unimplemented!("page permission {permission_flags:?}")
    }
}

/// `ReserveMemory`
pub fn reserve_memory(
    base_addr: *mut u8,
    size: usize,
    permission_flags: PagePermission,
) -> *mut u8 {
    unsafe {
        VirtualAlloc(base_addr.cast(), size, MEM_RESERVE, get_page_protection(permission_flags))
            .cast()
    }
}

/// `FreeReservation`. Cemu passes `size` with `MEM_RELEASE`, which Windows rejects; 0 is
/// what releases the whole reservation.
pub fn free_reservation(base_addr: *mut u8, _size: usize) {
    unsafe { VirtualFree(base_addr.cast(), 0, MEM_RELEASE) };
}

/// `AllocateMemory`
pub fn allocate_memory(
    base_addr: *mut u8,
    size: usize,
    permission_flags: PagePermission,
    from_reservation: bool,
) -> *mut u8 {
    let kind = if from_reservation { MEM_COMMIT } else { MEM_RESERVE | MEM_COMMIT };
    unsafe {
        VirtualAlloc(base_addr.cast(), size, kind, get_page_protection(permission_flags)).cast()
    }
}

/// `FreeMemory`
pub fn free_memory(base_addr: *mut u8, size: usize, from_reservation: bool) {
    if from_reservation {
        unsafe { VirtualFree(base_addr.cast(), size, MEM_DECOMMIT) };
    } else {
        // Same as `FreeReservation`: `MEM_RELEASE` needs size 0.
        unsafe { VirtualFree(base_addr.cast(), 0, MEM_RELEASE) };
    }
}
