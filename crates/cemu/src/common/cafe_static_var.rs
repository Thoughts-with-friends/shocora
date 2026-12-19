//! Port of `src/Common/CafeStaticVar.h` / `CafeStaticVar.cpp`: guest memory for static variables of
//! HLE libraries.
//!
//! Cemu registers every `CafeStaticVar` with its owner from a C++ static constructor, so the
//! variables of one owner are laid out in link order. Rust has no static constructors: each owner
//! lists its variables in a static array in that same order (captured from Cemu with
//! `CEMU_SYSAREA`). Variables of files that are not ported yet are listed as
//! [`CafeStaticVarBase::placeholder`] with Cemu's size and alignment, so the block has Cemu's size and
//! every ported variable lands at Cemu's address.
use crate::cafe::hw::mmu::mmu::{
    MMU_RANGE_IOSU_AREA, MPTR, memory_get_pointer_from_virtual_offset,
    memory_get_virtual_offset_from_pointer,
};
use crate::cafe::os::libs::coreinit::coreinit_mem::{
    coreinit_allocFromSysArea, coreinit_freeToSysArea,
};
use crate::util::chunked_heap::chunked_heap::{VGenericHeap, VHeap};
use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

fn AlignOffset(offset: u32, alignment: u32) -> u32 {
    debug_assert!(offset.checked_add(alignment).is_some());
    let aligned = u64::from(offset)
        .wrapping_add(u64::from(alignment))
        .wrapping_sub(1)
        & !u64::from(alignment.wrapping_sub(1));
    #[allow(clippy::cast_possible_truncation)]
    let aligned = aligned as u32;
    aligned
}

struct State {
    /// `s_iosuStaticDataHeap`
    iosu_heap: Option<VHeap>,
    /// `s_iosuStaticDataBlocks` (by owner address)
    blocks: BTreeSet<usize>,
}

// SAFETY: the heap only holds pointers into guest memory; it is used under the mutex
unsafe impl Send for State {}

/// `s_cafeStaticDataMutex` with the state it guards
static S_CAFE_STATIC_DATA: Mutex<State> =
    Mutex::new(State { iosu_heap: None, blocks: BTreeSet::new() });

/// `CafeStaticData::Mode`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    COS = 0,
    IOSU = 1,
}

/// `CafeStaticVarBase`
#[derive(Debug)]
pub struct CafeStaticVarBase {
    m_memory: AtomicU32,
    m_size: u32,
    m_alignment: u32,
    /// `m_initializer`; `None` value-constructs (zero for the guest types)
    m_initial: Option<&'static [u8]>,
}

impl CafeStaticVarBase {
    const fn new(size: u32, alignment: u32, initial: Option<&'static [u8]>) -> Self {
        assert!(size > 0 && alignment > 0 && alignment.is_power_of_two() && alignment <= 0x40_0000);
        Self { m_memory: AtomicU32::new(0), m_size: size, m_alignment: alignment, m_initial: initial }
    }

    /// A variable of a Cemu file that is not ported yet: only its size and alignment.
    pub const fn placeholder(size: u32, alignment: u32) -> Self {
        Self::new(size, alignment, None)
    }

    /// `CafeStaticVar(owner, "text")`: a char array of the literal's size (with the terminator)
    pub const fn string(value: &'static [u8]) -> Self {
        assert!(!value.is_empty() && value[value.len().wrapping_sub(1)] == 0);
        assert!(value.len() <= u32::MAX as usize);
        #[allow(clippy::cast_possible_truncation)]
        let size = value.len() as u32;
        Self::new(size, 32, Some(value))
    }

    /// `GetMPTR`
    pub fn GetMPTR(&self) -> MPTR {
        self.m_memory.load(Ordering::Acquire)
    }

    /// `IsAllocated`
    pub fn IsAllocated(&self) -> bool {
        self.GetMPTR() != 0
    }

    pub fn size(&self) -> u32 {
        self.m_size
    }

    pub fn alignment(&self) -> u32 {
        self.m_alignment
    }

    /// `Initialize`
    fn Initialize(&self) {
        let p = memory_get_pointer_from_virtual_offset(self.GetMPTR());
        // SAFETY: the variable's block in mapped guest memory
        unsafe {
            std::ptr::write_bytes(p, 0, self.m_size as usize);
            if let Some(v) = self.m_initial {
                std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
            }
        }
    }
}

/// `CafeStaticVar<T, count, alignment>`
#[derive(Debug)]
pub struct CafeStaticVar<T, const COUNT: usize = 1, const ALIGNMENT: u32 = 32> {
    base: CafeStaticVarBase,
    _t: PhantomData<fn() -> T>,
}

impl<T, const COUNT: usize, const ALIGNMENT: u32> CafeStaticVar<T, COUNT, ALIGNMENT> {
    const BYTE_SIZE: u32 = {
        assert!(COUNT > 0);
        let Some(size) = size_of::<T>().checked_mul(COUNT) else { panic!() };
        assert!(size <= u32::MAX as usize && align_of::<T>() <= ALIGNMENT as usize);
        #[allow(clippy::cast_possible_truncation)]
        let size = size as u32;
        size
    };

    pub const fn new() -> Self {
        Self { base: CafeStaticVarBase::new(Self::BYTE_SIZE, ALIGNMENT, None), _t: PhantomData }
    }

    /// `GetPtr`
    pub fn GetPtr(&self) -> *mut T {
        memory_get_pointer_from_virtual_offset(self.base.GetMPTR()).cast()
    }

    /// `GetCount`
    pub const fn GetCount() -> u32 {
        #[allow(clippy::cast_possible_truncation)]
        let count = COUNT as u32;
        count
    }

    pub const fn base(&self) -> &CafeStaticVarBase {
        &self.base
    }
}

impl<T, const COUNT: usize, const ALIGNMENT: u32> Default for CafeStaticVar<T, COUNT, ALIGNMENT> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const COUNT: usize, const ALIGNMENT: u32> std::ops::Deref
    for CafeStaticVar<T, COUNT, ALIGNMENT>
{
    type Target = CafeStaticVarBase;
    fn deref(&self) -> &CafeStaticVarBase {
        &self.base
    }
}

/// `CafeStaticData` (`COSStaticData` / `IOSUStaticData`)
#[derive(Debug)]
pub struct CafeStaticData {
    m_vars: &'static [&'static CafeStaticVarBase],
    m_allocation: AtomicU32,
    m_mode: Mode,
}

impl CafeStaticData {
    pub const fn new(mode: Mode, vars: &'static [&'static CafeStaticVarBase]) -> Self {
        Self { m_vars: vars, m_allocation: AtomicU32::new(0), m_mode: mode }
    }

    /// The variables in layout order
    pub const fn vars(&self) -> &'static [&'static CafeStaticVarBase] {
        self.m_vars
    }

    /// `IsAllocated`
    pub fn IsAllocated(&self) -> bool {
        self.m_allocation.load(Ordering::Acquire) != 0
    }

    fn key(&self) -> usize {
        std::ptr::from_ref(self).addr()
    }

    /// `HasAnyAllocations`
    pub fn HasAnyAllocations() -> bool {
        !S_CAFE_STATIC_DATA.lock().unwrap_or_else(std::sync::PoisonError::into_inner).blocks.is_empty()
    }

    /// `Allocate` (holds the lock for the whole call, as Cemu)
    #[allow(clippy::significant_drop_tightening)]
    pub fn Allocate(&self) {
        let mut state = S_CAFE_STATIC_DATA.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.m_vars.is_empty() {
            return; // empty
        }
        // register this static block
        debug_assert!(!state.blocks.contains(&self.key()));
        state.blocks.insert(self.key());
        // calculate total allocation size
        let mut size = 0_u32;
        let mut alignment = 32_u32;
        for var in self.m_vars {
            size = AlignOffset(size, var.m_alignment);
            assert!(var.m_size < 1024 * 1024 * 128); // sanity check size
            size = size.wrapping_add(var.m_size);
            alignment = alignment.max(var.m_alignment);
        }
        debug_assert!(size > 0); // zero sized variables are not allowed
        let allocation: MPTR = match self.m_mode {
            Mode::IOSU => {
                assert!(MMU_RANGE_IOSU_AREA.is_mapped());
                let heap = state.iosu_heap.get_or_insert_with(|| {
                    VHeap::new(MMU_RANGE_IOSU_AREA.get_ptr(), MMU_RANGE_IOSU_AREA.get_size())
                });
                let p = heap.alloc(size, alignment);
                assert!(!p.is_null());
                memory_get_virtual_offset_from_pointer(p)
            }
            Mode::COS => {
                let allocOffset = coreinit_allocFromSysArea(size, alignment);
                assert!(allocOffset != 0);
                allocOffset
            }
        };
        self.m_allocation.store(allocation, Ordering::Release);
        let mut offset = 0_u32;
        for var in self.m_vars {
            offset = AlignOffset(offset, var.m_alignment);
            var.m_memory.store(allocation.wrapping_add(offset), Ordering::Release);
            offset = offset.wrapping_add(var.m_size);
        }
        for var in self.m_vars {
            var.Initialize();
        }
    }

    /// `Deallocate`
    pub fn Deallocate(&self) {
        let mut state = S_CAFE_STATIC_DATA.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.m_vars.is_empty() {
            return; // empty
        }
        let allocation = self.m_allocation.load(Ordering::Acquire);
        assert!(allocation != 0);
        for var in self.m_vars {
            var.m_memory.store(0, Ordering::Release);
        }
        match self.m_mode {
            Mode::IOSU => {
                if let Some(heap) = state.iosu_heap.as_mut() {
                    heap.free(memory_get_pointer_from_virtual_offset(allocation));
                }
            }
            Mode::COS => coreinit_freeToSysArea(allocation),
        }
        self.m_allocation.store(0, Ordering::Release);
        state.blocks.remove(&self.key());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::hw::mmu::mmu::memory_init;

    static A: CafeStaticVar<u32> = CafeStaticVar::new();
    static B: CafeStaticVar<u8, 0x50, 0x40> = CafeStaticVar::new();
    static C: CafeStaticVarBase = CafeStaticVarBase::string(b"FSA_STATUS_OK\0");
    static DATA: CafeStaticData = CafeStaticData::new(Mode::COS, &[A.base(), B.base(), &C]);

    #[test]
    fn layout_follows_alignment() {
        memory_init();
        DATA.Allocate();
        let base = A.GetMPTR();
        assert_eq!(base & 0x3F, 0);
        assert_eq!(B.GetMPTR(), base.wrapping_add(0x40));
        assert_eq!(C.GetMPTR(), base.wrapping_add(0x40 + 0x60));
        // SAFETY: the allocated string variable
        let s = unsafe { std::ffi::CStr::from_ptr(memory_get_pointer_from_virtual_offset(C.GetMPTR()).cast()) };
        assert_eq!(s.to_bytes(), b"FSA_STATUS_OK");
        DATA.Deallocate();
        assert!(!A.IsAllocated());
    }
}
