//! The CPU's view of the machine.
//!
//! ## Where this file sits
//!
//! ```text
//! Game files ─► Loader ─► CPU ◄─► Memory ◄─► OS (HLE) ─► GPU ─► Screen
//!                         ▲▲▲     ▲▲▲▲▲▲  here
//! Controllers, clock ─► OS (HLE) ─► Sound ─► Speakers
//!
//! ┌────────────────────┐   ┌──────────────────────────┐   ┌────────────────────┐
//! │ CPU accesses       │   │ emulator/bus.rs          │   │ memory, OS calls   │
//! │                    │──►│ ──────────────────────── │──►│                    │
//! │                    │   │ CPU's view of the        │   │                    │
//! │                    │   │ machine                  │   │                    │
//! └────────────────────┘   └──────────────────────────┘   └────────────────────┘
//! ```
//!
//! Connects the CPU cores to memory and the OS. Terms such as HLE, JIT or shader are explained
//! in `docs/guide/wiiu_term.md`.
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
};

use wiiu_cafe_os::{
    CafeOs,
    fast::{self, FastCall, FastCalls},
    gx2::fast::{Gx2Call, Gx2Calls},
};
use wiiu_cpu::{Bus, BusError, CpuState};
use wiiu_gpu::WriteNotifier;
use wiiu_memory::{Memory, MemoryError};
use wiiu_peripherals::TimeBase;

/// Memory plus the timebase, as seen by one core.
pub struct CoreBus<'a> {
    pub memory: &'a mut Memory,
    /// The timebase: the guest's time, which is not the same as the host's.
    pub timebase: TimeBase,
    /// Lets the JIT address guest memory directly.
    pub jit_memory: bool,
    /// The HLE calls translated code may answer without leaving, when there are any.
    pub inline: Option<InlineCalls<'a>>,
}

/// Where an HLE call goes, decided once per index instead of a test of each table per call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Under the machine lock.
    Locked,
    /// Without the lock, on the core ([`fast::run`]); the GPU hears of what it writes.
    Fast(FastCall),
    /// A GX2 call that only appends packets.
    Gx2(Gx2Call),
    /// `OSYieldThread`, answered without the lock now and then.
    Yield,
}

/// The routes of every HLE index, with the tables they come from. Built once and kept while
/// the registry, the write notifier and the GX2 sink stay the same.
pub struct HleRoutes {
    routes: Vec<Route>,
    pub gx2: Gx2Calls,
    entries: usize,
    writes: bool,
}

impl HleRoutes {
    /// The routes for `os`, from `cached` when it still fits.
    pub fn for_os(cached: Option<Self>, os: &CafeOs, writes: bool) -> Self {
        let sink = os.gx2.shared_sink();
        if let Some(cached) = cached
            && cached.entries == os.registry.len()
            && cached.writes == writes
            && cached.gx2.appends_to(&sink)
        {
            return cached;
        }
        let fast = FastCalls::new(&os.registry);
        let gx2 = Gx2Calls::new(&os.registry, sink);
        let routes = (0..os.registry.len() as u32)
            .map(|index| {
                // A call that writes memory the GPU reads needs the notifier to go lock-free.
                if let Some(call) = fast.get(index).filter(|call| writes || !call.writes()) {
                    Route::Fast(call)
                } else if let Some(call) = gx2.get(index) {
                    Route::Gx2(call)
                } else if fast.yield_index() == Some(index) {
                    Route::Yield
                } else {
                    Route::Locked
                }
            })
            .collect();
        Self { routes, gx2, entries: os.registry.len(), writes }
    }

    #[inline]
    pub fn get(&self, index: u32) -> Route {
        self.routes.get(index as usize).copied().unwrap_or(Route::Locked)
    }
}

/// HLE calls that need nothing but the core's registers and memory, so translated code that
/// reaches one answers it and goes on, without the round trip out of [`wiiu_cpu::Jit::run`].
/// They are the calls the multi-core loop runs without the machine lock.
pub struct InlineCalls<'a> {
    pub routes: &'a HleRoutes,
    /// How the calls tell the GPU what they wrote; the calls that write wait for the loop
    /// without it.
    pub writes: Option<&'a WriteNotifier>,
    /// The guest thread running on the core, whose GX2 calls these are.
    pub thread: &'a AtomicU32,
    /// Calls answered here.
    pub answered: u64,
    /// How often each call was answered here, when profiling.
    pub calls: Option<&'a mut HashMap<u32, u64>>,
}

impl InlineCalls<'_> {
    /// Runs call `index` when it is one of these. A call that fails, or needs its locked
    /// version after all, is left to the loop, which runs it again the usual way.
    fn run(
        &mut self,
        cpu: &mut CpuState,
        memory: &mut Memory,
        timebase: &TimeBase,
        index: u32,
    ) -> bool {
        let done = match self.routes.get(index) {
            Route::Fast(call) => {
                let writes = self.writes;
                let mut written = |address, size| {
                    if let Some(writes) = writes {
                        writes.note(address, size);
                    }
                };
                matches!(fast::run(call, cpu, memory, timebase, &mut written), Ok(true))
            }
            Route::Gx2(call) => {
                let thread = self.thread.load(Ordering::Relaxed);
                matches!(self.routes.gx2.run(call, cpu, memory, thread), Ok(true))
            }
            Route::Locked | Route::Yield => return false,
        };
        if done {
            self.answered += 1;
            if let Some(calls) = self.calls.as_deref_mut() {
                *calls.entry(index).or_insert(0) += 1;
            }
        }
        done
    }
}

const fn bus_error(error: MemoryError) -> BusError {
    match error {
        MemoryError::Unmapped { address, .. } | MemoryError::Overlap { start: address, .. } => {
            BusError { address }
        }
    }
}

macro_rules! forward {
    ($($read:ident, $write:ident: $ty:ty;)*) => {$(
        #[inline]
        fn $read(&mut self, address: u32) -> Result<$ty, BusError> {
            self.memory.$read(address).map_err(bus_error)
        }

        #[inline]
        fn $write(&mut self, address: u32, value: $ty) -> Result<(), BusError> {
            self.memory.$write(address, value).map_err(bus_error)
        }
    )*};
}

impl Bus for CoreBus<'_> {
    forward! {
        read_u8, write_u8: u8;
        read_u16, write_u16: u16;
        read_u32, write_u32: u32;
        read_u64, write_u64: u64;
    }

    fn timebase(&mut self) -> u64 {
        self.timebase.ticks_since_boot()
    }

    fn compare_exchange_u32(
        &mut self,
        address: u32,
        expected: u32,
        new: u32,
    ) -> Result<bool, BusError> {
        if !address.is_multiple_of(4) || !self.memory.is_mapped(address, 4) {
            return Err(BusError { address });
        }

        // SAFETY: the word is mapped (checked above) and aligned; other cores reach it only
        // through the same atomic operations or plain accesses of their own.
        let word = unsafe {
            std::sync::atomic::AtomicU32::from_ptr(
                self.memory.host_base().add(address as usize).cast::<u32>(),
            )
        };

        // Guest memory is big-endian.
        Ok(word
            .compare_exchange(
                expected.to_be(),
                new.to_be(),
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .is_ok())
    }

    /// The JIT can access memory directly, so it can skip the bus.
    fn fast_memory(&mut self) -> Option<*mut u8> {
        self.jit_memory.then(|| self.memory.host_base())
    }

    fn hle_call(&mut self, state: &mut CpuState, index: u32) -> bool {
        let Self { memory, timebase, inline, .. } = self;
        inline.as_mut().is_some_and(|calls| calls.run(state, memory, timebase, index))
    }
}
