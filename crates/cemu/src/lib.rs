//! Hand port of Cemu's core (`D:\Soft\C++\Cemu\src`, commit 2065d6a).
//!
//! The module tree follows Cemu's `src/` tree: `cafe::hw::mmu` is `src/Cafe/HW/MMU`,
//! `util::mem_mapper` is `src/util/MemMapper`, and so on. Each file names the Cemu file it ports.
//!
//! Rules (see `docs/design/rules.md`): every integer operation is spelled out with
//! `wrapping_*`, `checked_*` or `saturating_*`; logging goes only through [`cemu_log!`];
//! nothing here depends on the `core/` crates.
#![deny(clippy::arithmetic_side_effects)]
// Cemu keeps its state in globals and raw pointers; the port does the same.
#![allow(clippy::missing_safety_doc)]
// Keep Cemu's names (`MMU_MEM_AREA_ID::CODE_LOW0`, `LogType::NN_AOC`, ...) so code maps back.
#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::upper_case_acronyms,
    clippy::module_inception
)]
// Cemu (MSVC, /fp:precise) never fuses a * b + c; mul_add would change results.
#![allow(clippy::suboptimal_flops)]

#[macro_use]
pub mod cemu;
pub mod cafe;
pub mod common;
pub mod config;
pub mod input;
pub mod util;
