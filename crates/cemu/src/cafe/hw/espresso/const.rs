//! Port of `src/Cafe/HW/Espresso/Const.h` (`namespace Espresso`).
pub const CORE_COUNT: i32 = 3;

pub const CORE_CLOCK: u64 = 1243125000;
pub const BUS_CLOCK: u64 = 248625000;
pub const TIMER_CLOCK: u64 = BUS_CLOCK / 4;

pub const MEM_PAGE_SIZE: u32 = 0x20000;
