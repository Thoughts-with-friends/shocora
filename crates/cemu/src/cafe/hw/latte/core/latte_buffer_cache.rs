//! Port of `src/Cafe/HW/Latte/Core/LatteBufferCache.h` (only what the interpreter calls).
//!
//! The buffer cache is not ported yet, so a data cache flush has nothing to invalidate.

/// `LatteBufferCache_notifyDCFlush`
#[inline]
pub fn latte_buffer_cache_notify_dc_flush(_address: u32, _size: u32) {}
