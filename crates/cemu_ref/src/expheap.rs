//! `CEMU_EXPHEAP` captures (`expheap.txt`): every ExpHeap call of a Cemu run that changes a heap,
//! in the order the heaps saw them. All numbers are hexadecimal.
//!
//! `C <start> <size> <flags> <result>` `MEMCreateExpHeapEx`, `D <heap>` `MEMDestroyExpHeap`,
//! `A <heap> <size> <alignment> <result>` `MEMAllocFromExpHeapEx` (size already rounded up),
//! `F <heap> <mem>` `MEMFreeToExpHeap`, `M <heap> <mode>` `MEMSetAllocModeForExpHeap`,
//! `J <heap> <result>` `MEMAdjustExpHeap`, `R <heap> <mem> <size> <result>`
//! `MEMResizeForMBlockExpHeap`, `G <heap> <id>` `MEMSetGroupIDForExpHeap`.
use std::path::{Path, PathBuf};

/// One logged call: its letter and fields
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub op: char,
    pub args: Vec<u32>,
}

/// Parses a capture. A last line cut off by the end of the capture is dropped.
pub fn parse(text: &str) -> Result<Vec<Call>, String> {
    let mut calls = Vec::new();
    let complete = text.rsplit_once('\n').map_or("", |(head, _)| head);
    for line in complete.lines().map(str::trim_end) {
        let mut it = line.split(' ');
        let Some(op) = it.next().and_then(|s| s.chars().next()) else { continue };
        let args = it
            .map(|s| u32::from_str_radix(s, 16).map_err(|e| format!("{line}: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        let want = match op {
            'C' | 'A' | 'R' => 4,
            'F' | 'M' | 'J' | 'G' => 2,
            'D' => 1,
            _ => return Err(format!("unknown line: {line}")),
        };
        if args.len() != want {
            return Err(format!("bad field count: {line}"));
        }
        calls.push(Call { op, args });
    }
    Ok(calls)
}

/// Reads `path`.
pub fn read(path: &Path) -> Result<Vec<Call>, String> {
    parse(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// Every `cemu_ref/*/expheap.txt`.
pub fn captures() -> Vec<PathBuf> {
    crate::captures().into_iter().map(|d| d.join("expheap.txt")).filter(|p| p.is_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_drops_a_cut_line() {
        let c = parse("C 10000000 00001000 00000004 10000000\nA 10000000 00000010 00000004 10000068\nF 1000").unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[1], Call { op: 'A', args: vec![0x1000_0000, 0x10, 4, 0x1000_0068] });
    }
}
