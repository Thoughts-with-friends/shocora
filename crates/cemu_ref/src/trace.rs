//! Reader of the instruction trace written by `xtask/cemu/trace.patch`.
//!
//! File layout (little endian): the header `CTRC`, version 1, then one record per
//! interpreted instruction: core index, opcode, [`State`] before, [`State`] after, the number
//! of memory accesses and the accesses (kind, size, address, value).
use std::path::Path;

pub const MAGIC: u32 = 0x4352_5443;
pub const VERSION: u32 = 1;

/// `shocora_trace::State`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub ip: u32,
    pub gpr: [u32; 32],
    /// `fp0int`, `fp1int`
    pub fpr: [[u64; 2]; 32],
    /// `cr[0]` is bit 31
    pub cr: u32,
    /// `PPCInterpreter_getXER`
    pub xer: u32,
    pub lr: u32,
    pub ctr: u32,
    pub fpscr: u32,
    pub ugqr: [u32; 8],
    pub reserved_mem_addr: u32,
    pub reserved_mem_value: u32,
}

impl State {
    /// Bytes on disk.
    pub const SIZE: usize = 4 + 32 * 4 + 32 * 16 + 5 * 4 + 8 * 4 + 2 * 4;
}

/// A guest memory access of the instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub write: bool,
    /// 1, 2, 4 or 8 bytes
    pub size: u8,
    pub addr: u32,
    /// The value as the guest sees it (big endian in memory)
    pub value: u64,
}

impl Access {
    pub const SIZE: usize = 1 + 1 + 4 + 8;
}

#[derive(Clone, Debug)]
pub struct Step {
    pub core: u32,
    pub opcode: u32,
    pub pre: State,
    pub post: State,
    pub accesses: Vec<Access>,
}

/// A little-endian cursor that stops at the end.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let end = self.pos.checked_add(N)?;
        let bytes = self.data.get(self.pos..end)?;
        self.pos = end;
        bytes.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take::<1>()?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take()?))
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
        s.reserved_mem_addr = self.u32()?;
        s.reserved_mem_value = self.u32()?;
        Some(s)
    }

    fn step(&mut self) -> Option<Step> {
        let core = self.u32()?;
        let opcode = self.u32()?;
        let pre = self.state()?;
        let post = self.state()?;
        let count = self.u32()?;
        let mut accesses = Vec::with_capacity(count.min(64) as usize);
        for _ in 0..count {
            let write = self.u8()? != 0;
            let size = self.u8()?;
            let addr = self.u32()?;
            let value = self.u64()?;
            accesses.push(Access { write, size, addr, value });
        }
        Some(Step { core, opcode, pre, post, accesses })
    }
}

/// Parses a whole trace. A record cut off at the end (Cemu was closed mid-write) is dropped.
pub fn parse(data: &[u8]) -> Result<Vec<Step>, String> {
    let mut c = Cursor { data, pos: 0 };
    let (magic, version) = (c.u32(), c.u32());
    if magic != Some(MAGIC) || version != Some(VERSION) {
        return Err(format!("not a version {VERSION} trace: {magic:x?} {version:?}"));
    }
    let mut steps = Vec::new();
    while let Some(step) = c.step() {
        steps.push(step);
    }
    Ok(steps)
}

/// Reads and parses `path`.
pub fn read(path: &Path) -> Result<Vec<Step>, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&data)
}

/// Every `trace.bin` among the [`crate::captures`].
pub fn traces() -> Vec<std::path::PathBuf> {
    crate::captures().into_iter().map(|d| d.join("trace.bin")).filter(|p| p.is_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_record() {
        let mut data = Vec::new();
        data.extend(MAGIC.to_le_bytes());
        data.extend(VERSION.to_le_bytes());
        data.extend(1_u32.to_le_bytes());
        data.extend(0x3860_0001_u32.to_le_bytes());
        data.extend([0_u8; State::SIZE]);
        let mut post = vec![0_u8; State::SIZE];
        post[4 + 3 * 4] = 1;
        data.extend(&post);
        data.extend(1_u32.to_le_bytes());
        data.extend([1_u8, 4]);
        data.extend(0x1000_u32.to_le_bytes());
        data.extend(7_u64.to_le_bytes());
        // a cut off record
        data.extend([0_u8; 9]);
        let steps = parse(&data).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].post.gpr[3], 1);
        assert_eq!(steps[0].accesses[0], Access { write: true, size: 4, addr: 0x1000, value: 7 });
    }
}
