//! Executes PM4 packets against the register file, guest memory and display.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                                        ▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ parsed packets     │   │ command/executor.rs      │   │ registers, draws,  │
//! │                    │──►│ ──────────────────────── │──►│ events             │
//! │                    │   │ command execution        │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Carries out each command: set registers, draw, copy, signal. Terms such as HLE, JIT or
//! shader are explained in `docs/guide/wiiu_term.md`.
use std::collections::{HashMap, hash_map::Entry};

use wiiu_interrupt::{Interrupt, PendingInterrupts};
use wiiu_memory::Memory;

use super::{
    opcode,
    pm4::{Packet, parse},
};
use crate::{
    GpuError, Screen,
    display::Display,
    latte::{DrawRequest, Latte, SurfaceWords, index_type},
    regs::{RegisterFile, base, context as reg},
};

/// Maximum nesting of `INDIRECT_BUFFER`.
const MAX_INDIRECT_DEPTH: u32 = 4;

/// Context registers the `INDEX_TYPE` / `NUM_INSTANCES` packets write.
const VGT_DMA_INDEX_TYPE: u32 = 0xA29F;
const VGT_DMA_NUM_INSTANCES: u32 = 0xA2A2;

/// What the command processor needs besides its own state.
pub struct CpContext<'a> {
    pub memory: &'a mut Memory,
    pub display: &'a mut Display,
    pub interrupts: &'a mut PendingInterrupts,
    pub latte: &'a mut Latte,
    /// GPU timestamp written by `EVENT_WRITE_EOP`.
    pub timestamp: u64,
    /// Whether `WAIT_REG_MEM` and `MEM_SEMAPHORE` may wait for the CPU: only on a GPU
    /// thread of its own. Run on the CPU's thread, a wait could never end.
    pub can_wait: bool,
}

/// Longest a `WAIT_REG_MEM` or semaphore wait lasts before the GPU goes on anyway. Cemu waits
/// without end; this only keeps a title that never writes the value (or an emulator being
/// stopped) from hanging the GPU thread.
const MAX_MEMORY_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Waits until `ready` holds, as Cemu's command processor spins on guest memory: first
/// spinning, then yielding, then sleeping a little. Returns whether it held in time.
fn wait_until(mut ready: impl FnMut() -> bool) -> bool {
    let start = std::time::Instant::now();
    for round in 0_u32.. {
        if ready() {
            return true;
        }
        if round < 64 {
            std::hint::spin_loop();
        } else if start.elapsed() < std::time::Duration::from_millis(1) {
            std::thread::yield_now();
        } else if start.elapsed() < MAX_MEMORY_WAIT {
            std::thread::sleep(std::time::Duration::from_micros(50));
        } else {
            return false;
        }
    }
    false
}

/// `WAIT_REG_MEM` (`GX2SetGPUFence`): the GPU waits until a word the CPU writes compares
/// as asked, so it does not run ahead of what the title is still preparing. Ignoring it let
/// the GPU read Breath of the Wild's water data before it was written (white water, most
/// often with FPS++, whose fence asks for less).
fn wait_reg_mem(memory: &Memory, body: &[u32], can_wait: bool) -> Result<(), GpuError> {
    let [control, address, _, reference, mask, ..] = *body else { return Ok(()) };
    // Waits on a register instead of memory are not used by GX2.
    if control & 0x10 == 0 || !can_wait {
        return Ok(());
    }
    let address = translate(address & !3)?;
    let read = || {
        let mut bytes = [0_u8; 4];
        memory.read_bytes(address, &mut bytes).map(|()| u32::from_be_bytes(bytes) & mask)
    };
    read()?;
    let compare = |value: u32| match control & 7 {
        1 => value < reference,
        2 => value <= reference,
        3 => value == reference,
        4 => value != reference,
        5 => value >= reference,
        6 => value > reference,
        // 0 always, 7 never (Cemu goes on for both).
        _ => true,
    };
    if !wait_until(|| read().is_ok_and(compare)) {
        log::warn!(
            "WAIT_REG_MEM at {address:08x} for {reference:#x} (op {}) timed out",
            control & 7
        );
    }
    Ok(())
}

/// `MEM_SEMAPHORE` (`GX2SetSemaphore`): signal adds one to the 64-bit count, wait takes one
/// once it is above zero. Cemu keeps the count little-endian, as written here.
fn mem_semaphore(memory: &mut Memory, body: &[u32], can_wait: bool) -> Result<(), GpuError> {
    let [address, control, ..] = *body else { return Ok(()) };
    let address = translate(address)?;
    let mut bytes = [0_u8; 8];
    memory.read_bytes(address, &mut bytes)?;
    match (control >> 29) & 7 {
        6 => {
            let count = u64::from_le_bytes(bytes).wrapping_add(1);
            memory.write_bytes(address, &count.to_le_bytes())?;
        }
        7 if can_wait => {
            let shared = memory.share();
            let count = || {
                let mut bytes = [0_u8; 8];
                shared.read_bytes(address, &mut bytes).map_or(0, |()| u64::from_le_bytes(bytes))
            };
            if !wait_until(|| count() != 0) {
                log::warn!("MEM_SEMAPHORE wait at {address:08x} timed out");
            }
            let count = count().saturating_sub(1);
            memory.write_bytes(address, &count.to_le_bytes())?;
        }
        _ => {}
    }
    Ok(())
}

/// Counters for the debugger / status bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpStats {
    pub packets: u64,
    pub draws: u64,
    pub unknown_opcodes: u64,
}

/// State a GX2 context restores when it becomes current again.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
struct SavedContext {
    regs: RegisterFile,
    color_targets: [SurfaceWords; 8],
    depth_target: SurfaceWords,
}

/// The command processor.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone)]
pub struct CommandProcessor {
    pub regs: RegisterFile,
    #[serde(skip)]
    pub stats: CpStats,
    index_type: u32,
    instances: u32,
    contexts: HashMap<u32, SavedContext>,
    current_context: u32,
    /// `CONTEXT_CONTROL`'s first word: `SHADOWING_ON` makes register writes reach their shadow.
    #[serde(default)]
    context_control: u32,
    /// Guest address each register's shadow lives at (0: none), as Cemu's
    /// `contextRegisterShadowAddr`. Empty until the first `LOAD_*` packet.
    #[serde(default)]
    shadow: Vec<u32>,
    /// Render targets of each context, keyed by its context-register shadow area: core tracks
    /// targets apart from the registers, so a context switch swaps them too.
    #[serde(default)]
    context_targets: HashMap<u32, ([SurfaceWords; 8], SurfaceWords)>,
    /// Context-register shadow area loaded last, 0 while shadowing is off.
    #[serde(default)]
    shadow_context: u32,
}

/// `CONTEXT_CONTROL` word that turns register shadowing on.
const SHADOWING_ON: u32 = 0x8000_0077;

fn translate(physical: u32) -> Result<u32, GpuError> {
    wiiu_mem_addr::physical_to_effective(physical).ok_or(GpuError::BadPhysicalAddress(physical))
}

impl CommandProcessor {
    /// Executes a command buffer.
    ///
    /// # Errors
    /// Fails on malformed packets or accesses outside guest memory.
    #[inline]
    pub fn execute(&mut self, words: &[u32], ctx: &mut CpContext<'_>) -> Result<(), GpuError> {
        self.execute_nested(words, ctx, 0, None)
    }

    fn execute_nested(
        &mut self,
        words: &[u32],
        ctx: &mut CpContext<'_>,
        depth: u32,
        address: Option<u32>,
    ) -> Result<(), GpuError> {
        for packet in parse(words) {
            self.stats.packets += 1;
            match packet? {
                Packet::Type0 { register, values } => self.regs.set_range(register, values),
                Packet::Type2 => {}
                Packet::Type3 { opcode, body } => {
                    self.type3(opcode, body, ctx, depth)?;
                    // A render target bound in a display list: its surface was filed by
                    // where the register writes end.
                    if let (opcode::SET_CONTEXT_REG, Some(address)) = (opcode, address) {
                        let end = (body.as_ptr().addr() - words.as_ptr().addr()) / 4 + body.len();
                        #[allow(clippy::cast_possible_truncation)]
                        ctx.latte.target_at(&self.regs, address.wrapping_add(4 * end as u32));
                    }
                }
            }
        }
        Ok(())
    }

    /// `LOAD_*_REG`/`LOAD_*_CONST`: registers read from their shadow in guest memory, run
    /// after run, as Cemu's `LatteCP_itLoadReg`.
    fn load_registers(
        &mut self,
        space: u32,
        body: &[u32],
        ctx: &mut CpContext<'_>,
    ) -> Result<(), GpuError> {
        let [address, _wait_for_idle, runs @ ..] = body else { return Ok(()) };
        let mut shadow = translate(address & !3)?;
        if space == base::CONTEXT {
            self.switch_context_targets(shadow, ctx);
        }
        if self.shadow.is_empty() {
            self.shadow = vec![0; crate::regs::REGISTER_COUNT];
        }
        for &[offset, count] in runs.as_chunks::<2>().0 {
            let mut bytes = vec![0_u8; count as usize * 4];
            ctx.memory.read_bytes(shadow, &mut bytes)?;
            let values: Vec<u32> =
                bytes.as_chunks::<4>().0.iter().map(|b| u32::from_be_bytes(*b)).collect();
            let start = space + offset;
            self.regs.set_range(start, &values);
            for i in 0..count {
                if let Some(slot) = self.shadow.get_mut((start + i) as usize) {
                    *slot = shadow.wrapping_add(4 * i);
                }
            }
            shadow = shadow.wrapping_add(count * 4);
        }
        Ok(())
    }

    /// `CONTEXT_CONTROL`, as Cemu's `LatteCP_itContextControl`. Turning shadowing off leaves
    /// the current context: targets set from now on belong to none.
    fn context_control(&mut self, body: &[u32], ctx: &mut CpContext<'_>) {
        let Some(&control) = body.first() else { return };
        self.context_control = control;
        if control != SHADOWING_ON {
            self.switch_context_targets(0, ctx);
        }
    }

    /// Saves the render targets of the context left and brings back those of `shadow`'s.
    fn switch_context_targets(&mut self, shadow: u32, ctx: &mut CpContext<'_>) {
        if shadow == self.shadow_context {
            return;
        }
        if self.shadow_context != 0 {
            self.context_targets
                .insert(self.shadow_context, (ctx.latte.color_targets, ctx.latte.depth_target));
        }
        if let Some((color, depth)) = self.context_targets.get(&shadow) {
            ctx.latte.color_targets = *color;
            ctx.latte.depth_target = *depth;
        }
        self.shadow_context = shadow;
    }

    /// `SET_*` registers; with shadowing on, also into their shadow, as Cemu's
    /// `LatteCP_itSetRegistersGeneric`.
    fn set_shadowed_registers(
        &mut self,
        space: u32,
        body: &[u32],
        memory: &mut Memory,
    ) -> Result<(), GpuError> {
        let [offset, values @ ..] = body else { return Ok(()) };
        let start = space + offset;
        self.regs.set_range(start, values);
        if self.context_control == SHADOWING_ON && !self.shadow.is_empty() {
            for (i, value) in values.iter().enumerate() {
                let address = self.shadow.get(start as usize + i).copied().unwrap_or(0);
                if address != 0 {
                    memory.write_u32(address, *value)?;
                }
            }
        }
        Ok(())
    }

    fn set_registers(&mut self, space: u32, body: &[u32]) {
        if let [offset, values @ ..] = body {
            self.regs.set_range(space + offset, values);
        }
    }

    fn save_context(&mut self, ctx: &CpContext<'_>) {
        if self.current_context == 0 {
            return;
        }
        // Copies into the context's buffer once it has one: no 256 KiB allocation per switch.
        let (color_targets, depth_target) = (ctx.latte.color_targets, ctx.latte.depth_target);
        match self.contexts.entry(self.current_context) {
            Entry::Occupied(entry) => {
                let saved = entry.into_mut();
                saved.regs.clone_from(&self.regs);
                saved.color_targets = color_targets;
                saved.depth_target = depth_target;
            }
            Entry::Vacant(entry) => {
                entry.insert(SavedContext { regs: self.regs.clone(), color_targets, depth_target });
            }
        }
    }

    fn context_state(&mut self, body: &[u32], ctx: &mut CpContext<'_>) {
        let [action, state, ..] = body else { return };
        if *action == 0 {
            // A new context: it starts from the state just programmed.
            self.save_context(ctx);
            self.current_context = *state;
            return;
        }
        if *state == self.current_context {
            return;
        }
        // State 0 turns shadowing off: what is set from now on belongs to no context.
        self.save_context(ctx);
        self.current_context = *state;
        if let Some(saved) = self.contexts.get(state) {
            self.regs.clone_from(&saved.regs);
            ctx.latte.color_targets = saved.color_targets;
            ctx.latte.depth_target = saved.depth_target;
        }
    }

    fn draw(
        &mut self,
        ctx: &mut CpContext<'_>,
        count: u32,
        indices: Option<&[u8]>,
        immediate: bool,
        index_address: Option<u32>,
    ) {
        self.stats.draws += 1;
        let request = DrawRequest {
            count,
            instances: self.instances,
            base_vertex: self.regs.get(base::CTL_CONST),
            base_instance: self.regs.get(base::CTL_CONST + 1),
            index_type: self.index_type,
            indices,
            immediate,
            index_address,
        };
        ctx.latte.draw(ctx.memory, &mut self.regs, &request);
        ctx.latte.update_readbacks();
        ctx.latte.stream_commands();
    }

    fn type3(
        &mut self,
        op: u8,
        body: &[u32],
        ctx: &mut CpContext<'_>,
        depth: u32,
    ) -> Result<(), GpuError> {
        match op {
            opcode::CONTEXT_CONTROL => self.context_control(body, ctx),
            opcode::NOP
            | opcode::SURFACE_SYNC
            | opcode::EVENT_WRITE
            | opcode::SET_PREDICATION
            | opcode::HLE_BEGIN_OCCLUSION_QUERY => {}
            opcode::WAIT_REG_MEM => wait_reg_mem(ctx.memory, body, ctx.can_wait)?,
            opcode::MEM_SEMAPHORE => mem_semaphore(ctx.memory, body, ctx.can_wait)?,
            opcode::HLE_SYNC_READBACKS => {
                // Only a GPU thread of its own can wait for the renderer.
                if ctx.can_wait {
                    ctx.latte.sync_readbacks();
                } else {
                    ctx.latte.flush_readbacks();
                }
            }
            opcode::HLE_END_OCCLUSION_QUERY => {
                if let Some(query) = body.first() {
                    end_occlusion_query(ctx.memory, *query)?;
                }
            }
            opcode::HLE_BOTTOM_OF_PIPE_CB => {
                if let [address, low, high, ..] = body {
                    let address = translate(*address & !3)?;
                    ctx.memory.write_u32(address, *low)?;
                    ctx.memory.write_u32(address + 4, *high)?;
                }
            }
            // Cemu's renderers read only states 5 and 8, which no tested title sets.
            opcode::HLE_SPECIAL_STATE => {}
            opcode::SET_CONFIG_REG => {
                self.set_shadowed_registers(base::CONFIG, body, ctx.memory)?;
            }
            opcode::SET_CONTEXT_REG | opcode::SET_ALL_CONTEXTS => {
                self.set_shadowed_registers(base::CONTEXT, body, ctx.memory)?;
            }
            opcode::LOAD_CONFIG_REG => self.load_registers(base::CONFIG, body, ctx)?,
            opcode::LOAD_CONTEXT_REG => self.load_registers(base::CONTEXT, body, ctx)?,
            opcode::LOAD_ALU_CONST => self.load_registers(base::ALU_CONST, body, ctx)?,
            opcode::LOAD_LOOP_CONST => self.load_registers(base::LOOP_CONST, body, ctx)?,
            opcode::LOAD_RESOURCE => self.load_registers(base::RESOURCE, body, ctx)?,
            opcode::LOAD_SAMPLER => self.load_registers(base::SAMPLER, body, ctx)?,
            opcode::SET_ALU_CONST => {
                self.set_shadowed_registers(base::ALU_CONST, body, ctx.memory)?;
            }
            opcode::SET_BOOL_CONST => self.set_registers(base::BOOL_CONST, body),
            opcode::SET_LOOP_CONST => self.set_registers(base::LOOP_CONST, body),
            opcode::SET_RESOURCE => {
                self.set_shadowed_registers(base::RESOURCE, body, ctx.memory)?;
            }
            opcode::SET_SAMPLER => self.set_shadowed_registers(base::SAMPLER, body, ctx.memory)?,
            opcode::SET_CTL_CONST => {
                self.set_shadowed_registers(base::CTL_CONST, body, ctx.memory)?;
            }
            opcode::INDIRECT_BUFFER => {
                if depth >= MAX_INDIRECT_DEPTH {
                    return Err(GpuError::IndirectTooDeep(MAX_INDIRECT_DEPTH));
                }
                if let [address_lo, _address_hi, size, ..] = body {
                    let start = translate(*address_lo & !3)?;
                    let words: Vec<u32> = ctx
                        .memory
                        .slice(start, size.saturating_mul(4))?
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| u32::from_be_bytes(*b))
                        .collect();
                    self.execute_nested(&words, ctx, depth + 1, Some(start))?;
                }
            }
            opcode::MEM_WRITE => {
                if let [address_lo, control, data_lo, data_hi, ..] = body {
                    let address = translate(*address_lo & !3)?;
                    ctx.memory.write_u32(address, *data_lo)?;
                    // DATA32 (bit 18) clear: also write the high dword.
                    if control & (1 << 18) == 0 {
                        ctx.memory.write_u32(address + 4, *data_hi)?;
                    }
                }
            }
            opcode::STRMOUT_BUFFER_UPDATE => {
                if let [control, write_address, _, read_address, ..] = body {
                    let buffer = (control >> 8) & 3;
                    let register = reg::VGT_STRMOUT_BUFFER_OFFSET_0 + buffer * 4;
                    match (control >> 1) & 3 {
                        0 => self.regs.set(register, 0),
                        // The offset a saved context holds.
                        2 => {
                            let saved = ctx.memory.read_u32(translate(*read_address)?)?;
                            self.regs.set(register, saved);
                        }
                        3 => {
                            let at = translate(*write_address)?;
                            ctx.memory.write_u32(at, self.regs.get(register))?;
                        }
                        mode => log::debug!("STRMOUT_BUFFER_UPDATE mode {mode}"),
                    }
                }
            }
            opcode::EVENT_WRITE_EOP => {
                if let [_event, address_lo, control, data_lo, data_hi, ..] = body {
                    let address = translate(*address_lo & !3)?;
                    match control >> 29 {
                        1 => ctx.memory.write_u32(address, *data_lo)?,
                        2 => {
                            ctx.memory.write_u32(address, *data_lo)?;
                            ctx.memory.write_u32(address + 4, *data_hi)?;
                        }
                        3 => ctx.memory.write_u64(address, ctx.timestamp)?,
                        _ => {}
                    }
                    if (control >> 24) & 3 != 0 {
                        ctx.interrupts.raise(Interrupt::GpuEndOfPipe);
                    }
                }
            }
            // Kept in VGT_DMA_INDEX_TYPE / VGT_DMA_NUM_INSTANCES too, as Cemu's
            // command processor does.
            opcode::INDEX_TYPE => {
                self.index_type = body.first().copied().unwrap_or(index_type::U32_BE);
                self.regs.set(VGT_DMA_INDEX_TYPE, self.index_type);
            }
            opcode::NUM_INSTANCES => {
                self.instances = body.first().copied().filter(|&n| n != 0).unwrap_or(1);
                self.regs.set(VGT_DMA_NUM_INSTANCES, self.instances);
            }
            opcode::DRAW_INDEX_AUTO => {
                if let [count, ..] = body {
                    draw_log::draw(&self.regs, *count, true, 0);
                    self.draw(ctx, *count, None, false, None);
                }
            }
            opcode::DRAW_INDEX_2 => {
                if let [_max, address, _high, count, ..] = body {
                    draw_log::draw(&self.regs, *count, false, *address);
                    let effective = translate(*address)?;
                    let width =
                        if matches!(self.index_type, index_type::U32_LE | index_type::U32_BE) {
                            4
                        } else {
                            2
                        };
                    // Checked here; Latte reads them when its copy is out of date.
                    ctx.memory.slice(effective, count.saturating_mul(width))?;
                    self.draw(ctx, *count, None, false, Some(effective));
                }
            }
            opcode::DRAW_INDEX_IMMD => {
                if let [count, _initiator, indices @ ..] = body {
                    draw_log::draw(&self.regs, *count, false, 0);
                    let bytes: Vec<u8> = indices.iter().flat_map(|w| w.to_be_bytes()).collect();
                    self.draw(ctx, *count, Some(&bytes), true, None);
                }
            }
            opcode::HLE_CLEAR => {
                if let [flags, rest @ ..] = body {
                    const WORDS: usize = opcode::CLEAR_SURFACE_WORDS;
                    let color = SurfaceWords::parse_clear(rest);
                    let depth_words = rest.get(WORDS..).and_then(SurfaceWords::parse_clear);
                    if let Some(values) = rest.get(2 * WORDS..2 * WORDS + 6) {
                        let rgba = [values[0], values[1], values[2], values[3]].map(f32::from_bits);
                        ctx.latte.clear(
                            *flags,
                            color.as_ref(),
                            depth_words.as_ref(),
                            rgba,
                            f32::from_bits(values[4]),
                            values[5],
                        );
                    }
                }
            }
            opcode::HLE_COPY_COLOR_BUFFER_TO_SCAN_BUFFER => {
                if let (Some(surface), Some(target)) =
                    (SurfaceWords::parse(body), body.get(opcode::SURFACE_WORDS))
                {
                    use opcode::scan_target as scan;
                    if target & scan::TV != 0 {
                        ctx.latte.copy_to_scan(&surface, Screen::Tv, target & scan::TV_SRGB != 0);
                    }
                    if target & scan::DRC != 0 {
                        let srgb = target & scan::DRC_SRGB != 0;
                        ctx.latte.copy_to_scan(&surface, Screen::Drc, srgb);
                    }
                }
            }
            opcode::HLE_SWAP_SCAN_BUFFERS => {
                draw_log::swap();
                ctx.display.swap(ctx.latte);
                ctx.interrupts.raise(Interrupt::GpuFlip);
            }
            opcode::HLE_CONTEXT_STATE => self.context_state(body, ctx),
            opcode::HLE_COPY_SURFACE => {
                let source = SurfaceWords::parse(body);
                let target = body.get(opcode::SURFACE_WORDS..).and_then(SurfaceWords::parse);
                if let (Some(source), Some(target)) = (source, target) {
                    ctx.latte.copy_surface(ctx.memory, &source, &target);
                }
            }
            opcode::HLE_SET_TARGET => {
                if let [slot, rest @ ..] = body {
                    if let Some(surface) = SurfaceWords::parse(rest) {
                        ctx.latte.set_target(&self.regs, (*slot as usize).min(8), surface);
                    }
                }
            }
            other => {
                self.stats.unknown_opcodes += 1;
                // Once per opcode: an opcode Cemu handles and this does not shows up here.
                static WARNED: [std::sync::atomic::AtomicBool; 256] =
                    [const { std::sync::atomic::AtomicBool::new(false) }; 256];
                if !WARNED[usize::from(other)].swap(true, std::sync::atomic::Ordering::Relaxed) {
                    log::warn!("unhandled PM4 opcode {other:#04x}");
                }
            }
        }
        Ok(())
    }
}

/// Samples an occlusion query reports as passed: the host renderer does not count
/// samples, so every query reports its objects as visible (Cemu's Xenoblade X value).
pub const OCCLUSION_PASSED_SAMPLES: u64 = 0x10_0000;

/// Writes the result of a `GX2Query` (eight little-endian u64 counters, begin/end pairs
/// per render backend, then the CPU-query ready marker at word 8).
fn end_occlusion_query(memory: &mut Memory, query: u32) -> Result<(), GpuError> {
    let mut bytes = [0_u8; 0x28];
    bytes[8..16].copy_from_slice(&OCCLUSION_PASSED_SAMPLES.to_le_bytes());
    bytes[0x20..0x24].copy_from_slice(&1_u32.to_le_bytes());
    memory.write_bytes(query, &bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use wiiu_mem_addr::MEM2;

    use super::*;
    use crate::{RenderCommand, command::pm4::type3_header};

    fn memory() -> Memory {
        let mut memory = Memory::new();
        memory.map(wiiu_mem_addr::Region::new("MEM2", MEM2.start, 0x10_0000)).unwrap();
        memory
    }

    #[test]
    fn register_writes_and_indirect_buffers() {
        let mut memory = memory();
        let ib = MEM2.start + 0x1000;
        for (i, word) in
            [type3_header(opcode::SET_CONFIG_REG, 2), 0x10, 0xABCD].into_iter().enumerate()
        {
            memory.write_u32(ib + 4 * i as u32, word).unwrap();
        }
        let physical = wiiu_mem_addr::effective_to_physical(ib).unwrap();
        let words = [type3_header(opcode::INDIRECT_BUFFER, 3), physical, 0, 3];

        let (mut display, mut interrupts, mut latte) =
            (Display::default(), PendingInterrupts::default(), Latte::default());
        let mut ctx = CpContext {
            memory: &mut memory,
            display: &mut display,
            interrupts: &mut interrupts,
            latte: &mut latte,
            timestamp: 9,
            can_wait: false,
        };
        let mut cp = CommandProcessor::default();
        cp.execute(&words, &mut ctx).unwrap();
        assert_eq!(cp.regs.get(base::CONFIG + 0x10), 0xABCD);
    }

    /// Runs `words` with nothing else to do, on a GPU thread of its own if `can_wait`.
    fn run(memory: &mut Memory, words: &[u32], can_wait: bool) -> CommandProcessor {
        let (mut display, mut interrupts, mut latte) =
            (Display::default(), PendingInterrupts::default(), Latte::default());
        let mut ctx = CpContext {
            memory,
            display: &mut display,
            interrupts: &mut interrupts,
            latte: &mut latte,
            timestamp: 0,
            can_wait,
        };
        let mut cp = CommandProcessor::default();
        cp.execute(words, &mut ctx).unwrap();
        cp
    }

    /// Intent: `LOAD_CONTEXT_REG` fills registers from their shadow in memory, run after
    /// run, as Cemu's `LatteCP_itLoadReg`.
    #[test]
    fn load_registers_read_their_shadow() {
        let mut memory = memory();
        let shadow = MEM2.start + 0x2000;
        for (i, value) in [0x11, 0x22, 0x33].into_iter().enumerate() {
            memory.write_u32(shadow + 4 * i as u32, value).unwrap();
        }
        let physical = wiiu_mem_addr::effective_to_physical(shadow).unwrap();
        let words = [type3_header(opcode::LOAD_CONTEXT_REG, 6), physical, 0, 0x10, 2, 0x40, 1];

        let cp = run(&mut memory, &words, false);
        assert_eq!(cp.regs.get(base::CONTEXT + 0x10), 0x11);
        assert_eq!(cp.regs.get(base::CONTEXT + 0x11), 0x22);
        assert_eq!(cp.regs.get(base::CONTEXT + 0x40), 0x33);
    }

    /// Intent: `WAIT_REG_MEM` waits for the CPU's word on a GPU thread, and the CPU writing
    /// it lets the GPU go on; on the CPU's own thread it cannot wait and goes on at once.
    #[test]
    fn wait_reg_mem_waits_for_the_cpu() {
        let mut memory = memory();
        let fence = MEM2.start + 0x3000;
        let physical = wiiu_mem_addr::effective_to_physical(fence).unwrap();
        // GEQUAL 5 on the whole word.
        let words = [type3_header(opcode::WAIT_REG_MEM, 6), 0x15, physical | 2, 0, 5, !0, 0xA];

        let start = std::time::Instant::now();
        run(&mut memory, &words, false);
        assert!(start.elapsed() < std::time::Duration::from_millis(100));

        let mut cpu = memory.share();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            cpu.write_u32(fence, 5).unwrap();
        });
        let start = std::time::Instant::now();
        run(&mut memory, &words, true);
        let waited = start.elapsed();
        writer.join().unwrap();
        assert!(waited >= std::time::Duration::from_millis(25), "{waited:?}");
        assert!(waited < MAX_MEMORY_WAIT, "{waited:?}");
    }

    #[test]
    fn clear_copy_and_swap_reach_the_renderer() {
        let mut memory = memory();
        let raw = [0x1000_0000, 2, 1, 1, 2, 4, 0, 0x1A, 0, 0];
        let surface = SurfaceWords::parse(&raw).unwrap();
        let mut words = vec![
            type3_header(opcode::HLE_CLEAR, 1 + 2 * opcode::CLEAR_SURFACE_WORDS + 6),
            opcode::clear::COLOR,
        ];
        words.extend(surface.to_clear_words());
        words.extend([0; opcode::CLEAR_SURFACE_WORDS]);
        words.extend([0.0_f32, 1.0, 0.0, 1.0].map(f32::to_bits));
        words.extend([0, 0]);
        words.push(type3_header(
            opcode::HLE_COPY_COLOR_BUFFER_TO_SCAN_BUFFER,
            1 + opcode::SURFACE_WORDS,
        ));
        words.extend(raw);
        words.push(opcode::scan_target::DRC);
        words.extend([type3_header(opcode::HLE_SWAP_SCAN_BUFFERS, 1), 0]);

        let (mut display, mut interrupts, mut latte) =
            (Display::default(), PendingInterrupts::default(), Latte::default());
        let mut ctx = CpContext {
            memory: &mut memory,
            display: &mut display,
            interrupts: &mut interrupts,
            latte: &mut latte,
            timestamp: 0,
            can_wait: false,
        };
        CommandProcessor::default().execute(&words, &mut ctx).unwrap();

        assert!(matches!(latte.commands[0], RenderCommand::Clear { color: Some(_), depth: None }));
        assert!(matches!(
            latte.commands[1],
            RenderCommand::CopyToScanBuffer { screen: Screen::Drc, .. }
        ));
        assert!(matches!(latte.commands[2], RenderCommand::Flip));
        assert!(interrupts.is_pending(Interrupt::GpuFlip));
    }
}

/// `SHOCORA_DRAWLOG=<file>`: per draw, a hash of each register space, as the Cemu trace build's
/// `CEMU_DRAWLOG` writes; `SHOCORA_DRAWDUMP=<n>` also dumps every non-zero register of draw
/// `n`. "S" marks a swap.
mod draw_log {
    use std::io::Write as _;

    use crate::regs::RegisterFile;

    struct Log {
        file: std::io::BufWriter<std::fs::File>,
        index: u64,
        dump: u64,
        /// `SHOCORA_DRAWDUMPVS`: also dump each distinct context/resource state of
        /// the draws whose `SQ_PGM_START_VS` is this.
        dump_vs: u32,
        dumped: std::collections::HashSet<u64>,
    }

    fn log() -> Option<&'static std::sync::Mutex<Log>> {
        static LOG: std::sync::OnceLock<Option<std::sync::Mutex<Log>>> = std::sync::OnceLock::new();
        LOG.get_or_init(|| {
            let file = std::fs::File::create(std::env::var_os("SHOCORA_DRAWLOG")?).ok()?;
            let dump = std::env::var("SHOCORA_DRAWDUMP").ok().and_then(|v| v.parse().ok());
            Some(std::sync::Mutex::new(Log {
                file: std::io::BufWriter::new(file),
                index: 0,
                dump: dump.unwrap_or(u64::MAX),
                dump_vs: std::env::var("SHOCORA_DRAWDUMPVS")
                    .ok()
                    .and_then(|v| u32::from_str_radix(&v, 16).ok())
                    .unwrap_or(0),
                dumped: std::collections::HashSet::new(),
            }))
        })
        .as_ref()
    }

    /// FNV-1a over the registers' little-endian bytes, as the Cemu side computes it.
    fn hash(regs: &RegisterFile, range: std::ops::Range<u32>) -> u32 {
        let mut h: u32 = 0x811C_9DC5;
        for i in range {
            for byte in regs.get(i).to_le_bytes() {
                h = (h ^ u32::from(byte)).wrapping_mul(0x0100_0193);
            }
        }
        h
    }

    pub(super) fn draw(regs: &RegisterFile, count: u32, auto: bool, indices: u32) {
        let Some(log) = log() else { return };
        let Ok(mut log) = log.lock() else { return };
        let line = format!(
            "D {} {count} {} {indices:08x} cfg {:08x} ctx {:08x} alu {:08x} res {:08x} smp {:08x} loop {:08x} vs {:08x} ps {:08x}\n",
            log.index,
            u32::from(auto),
            hash(regs, 0x2000..0x3000),
            hash(regs, 0xA000..0xB000),
            hash(regs, 0xC000..0xE000),
            hash(regs, 0xE000..0xF000),
            hash(regs, 0xF000..0xF880),
            hash(regs, 0xF880..0x1_0000),
            regs.get(0xA216),
            regs.get(0xA210),
        );
        let _ = log.file.write_all(line.as_bytes());
        let state =
            (u64::from(hash(regs, 0xA000..0xB000)) << 32) | u64::from(hash(regs, 0xE000..0xF000));
        let dump_vs = log.dump_vs != 0
            && regs.get(0xA216) == log.dump_vs
            && log.dumped.len() < 256
            && log.dumped.insert(state);
        if log.index == log.dump || dump_vs {
            for i in 0..0x1_0000 {
                let value = regs.get(i);
                if value != 0 {
                    let _ = writeln!(log.file, "R {i:04x} {value:08x}");
                }
            }
        }
        log.index += 1;
    }

    pub(super) fn swap() {
        if let Some(Ok(mut log)) = log().map(std::sync::Mutex::lock) {
            let _ = log.file.write_all(b"S\n");
            let _ = log.file.flush();
        }
    }
}
