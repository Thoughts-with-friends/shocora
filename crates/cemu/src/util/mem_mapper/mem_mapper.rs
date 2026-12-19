//! Port of `src/util/MemMapper/MemMapper.h`.
#[cfg(windows)]
pub use super::mem_mapper_win::*;

/// `enum class PAGE_PERMISSION`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PagePermission(pub u32);

impl PagePermission {
    pub const P_READ: Self = Self(0x01);
    pub const P_WRITE: Self = Self(0x02);
    pub const P_EXECUTE: Self = Self(0x04);
    pub const P_NONE: Self = Self(0);
    pub const P_RW: Self = Self(0x03);
    pub const P_RWX: Self = Self(0x07);

    /// `HAS_FLAG`
    pub const fn has(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_then_commit() {
        let size = 0x10_0000;
        let base = reserve_memory(std::ptr::null_mut(), size, PagePermission::P_RW);
        assert!(!base.is_null());
        let page = allocate_memory(base, get_page_size(), PagePermission::P_RW, true);
        assert_eq!(page, base);
        unsafe {
            page.write(0x5a);
            assert_eq!(page.read(), 0x5a);
        }
        free_memory(base, get_page_size(), true);
        free_reservation(base, size);
    }
}
