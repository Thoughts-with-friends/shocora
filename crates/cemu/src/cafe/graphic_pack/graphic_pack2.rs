//! Port of `src/Cafe/GraphicPack/GraphicPack2.h` (only what the ported code calls so far).

/// `GraphicPack2::GetActiveRAMMappings`: `(start, end)` pairs of the active packs.
/// Graphic packs are not ported yet, so there are none.
pub fn get_active_ram_mappings() -> Vec<(u32, u32)> {
    Vec::new()
}
