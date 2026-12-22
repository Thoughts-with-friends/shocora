//! The GX2 calls the cores make without the machine lock: those that only append packets.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                                            ▲▲▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ frequent GX2 calls │   │ gx2/fast.rs              │   │ packets in the     │
//! │                    │──►│ ──────────────────────── │──►│ command buffer     │
//! │                    │   │ GX2 without the lock     │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! A title's render thread makes hundreds of thousands of these a second (Breath of the
//! Wild: `GX2CallDisplayList`, `GX2SetBlendControlReg`, uniform blocks, textures, draws).
//! Cemu writes them into the core's command buffer without its scheduler lock; here they take
//! only the command buffer's own lock ([`super::Gx2Sink`]), so the other cores do not queue
//! behind them on the machine lock. Each builds exactly the packets its locked version builds,
//! through the same helpers. Terms such as HLE, JIT or shader are explained in
//! `docs/guide/wiiu_term.md`.
use wiiu_cpu::CpuState;
use wiiu_gpu::{
    command::opcode,
    regs::{context as reg, resource},
};
use wiiu_memory::Memory;

use super::{
    Emit, FLUSH_THRESHOLD, Gx2Sink, SharedSink,
    draw::{
        SAMPLER_BASE_PIXEL, SAMPLER_BASE_VERTEX, draw_setup, draw_setup_after_base,
        emit_uniform_registers, set_buffer_resource,
        shaders_textures::{emit_sampler, emit_texture},
    },
    physical,
};
use crate::{hle::HleError, registry::HleRegistry};

/// One of the calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gx2Call {
    CallDisplayList,
    SetBlendControlReg,
    SetVertexUniformBlock,
    SetPixelUniformBlock,
    SetGeometryUniformBlock,
    SetAttribBuffer,
    SetVertexUniformReg,
    SetPixelUniformReg,
    SetPixelTexture,
    SetVertexTexture,
    SetPixelSampler,
    SetVertexSampler,
    DrawEx,
    DrawIndexedEx,
    DrawIndexedEx2,
}

const FUNCTIONS: [(&str, Gx2Call); 15] = [
    ("GX2CallDisplayList", Gx2Call::CallDisplayList),
    ("GX2SetBlendControlReg", Gx2Call::SetBlendControlReg),
    ("GX2SetVertexUniformBlock", Gx2Call::SetVertexUniformBlock),
    ("GX2SetPixelUniformBlock", Gx2Call::SetPixelUniformBlock),
    ("GX2SetGeometryUniformBlock", Gx2Call::SetGeometryUniformBlock),
    ("GX2SetAttribBuffer", Gx2Call::SetAttribBuffer),
    ("GX2SetVertexUniformReg", Gx2Call::SetVertexUniformReg),
    ("GX2SetPixelUniformReg", Gx2Call::SetPixelUniformReg),
    ("GX2SetPixelTexture", Gx2Call::SetPixelTexture),
    ("GX2SetVertexTexture", Gx2Call::SetVertexTexture),
    ("GX2SetPixelSampler", Gx2Call::SetPixelSampler),
    ("GX2SetVertexSampler", Gx2Call::SetVertexSampler),
    ("GX2DrawEx", Gx2Call::DrawEx),
    ("GX2DrawIndexedEx", Gx2Call::DrawIndexedEx),
    ("GX2DrawIndexedEx2", Gx2Call::DrawIndexedEx2),
];

/// Room a draw leaves below [`FLUSH_THRESHOLD`]: a draw that might cross it is left to the
/// locked version, which flushes.
const DRAW_ROOM: usize = 64;

/// Which HLE indices are such calls, and the command buffer they write to.
#[derive(Debug, Clone)]
pub struct Gx2Calls {
    by_index: Vec<Option<Gx2Call>>,
    sink: SharedSink,
}

impl Gx2Calls {
    pub fn new(registry: &HleRegistry, sink: SharedSink) -> Self {
        let mut by_index = Vec::new();
        for (name, call) in FUNCTIONS {
            let Some(index) = registry.function_index("gx2", name) else { continue };
            let index = index as usize;
            if by_index.len() <= index {
                by_index.resize(index + 1, None);
            }
            by_index[index] = Some(call);
        }
        Self { by_index, sink }
    }

    /// Whether these calls append to `sink` (a loaded state brings a new one).
    #[inline]
    pub fn appends_to(&self, sink: &SharedSink) -> bool {
        std::sync::Arc::ptr_eq(&self.sink, sink)
    }

    #[inline]
    pub fn get(&self, index: u32) -> Option<Gx2Call> {
        self.by_index.get(index as usize).copied().flatten()
    }

    /// Runs `call` for guest thread `thread` on the core in `cpu`. Returns `false` when the
    /// call needs its locked version after all (a draw that must flush).
    ///
    /// # Errors
    /// Fails like the locked version when the guest passes memory it does not have.
    pub fn run(
        &self,
        call: Gx2Call,
        cpu: &CpuState,
        memory: &Memory,
        thread: u32,
    ) -> Result<bool, HleError> {
        let mut sink = self.sink.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        run(call, cpu, memory, &mut sink, thread)
    }
}

fn run(
    call: Gx2Call,
    cpu: &CpuState,
    memory: &Memory,
    sink: &mut Gx2Sink,
    thread: u32,
) -> Result<bool, HleError> {
    let r = &cpu.gpr;
    let (a, b, c, d) = (r[3], r[4], r[5], r[6]);
    let draw = matches!(call, Gx2Call::DrawEx | Gx2Call::DrawIndexedEx | Gx2Call::DrawIndexedEx2);
    if draw && sink.queued() + DRAW_ROOM >= FLUSH_THRESHOLD {
        return Ok(false);
    }
    let gx2 = &mut sink.emitter(thread);
    match call {
        Gx2Call::CallDisplayList => {
            gx2.emit(opcode::INDIRECT_BUFFER, &[physical(a), 0, b / 4]);
        }
        Gx2Call::SetBlendControlReg => {
            let (target, word) = (memory.read_u32(a)?, memory.read_u32(a + 4)?);
            gx2.set_context(reg::CB_BLEND0_CONTROL + (target & 7), &[word]);
        }
        Gx2Call::SetVertexUniformBlock => {
            set_buffer_resource(gx2, resource::VS_UNIFORM_BLOCK + a * 7, c, b, 0, 1);
        }
        Gx2Call::SetPixelUniformBlock => {
            set_buffer_resource(gx2, resource::PS_UNIFORM_BLOCK + a * 7, c, b, 0, 1);
        }
        Gx2Call::SetGeometryUniformBlock => {
            set_buffer_resource(gx2, resource::GS_UNIFORM_BLOCK + a * 7, c, b, 0, 1);
        }
        Gx2Call::SetAttribBuffer => {
            let stride = (c & 0xFFFF) << 11;
            set_buffer_resource(gx2, resource::ATTRIBUTE_BLOCK + a * 7, d, b, stride, 0);
        }
        Gx2Call::SetVertexUniformReg => emit_uniform_registers(gx2, memory, 0x400 + a, b, c)?,
        Gx2Call::SetPixelUniformReg => emit_uniform_registers(gx2, memory, a, b, c)?,
        Gx2Call::SetPixelTexture => emit_texture(gx2, memory, a, resource::PS_TEXTURE, b)?,
        Gx2Call::SetVertexTexture => emit_texture(gx2, memory, a, resource::VS_TEXTURE, b)?,
        Gx2Call::SetPixelSampler => emit_sampler(gx2, memory, a, b + SAMPLER_BASE_PIXEL)?,
        Gx2Call::SetVertexSampler => emit_sampler(gx2, memory, a, b + SAMPLER_BASE_VERTEX)?,
        Gx2Call::DrawEx => {
            // (mode, count, base_vertex, instances)
            draw_setup(gx2, a, super::draw::INDEX_U32_BE, c, d);
            gx2.emit(opcode::DRAW_INDEX_AUTO, &[b, 0]);
        }
        Gx2Call::DrawIndexedEx => {
            // (mode, count, index_type, indices, base_vertex, instances)
            draw_setup(gx2, a, c, r[7], r[8]);
            gx2.emit(opcode::DRAW_INDEX_2, &[u32::MAX, physical(d), 0, b, 0]);
        }
        Gx2Call::DrawIndexedEx2 => {
            // (mode, count, index_type, indices, base_vertex, instances, base_instance)
            gx2.emit(opcode::SET_CTL_CONST, &[0, r[7]]);
            gx2.emit(opcode::SET_CTL_CONST, &[1, r[9]]);
            draw_setup_after_base(gx2, a, c, r[8]);
            gx2.emit(opcode::DRAW_INDEX_2, &[u32::MAX, physical(d), 0, b, 0]);
            gx2.emit(opcode::SET_CTL_CONST, &[1, 0]);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hle::test_env::{SCRATCH, TestEnv};

    /// Intent: each lock-free call appends exactly the packets of its locked version.
    /// Pass: after the same call both ways, the command buffers hold the same words.
    #[test]
    fn lock_free_calls_build_the_locked_packets() {
        let cases: [(&str, [u32; 7]); 9] = [
            ("GX2CallDisplayList", [0x1000_0000, 0x100, 0, 0, 0, 0, 0]),
            ("GX2SetBlendControlReg", [SCRATCH, 0, 0, 0, 0, 0, 0]),
            ("GX2SetVertexUniformBlock", [2, 0x40, 0x2000_0000, 0, 0, 0, 0]),
            ("GX2SetAttribBuffer", [1, 0x80, 12, 0x2000_0000, 0, 0, 0]),
            ("GX2SetPixelUniformReg", [4, 8, SCRATCH, 0, 0, 0, 0]),
            ("GX2SetPixelSampler", [SCRATCH, 3, 0, 0, 0, 0, 0]),
            ("GX2DrawEx", [4, 30, 2, 1, 0, 0, 0]),
            ("GX2DrawIndexedEx", [4, 30, 4, 0x2000_0000, 5, 1, 0]),
            ("GX2DrawIndexedEx2", [4, 30, 4, 0x2000_0000, 5, 1, 7]),
        ];
        for (name, args) in cases {
            let setup = || {
                let mut env = TestEnv::new();
                for i in 0..8 {
                    env.memory.write_u32(SCRATCH + 4 * i, 0x100 + i).unwrap();
                }
                env
            };
            let mut locked = setup();
            locked.call("gx2", name, &args);
            let fast = setup();
            let calls = Gx2Calls::new(&fast.os.registry, fast.os.gx2.shared_sink());
            let index = fast.os.registry.function_index("gx2", name).unwrap();
            let mut cpu = fast.cpu.clone();
            cpu.gpr[3..10].copy_from_slice(&args);
            let thread = fast.os.coreinit.threads.current;
            assert!(calls.run(calls.get(index).unwrap(), &cpu, &fast.memory, thread).unwrap());
            assert_eq!(fast.os.gx2.commands(), locked.os.gx2.commands(), "{name}");
        }
    }
}
