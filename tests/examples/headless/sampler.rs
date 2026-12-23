//! A sampling profiler for the thread that runs core 1, without a profiler that needs
//! administrator rights: `SHOCORA_SAMPLE="from_frame,to_frame,report_file"`.
//!
//! Another thread stops the profiled one about every millisecond and notes where it was.
//! Addresses inside translated guest code are named after the guest code through the
//! `SHOCORA_JIT_MAP` file (set it as well); other addresses after the host function.
//! Samples that stopped in the system (a blocking wait, mostly) are also listed by the host
//! functions that called it, so a wait for a lock reads differently from a wait for a core.
//! `SHOCORA_SAMPLE_THREAD=render` samples the render thread instead, `gpu` the command processor.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

/// What `SHOCORA_SAMPLE` asks for.
pub struct Request {
    pub from: u64,
    pub to: u64,
    pub report: PathBuf,
}

impl Request {
    pub fn from_env() -> Option<Self> {
        let value = std::env::var("SHOCORA_SAMPLE").ok()?;
        let mut parts = value.splitn(3, ',');
        let from = parts.next()?.trim().parse().ok()?;
        let to = parts.next()?.trim().parse().ok()?;
        let report = PathBuf::from(parts.next()?.trim());
        Some(Self { from, to, report })
    }
}

/// How many callers a sample keeps.
const DEPTH: usize = 16;

/// Samples the thread that started it until [`Sampler::finish`].
pub struct Sampler {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<HashMap<Vec<u64>, u64>>>,
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE},
        System::{
            Diagnostics::Debug::{
                CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry,
                RtlVirtualUnwind, UNW_FLAG_NHANDLER,
            },
            Threading::{GetCurrentProcess, GetCurrentThread, ResumeThread, SuspendThread},
        },
    };

    /// A handle of the calling thread that other threads can use.
    pub struct Thread(pub HANDLE);
    // SAFETY: a thread handle may be used from any thread.
    unsafe impl Send for Thread {}

    impl Thread {
        /// The thread of this process named `name` (`std::thread::Builder::name`).
        pub fn named(name: &str) -> Option<Self> {
            use windows_sys::Win32::System::{
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                    Thread32Next,
                },
                Threading::{
                    GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_ALL_ACCESS,
                },
            };
            let wanted: Vec<u16> = name.encode_utf16().collect();
            // SAFETY: a snapshot of this process's threads, walked with a sized entry; every
            // handle opened is closed unless it is the one returned.
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
                if snapshot.is_null() || snapshot as isize == -1 {
                    return None;
                }
                let mut entry: THREADENTRY32 = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
                let mut found = None;
                let mut more = Thread32First(snapshot, &mut entry) != 0;
                while more && found.is_none() {
                    if entry.th32OwnerProcessID == GetCurrentProcessId() {
                        let handle = OpenThread(THREAD_ALL_ACCESS, 0, entry.th32ThreadID);
                        if !handle.is_null() {
                            let mut text: windows_sys::core::PWSTR = std::ptr::null_mut();
                            let mut matches = false;
                            if GetThreadDescription(handle, &mut text) >= 0 && !text.is_null() {
                                let len = (0..).take_while(|&i| *text.add(i) != 0).count();
                                matches = std::slice::from_raw_parts(text, len) == wanted;
                                windows_sys::Win32::Foundation::LocalFree(text.cast());
                            }
                            if matches {
                                found = Some(Self(handle));
                            } else {
                                CloseHandle(handle);
                            }
                        }
                    }
                    more = Thread32Next(snapshot, &mut entry) != 0;
                }
                CloseHandle(snapshot);
                found
            }
        }

        pub fn current() -> Option<Self> {
            // SAFETY: the pseudo handle of the calling thread.
            unsafe { Self::copy(GetCurrentThread()) }
        }

        /// A handle of its own for the thread behind `thread`.
        ///
        /// # Safety
        /// `thread` must be a valid thread handle of this process.
        pub unsafe fn copy(thread: HANDLE) -> Option<Self> {
            let mut handle: HANDLE = std::ptr::null_mut();
            // SAFETY: handles of this process, and a place for the copy.
            let ok = unsafe {
                DuplicateHandle(
                    GetCurrentProcess(),
                    thread,
                    GetCurrentProcess(),
                    &mut handle,
                    0,
                    0,
                    DUPLICATE_SAME_ACCESS,
                )
            };
            (ok != 0).then_some(Self(handle))
        }

        /// Where the thread is, then the return addresses of up to `depth` callers: stops it
        /// for the moment it takes to read its registers and walk its stack.
        pub fn sample(&self, depth: usize) -> Option<Vec<u64>> {
            #[repr(align(16))]
            struct Aligned(CONTEXT);
            // SAFETY: `CONTEXT` is plain data; all zeroes is a valid value.
            let mut context = Aligned(unsafe { std::mem::zeroed() });
            context.0.ContextFlags = CONTEXT_FULL_AMD64;
            // SAFETY: the handle is a thread of this process with all access. It stays
            // stopped while its stack is read, and is resumed before this returns.
            unsafe {
                if SuspendThread(self.0) == u32::MAX {
                    return None;
                }
                let ok = GetThreadContext(self.0, &mut context.0);
                let stack = (ok != 0).then(|| walk(&mut context.0, depth));
                ResumeThread(self.0);
                stack
            }
        }
    }

    /// The program counter, then return addresses outwards. Stops at code without unwind
    /// information past the first frame (translated guest code).
    ///
    /// # Safety
    /// `context` must hold the registers of a stopped thread of this process.
    unsafe fn walk(context: &mut CONTEXT, depth: usize) -> Vec<u64> {
        let mut stack = vec![context.Rip];
        while stack.len() <= depth {
            let mut base = 0;
            // SAFETY: a lookup of an address; null when no module has it.
            let entry =
                unsafe { RtlLookupFunctionEntry(context.Rip, &mut base, std::ptr::null_mut()) };
            if entry.is_null() {
                if stack.len() > 1 {
                    break;
                }
                // A leaf function: the return address is on top of the stack.
                // SAFETY: the stopped thread's stack pointer points into its stack.
                context.Rip = unsafe { *(context.Rsp as *const u64) };
                context.Rsp += 8;
            } else {
                let mut data = std::ptr::null_mut();
                let mut frame = 0;
                // SAFETY: the entry describes the code at `Rip`, and the registers are the
                // stopped thread's.
                unsafe {
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        base,
                        context.Rip,
                        entry,
                        context,
                        &mut data,
                        &mut frame,
                        std::ptr::null_mut(),
                    );
                }
            }
            if context.Rip == 0 {
                break;
            }
            stack.push(context.Rip);
        }
        stack
    }

    impl Drop for Thread {
        fn drop(&mut self) {
            // SAFETY: the handle was duplicated for this value alone.
            unsafe { CloseHandle(self.0) };
        }
    }
}

impl Sampler {
    /// Starts sampling `thread`, or the calling thread.
    #[cfg(windows)]
    pub fn start(thread: Option<&std::thread::JoinHandle<()>>) -> Option<Self> {
        use std::os::windows::io::AsRawHandle as _;
        // `SHOCORA_SAMPLE_THREAD=gpu`: the command processor's thread.
        let named = std::env::var("SHOCORA_SAMPLE_THREAD").is_ok_and(|t| t == "gpu");
        let thread = match thread {
            _ if named => os::Thread::named("shocora gpu")?,
            // SAFETY: a join handle holds a valid handle of its thread.
            Some(thread) => unsafe { os::Thread::copy(thread.as_raw_handle()) }?,
            None => os::Thread::current()?,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("shocora sampler".into())
            .spawn(move || {
                let mut counts = HashMap::new();
                while !stopped.load(Ordering::Relaxed) {
                    if let Some(stack) = thread.sample(DEPTH) {
                        *counts.entry(stack).or_insert(0) += 1;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                counts
            })
            .ok()?;
        Some(Self { stop, worker: Some(worker) })
    }

    #[cfg(not(windows))]
    pub fn start(_thread: Option<&std::thread::JoinHandle<()>>) -> Option<Self> {
        None
    }

    /// Stops sampling and writes the report.
    pub fn finish(mut self, report: &std::path::Path) -> std::io::Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        let counts = self.worker.take().and_then(|w| w.join().ok()).unwrap_or_default();
        // Where in translated code each sample was, for instruction-level breakdowns.
        let mut rips: HashMap<u64, u64> = HashMap::new();
        for (stack, count) in &counts {
            if let Some(&rip) = stack.first() {
                *rips.entry(rip).or_insert(0) += count;
            }
        }
        let rows: String = rips.iter().map(|(rip, count)| format!("{rip:x} {count}\n")).collect();
        let mut rips_path = report.as_os_str().to_owned();
        rips_path.push(".rips");
        std::fs::write(rips_path, rows)?;
        std::fs::write(report, summarize(&counts))
    }
}

/// One installed translation from the `SHOCORA_JIT_MAP` file.
struct Translation {
    start: u64,
    size: u64,
    pc: u32,
    optimized: bool,
}

fn jit_map() -> Vec<Translation> {
    let Some(path) = std::env::var_os("SHOCORA_JIT_MAP") else { return Vec::new() };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut rows: Vec<Translation> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let start = u64::from_str_radix(fields.next()?, 16).ok()?;
            let size = u64::from_str_radix(fields.next()?, 16).ok()?;
            let pc = u32::from_str_radix(fields.next()?, 16).ok()?;
            let optimized = fields.next()? == "opt";
            Some(Translation { start, size, pc, optimized })
        })
        .collect();
    rows.sort_by_key(|row| row.start);
    rows
}

/// The host function at `address`, cached.
fn host_name(names: &mut HashMap<u64, String>, address: u64) -> String {
    names
        .entry(address)
        .or_insert_with(|| {
            let mut name = None;
            backtrace::resolve(address as *mut std::ffi::c_void, |symbol| {
                if name.is_none() {
                    name = symbol.name().map(|n| format!("{n:#}"));
                }
            });
            name.unwrap_or_else(|| "?".to_owned())
        })
        .clone()
}

/// Whether `name` is the system's or the standard library's, not this program's.
fn is_system(name: &str) -> bool {
    name.starts_with("Nt")
        || name.starts_with("Zw")
        || name.starts_with("Rtl")
        || name.starts_with("Tp")
        || name.starts_with("Wait")
        || name.starts_with("Sleep")
        || name.starts_with("std::")
        || name.starts_with("core::")
        || name.starts_with("parking_lot")
        || name == "?"
}

/// What the samples were in: guest code by translation, host code by function, and the
/// waits by the program's functions that waited.
fn summarize(counts: &HashMap<Vec<u64>, u64>) -> String {
    let rows = jit_map();
    let mut names = HashMap::new();
    let total: u64 = counts.values().sum();
    let mut guest: HashMap<(u32, bool), u64> = HashMap::new();
    let mut host: HashMap<String, u64> = HashMap::new();
    let mut waits: HashMap<String, u64> = HashMap::new();
    for (stack, &count) in counts {
        let Some(&rip) = stack.first() else { continue };
        let index = rows.partition_point(|row| row.start <= rip);
        let row = index.checked_sub(1).map(|i| &rows[i]);
        if let Some(row) = row.filter(|row| rip < row.start + row.size) {
            *guest.entry((row.pc, row.optimized)).or_insert(0) += count;
            continue;
        }
        let name = host_name(&mut names, rip);
        if is_system(&name) {
            let callers: Vec<String> = stack[1..]
                .iter()
                .map(|&address| host_name(&mut names, address))
                .filter(|name| !is_system(name))
                .take(3)
                .collect();
            *waits.entry(format!("{name} < {}", callers.join(" < "))).or_insert(0) += count;
        }
        *host.entry(name).or_insert(0) += count;
    }
    let guest_total: u64 = guest.values().sum();
    let percent = |n: u64| n as f64 * 100.0 / total.max(1) as f64;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{total} samples; translated guest code {:.1}%, host {:.1}%",
        percent(guest_total),
        percent(total - guest_total)
    );
    let mut host: Vec<_> = host.into_iter().collect();
    host.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let _ = writeln!(out, "\nhost functions:");
    for (name, count) in host.iter().take(60) {
        let _ = writeln!(out, "{:6.2}% {count:7} {name}", percent(*count));
    }
    let mut waits: Vec<_> = waits.into_iter().collect();
    waits.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let _ = writeln!(out, "\nin the system, by caller:");
    for (site, count) in waits.iter().take(40) {
        let _ = writeln!(out, "{:6.2}% {count:7} {site}", percent(*count));
    }
    let mut guest: Vec<_> = guest.into_iter().collect();
    guest.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let _ = writeln!(out, "\nguest translations (entry pc):");
    for ((pc, optimized), count) in guest.iter().take(60) {
        let tier = if *optimized { "opt" } else { "quick" };
        let _ = writeln!(out, "{:6.2}% {count:7} {pc:08x} {tier}", percent(*count));
    }
    out
}
