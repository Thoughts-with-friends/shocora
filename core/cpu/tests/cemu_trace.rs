//! The interpreter against Cemu, one instruction at a time.
//!
//! Cemu (a copy with the shocora trace patch, run with `CEMU_TRACE=<file>`) records every
//! instruction it interprets: the registers before and after it and every byte it read or wrote.
//! The captures live in the git-ignored `<workspace>/cemu_ref/*/trace.bin`. This test puts each
//! instruction's "before" state and the memory Cemu read into our interpreter, runs that one
//! instruction and checks the registers and written memory against Cemu's "after" state.
//!
//! `jit_matches_cemu` does the same through the JIT (up to a few thousand instructions per
//! mnemonic, as each one is translated on its own): the instruction is followed by an HLE call,
//! and so is its branch target, so the translated block ends there.
//!
//! Without captures (a fresh clone, CI) it passes and says why.
//!
//! Format (little endian): header `CTRC`, version 1, then records of
//! `core u32, opcode u32, pre State, post State, access count u32, accesses`.
//! `State` is ip, gpr[32], fpr[32][2] (raw bits), cr (bit 31 = CR0 LT), xer, lr, ctr, fpscr,
//! ugqr[8], reserved address, reserved value. An access is kind u8 (0 read, 1 write), size u8,
//! address u32, value u64 (the value as a number, big endian in guest memory).
use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use wiiu_cpu::{Bus, BusError, CpuState, Fpr, Jit, StepEvent, decode, encode_hle_call, step};
use wiiu_memory::Memory;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    ip: u32,
    gpr: [u32; 32],
    fpr: [[u64; 2]; 32],
    cr: u32,
    xer: u32,
    lr: u32,
    ctr: u32,
    fpscr: u32,
    ugqr: [u32; 8],
    reserved_addr: u32,
    reserved_value: u32,
}

#[derive(Clone, Copy, Debug)]
struct Access {
    write: bool,
    size: u8,
    address: u32,
    value: u64,
}

struct Record {
    opcode: u32,
    pre: State,
    post: State,
    accesses: Vec<Access>,
}

struct Reader<R: Read> {
    input: R,
}

impl<R: Read> Reader<R> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0; N];
        self.input.read_exact(&mut b).ok()?;
        Some(b)
    }
    fn u32(&mut self) -> Option<u32> {
        self.bytes::<4>().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.bytes::<8>().map(u64::from_le_bytes)
    }
    fn state(&mut self) -> Option<State> {
        let mut s = State { ip: self.u32()?, ..State::default() };
        for g in &mut s.gpr {
            *g = self.u32()?;
        }
        for f in &mut s.fpr {
            *f = [self.u64()?, self.u64()?];
        }
        s.cr = self.u32()?;
        s.xer = self.u32()?;
        s.lr = self.u32()?;
        s.ctr = self.u32()?;
        s.fpscr = self.u32()?;
        for q in &mut s.ugqr {
            *q = self.u32()?;
        }
        s.reserved_addr = self.u32()?;
        s.reserved_value = self.u32()?;
        Some(s)
    }
    /// The next record; `None` at the end (a record cut off by the end of a capture too).
    fn record(&mut self) -> Option<Record> {
        let _core = self.u32()?;
        let opcode = self.u32()?;
        let pre = self.state()?;
        let post = self.state()?;
        let count = self.u32()?;
        let mut accesses = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let [kind, size] = self.bytes::<2>()?;
            accesses.push(Access {
                write: kind == 1,
                size,
                address: self.u32()?,
                value: self.u64()?,
            });
        }
        Some(Record { opcode, pre, post, accesses })
    }
}

fn captures() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cemu_ref");
    let Ok(dirs) = std::fs::read_dir(root) else { return Vec::new() };
    let mut found: Vec<PathBuf> =
        dirs.flatten().map(|d| d.path().join("trace.bin")).filter(|p| p.is_file()).collect();
    found.sort();
    found
}

/// Memory made of what Cemu read, byte by byte. Writes are recorded on their own.
#[derive(Default)]
struct TraceBus {
    memory: HashMap<u32, u8>,
    written: BTreeMap<u32, u8>,
    code: (u32, u32),
    unknown_read: Option<u32>,
}

impl TraceBus {
    fn get(&mut self, address: u32, size: u32) -> u64 {
        let mut v = 0_u64;
        for i in 0..size {
            let a = address.wrapping_add(i);
            let byte = match self.memory.get(&a) {
                Some(b) => *b,
                None => {
                    self.unknown_read.get_or_insert(a);
                    0
                }
            };
            v = (v << 8) | u64::from(byte);
        }
        v
    }
    fn put(&mut self, address: u32, size: u32, value: u64) {
        for i in 0..size {
            let a = address.wrapping_add(i);
            #[allow(clippy::cast_possible_truncation)]
            let byte = (value >> (8 * (size - 1 - i))) as u8;
            self.memory.insert(a, byte);
            self.written.insert(a, byte);
        }
    }
}

#[allow(clippy::cast_possible_truncation)]
impl Bus for TraceBus {
    fn read_u8(&mut self, a: u32) -> Result<u8, BusError> {
        Ok(self.get(a, 1) as u8)
    }
    fn read_u16(&mut self, a: u32) -> Result<u16, BusError> {
        Ok(self.get(a, 2) as u16)
    }
    fn read_u32(&mut self, a: u32) -> Result<u32, BusError> {
        Ok(self.get(a, 4) as u32)
    }
    fn read_u64(&mut self, a: u32) -> Result<u64, BusError> {
        Ok(self.get(a, 8))
    }
    fn write_u8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.put(a, 1, v.into());
        Ok(())
    }
    fn write_u16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.put(a, 2, v.into());
        Ok(())
    }
    fn write_u32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.put(a, 4, v.into());
        Ok(())
    }
    fn write_u64(&mut self, a: u32, v: u64) -> Result<(), BusError> {
        self.put(a, 8, v);
        Ok(())
    }
    fn timebase(&mut self) -> u64 {
        0
    }
    fn fetch(&mut self, address: u32) -> Result<u32, BusError> {
        if address == self.code.0 { Ok(self.code.1) } else { Err(BusError { address }) }
    }
}

/// Instructions whose result depends on state the capture does not hold.
fn excluded(opcode: u32) -> bool {
    let primary = opcode >> 26;
    if primary == 1 || primary == 17 {
        return true; // HLE call, sc
    }
    if primary == 31 {
        let xo = (opcode >> 1) & 0x3FF;
        let spr = ((opcode >> 16) & 0x1F) | (((opcode >> 11) & 0x1F) << 5);
        match xo {
            371 => return true, // mftb
            // mfspr / mtspr of SPRs not in the capture (LR, CTR, XER and UGQR are)
            339 | 467 => return !matches!(spr, 1 | 8 | 9 | 896..=903),
            83 | 146 | 595 | 659 | 210 | 242 => return true, // msr / sr
            _ => {}
        }
    }
    false
}

fn load(state: &mut CpuState, s: &State) {
    state.gpr = s.gpr;
    for (f, bits) in state.fpr.iter_mut().zip(&s.fpr) {
        *f = Fpr { ps0: f64::from_bits(bits[0]), ps1: f64::from_bits(bits[1]) };
    }
    state.pc = s.ip;
    state.lr = s.lr;
    state.ctr = s.ctr;
    state.cr = s.cr;
    state.set_xer(s.xer);
    state.fpscr = s.fpscr;
    state.gqr = s.ugqr;
    state.reservation = if s.reserved_addr != 0 {
        wiiu_cpu::state::Reservation { valid: 1, address: s.reserved_addr, value: s.reserved_value }
    } else {
        wiiu_cpu::state::Reservation::default()
    };
}

fn save(state: &CpuState) -> State {
    let mut s = State {
        ip: state.pc,
        gpr: state.gpr,
        cr: state.cr,
        xer: state.xer(),
        lr: state.lr,
        ctr: state.ctr,
        fpscr: state.fpscr,
        ugqr: state.gqr,
        ..State::default()
    };
    for (bits, f) in s.fpr.iter_mut().zip(&state.fpr) {
        *bits = [f.ps0.to_bits(), f.ps1.to_bits()];
    }
    s
}

/// Names the registers that differ.
fn diff(ours: &State, cemu: &State) -> String {
    let mut out = Vec::new();
    if ours.ip != cemu.ip {
        out.push(format!("pc {:08x} != {:08x}", ours.ip, cemu.ip));
    }
    for i in 0..32 {
        if ours.gpr[i] != cemu.gpr[i] {
            out.push(format!("r{i} {:08x} != {:08x}", ours.gpr[i], cemu.gpr[i]));
        }
        for p in 0..2 {
            if ours.fpr[i][p] != cemu.fpr[i][p] {
                out.push(format!("f{i}.ps{p} {:016x} != {:016x}", ours.fpr[i][p], cemu.fpr[i][p]));
            }
        }
    }
    for (name, a, b) in [
        ("cr", ours.cr, cemu.cr),
        ("xer", ours.xer, cemu.xer),
        ("lr", ours.lr, cemu.lr),
        ("ctr", ours.ctr, cemu.ctr),
        ("fpscr", ours.fpscr, cemu.fpscr),
    ] {
        if a != b {
            out.push(format!("{name} {a:08x} != {b:08x}"));
        }
    }
    for i in 0..8 {
        if ours.ugqr[i] != cemu.ugqr[i] {
            out.push(format!("gqr{i} {:08x} != {:08x}", ours.ugqr[i], cemu.ugqr[i]));
        }
    }
    out.join(", ")
}

#[derive(Default)]
struct Tally {
    checked: u64,
    mismatches: BTreeMap<String, (u64, String)>,
}

fn check(record: &Record, tally: &mut Tally) {
    if excluded(record.opcode) {
        return;
    }
    let name = format!("{:?}", decode(record.opcode));
    let mut bus = TraceBus { code: (record.pre.ip, record.opcode), ..TraceBus::default() };
    for a in record.accesses.iter().filter(|a| !a.write) {
        for i in 0..u32::from(a.size) {
            #[allow(clippy::cast_possible_truncation)]
            let byte = (a.value >> (8 * (u32::from(a.size) - 1 - i))) as u8;
            bus.memory.entry(a.address.wrapping_add(i)).or_insert(byte);
        }
    }
    // Cemu's bytes: what each write left
    let mut expected = BTreeMap::new();
    for a in record.accesses.iter().filter(|a| a.write) {
        for i in 0..u32::from(a.size) {
            #[allow(clippy::cast_possible_truncation)]
            let byte = (a.value >> (8 * (u32::from(a.size) - 1 - i))) as u8;
            expected.insert(a.address.wrapping_add(i), byte);
        }
    }
    // the targets hold something else first, so a skipped write shows
    for (a, b) in &expected {
        bus.memory.entry(*a).or_insert(!*b);
    }
    let mut state = CpuState::new(0);
    load(&mut state, &record.pre);
    tally.checked += 1;
    let problem = match step(&mut state, &mut bus) {
        Err(e) => Some(format!("error {e}")),
        Ok(StepEvent::Continue | StepEvent::Trap) => {
            let ours = save(&state);
            let regs = diff(&ours, &record.post);
            let memory = if bus.written == expected {
                String::new()
            } else {
                format!("memory {:x?} != {:x?}", bus.written, expected)
            };
            let all = [regs, memory].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
            (!all.is_empty()).then(|| all.join("; "))
        }
        Ok(event) => Some(format!("event {event:?}")),
    };
    if let Some(problem) = problem {
        let entry = tally.mismatches.entry(name).or_insert((0, String::new()));
        entry.0 += 1;
        if entry.1.is_empty() {
            entry.1 = format!("{:08x} at {:08x}: {problem}", record.opcode, record.pre.ip);
        }
    }
}

#[test]
fn interpreter_matches_cemu() {
    let files = captures();
    if files.is_empty() {
        eprintln!("no cemu_ref/*/trace.bin; skipped");
        return;
    }
    let mut tally = Tally::default();
    for path in &files {
        let mut reader =
            Reader { input: BufReader::with_capacity(1 << 20, std::fs::File::open(path).unwrap()) };
        let header = (reader.u32(), reader.u32());
        assert_eq!(header, (Some(0x4352_5443), Some(1)), "{}", path.display());
        while let Some(record) = reader.record() {
            check(&record, &mut tally);
        }
    }
    let wrong: u64 = tally.mismatches.values().map(|m| m.0).sum();
    for (name, (count, first)) in &tally.mismatches {
        eprintln!("{name}: {count} mismatches, first {first}");
    }
    eprintln!("{} instructions from {} captures, {wrong} mismatches", tally.checked, files.len());
    assert_eq!(wrong, 0);
}

/// Guest memory laid out as a game's, flat, so the JIT reaches it directly.
struct FlatBus(Memory);

#[allow(clippy::cast_possible_truncation)]
impl Bus for FlatBus {
    fn read_u8(&mut self, a: u32) -> Result<u8, BusError> {
        self.0.read_u8(a).map_err(|_| BusError { address: a })
    }
    fn read_u16(&mut self, a: u32) -> Result<u16, BusError> {
        self.0.read_u16(a).map_err(|_| BusError { address: a })
    }
    fn read_u32(&mut self, a: u32) -> Result<u32, BusError> {
        self.0.read_u32(a).map_err(|_| BusError { address: a })
    }
    fn read_u64(&mut self, a: u32) -> Result<u64, BusError> {
        self.0.read_u64(a).map_err(|_| BusError { address: a })
    }
    fn write_u8(&mut self, a: u32, v: u8) -> Result<(), BusError> {
        self.0.write_u8(a, v).map_err(|_| BusError { address: a })
    }
    fn write_u16(&mut self, a: u32, v: u16) -> Result<(), BusError> {
        self.0.write_u16(a, v).map_err(|_| BusError { address: a })
    }
    fn write_u32(&mut self, a: u32, v: u32) -> Result<(), BusError> {
        self.0.write_u32(a, v).map_err(|_| BusError { address: a })
    }
    fn write_u64(&mut self, a: u32, v: u64) -> Result<(), BusError> {
        self.0.write_u64(a, v).map_err(|_| BusError { address: a })
    }
    fn timebase(&mut self) -> u64 {
        0
    }
    fn fast_memory(&mut self) -> Option<*mut u8> {
        Some(self.0.host_base())
    }
}

/// HLE indices that end the translated block after the instruction, and at its branch target.
const AFTER: u32 = 0x3F_FFF0;
const TARGET: u32 = 0x3F_FFF1;

fn bytes_of(access: &Access) -> impl Iterator<Item = (u32, u8)> + '_ {
    (0..u32::from(access.size)).map(move |i| {
        #[allow(clippy::cast_possible_truncation)]
        let byte = (access.value >> (8 * (u32::from(access.size) - 1 - i))) as u8;
        (access.address.wrapping_add(i), byte)
    })
}

#[allow(clippy::expect_used)] // every address was checked as mapped above
fn check_jit(record: &Record, jit: &Jit, bus: &mut FlatBus, tally: &mut Tally) -> bool {
    let pc = record.pre.ip;
    let next = pc.wrapping_add(4);
    let target = record.post.ip;
    if target == pc {
        return false; // a branch to itself
    }
    let code: Vec<(u32, u32)> = if target == next {
        vec![(pc, record.opcode), (next, encode_hle_call(AFTER))]
    } else {
        vec![(pc, record.opcode), (next, encode_hle_call(AFTER)), (target, encode_hle_call(TARGET))]
    };
    // everything must be mapped, and data must not overlap the code
    let mapped = code.iter().all(|(a, _)| bus.0.is_mapped(*a, 4))
        && record.accesses.iter().all(|a| bus.0.is_mapped(a.address, a.size.into()));
    let overlaps = record.accesses.iter().any(|a| {
        code.iter().any(|(c, _)| {
            a.address < c.wrapping_add(4) && *c < a.address.wrapping_add(a.size.into())
        })
    });
    if !mapped || overlaps {
        return false;
    }
    for (a, word) in &code {
        bus.0.write_u32(*a, *word).expect("checked as mapped");
        jit.invalidate(*a, 4);
    }
    for (a, b) in record.accesses.iter().filter(|a| !a.write).flat_map(bytes_of) {
        bus.0.write_u8(a, b).expect("checked as mapped");
    }
    let mut expected = BTreeMap::new();
    for (a, b) in record.accesses.iter().filter(|a| a.write).flat_map(bytes_of) {
        expected.insert(a, b);
    }
    let read: BTreeMap<u32, u8> =
        record.accesses.iter().filter(|a| !a.write).flat_map(bytes_of).collect();
    for (a, b) in &expected {
        // poison: what Cemu read there first, else anything but the result
        bus.0.write_u8(*a, read.get(a).copied().unwrap_or(!*b)).expect("checked as mapped");
    }
    let mut state = CpuState::new(0);
    load(&mut state, &record.pre);
    tally.checked += 1;
    let problem = match jit.run(&mut state, bus, 16) {
        Err(e) => Some(format!("error {e}")),
        Ok((StepEvent::HleCall(index), _)) if index == AFTER || index == TARGET => {
            let mut ours = save(&state);
            ours.ip = if index == AFTER { next } else { target };
            let regs = diff(&ours, &record.post);
            let wrong: Vec<String> = expected
                .iter()
                .filter_map(|(a, b)| {
                    let got = bus.0.read_u8(*a).expect("checked as mapped");
                    (got != *b).then(|| format!("[{a:08x}] {got:02x} != {b:02x}"))
                })
                .collect();
            let all =
                [regs, wrong.join(" ")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
            (!all.is_empty()).then(|| all.join("; "))
        }
        Ok(other) => Some(format!("event {other:?}")),
    };
    if let Some(problem) = problem {
        let name = format!("{:?}", decode(record.opcode));
        let entry = tally.mismatches.entry(name).or_insert((0, String::new()));
        entry.0 += 1;
        if entry.1.is_empty() {
            entry.1 = format!("{:08x} at {:08x}: {problem}", record.opcode, pc);
        }
    }
    true
}

#[test]
fn jit_matches_cemu() {
    /// Instructions per mnemonic: each is translated on its own, which takes a while.
    const PER_MNEMONIC: u32 = 2000;
    let files = captures();
    if files.is_empty() {
        eprintln!("no cemu_ref/*/trace.bin; skipped");
        return;
    }
    let mut bus = FlatBus(Memory::with_game_layout().unwrap());
    let mut jit = Jit::new();
    jit.set_synchronous(true);
    let mut tally = Tally::default();
    let mut per_mnemonic: HashMap<String, u32> = HashMap::new();
    let mut seen_words = std::collections::HashSet::new();
    for path in &files {
        let mut reader =
            Reader { input: BufReader::with_capacity(1 << 20, std::fs::File::open(path).unwrap()) };
        let header = (reader.u32(), reader.u32());
        assert_eq!(header, (Some(0x4352_5443), Some(1)), "{}", path.display());
        while let Some(record) = reader.record() {
            if excluded(record.opcode) {
                continue;
            }
            let name = format!("{:?}", decode(record.opcode));
            let count = per_mnemonic.entry(name).or_insert(0);
            // new encodings always, repeats until the mnemonic has its share
            if *count >= PER_MNEMONIC && !seen_words.insert(record.opcode) {
                continue;
            }
            seen_words.insert(record.opcode);
            if check_jit(&record, &jit, &mut bus, &mut tally) {
                *count += 1;
            }
        }
    }
    let wrong: u64 = tally.mismatches.values().map(|m| m.0).sum();
    for (name, (count, first)) in &tally.mismatches {
        eprintln!("{name}: {count} mismatches, first {first}");
    }
    eprintln!("{} instructions through the JIT, {wrong} mismatches", tally.checked);
    assert_eq!(wrong, 0);
}
