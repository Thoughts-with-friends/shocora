//! Reader for `snapshot.bin`: the main module's memory right after `RPLLoader_LoadFromMemory`
//! in Cemu (`CEMU_SNAPSHOT=<file>`, see `xtask/cemu/trace.patch`).
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"CSNP";
const VERSION: u32 = 1;

/// One guest region: its address and bytes.
#[derive(Debug)]
pub struct Region {
    pub addr: u32,
    pub data: Vec<u8>,
}

/// A loader snapshot.
#[derive(Debug)]
pub struct Snapshot {
    pub entrypoint: u32,
    pub patch_crc: u32,
    pub sda1: u32,
    pub sda2: u32,
    /// text, data, loaderInfo
    pub regions: Vec<Region>,
}

fn u32_at(data: &[u8], pos: &mut usize) -> Option<u32> {
    let v = data.get(*pos..pos.checked_add(4)?)?;
    *pos = pos.checked_add(4)?;
    Some(u32::from_le_bytes(v.try_into().ok()?))
}

/// Parses a snapshot file's bytes.
pub fn parse(data: &[u8]) -> Result<Snapshot, String> {
    if data.get(..4) != Some(MAGIC.as_slice()) {
        return Err("not a snapshot".into());
    }
    let mut pos = 4;
    let mut next = || u32_at(data, &mut pos).ok_or_else(|| "truncated snapshot".to_owned());
    if next()? != VERSION {
        return Err("unknown snapshot version".into());
    }
    let (entrypoint, patch_crc, sda1, sda2) = (next()?, next()?, next()?, next()?);
    let count = next()?;
    let mut regions = Vec::new();
    for _ in 0..count {
        let addr = u32_at(data, &mut pos).ok_or("truncated snapshot")?;
        let size = u32_at(data, &mut pos).ok_or("truncated snapshot")? as usize;
        let bytes = if addr != 0 && size != 0 {
            let end = pos.checked_add(size).ok_or("truncated snapshot")?;
            let b = data.get(pos..end).ok_or("truncated snapshot")?.to_vec();
            pos = end;
            b
        } else {
            Vec::new()
        };
        regions.push(Region { addr, data: bytes });
    }
    Ok(Snapshot { entrypoint, patch_crc, sda1, sda2, regions })
}

/// Reads and parses a snapshot file.
pub fn read(path: &Path) -> Result<Snapshot, String> {
    parse(&std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// Every `cemu_ref/*/snapshot.bin`.
pub fn snapshots() -> Vec<PathBuf> {
    crate::captures().into_iter().map(|d| d.join("snapshot.bin")).filter(|p| p.is_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_snapshot() {
        let mut d = MAGIC.to_vec();
        for v in [VERSION, 0x0200_0100, 0xAB, 1, 2, 2, 0x0200_0000, 2] {
            d.extend(v.to_le_bytes());
        }
        d.extend([7, 8]);
        d.extend(0_u32.to_le_bytes());
        d.extend(0_u32.to_le_bytes());
        let s = parse(&d).unwrap();
        assert_eq!(s.entrypoint, 0x0200_0100);
        assert_eq!(s.regions[0].data, vec![7, 8]);
        assert!(s.regions[1].data.is_empty());
        assert!(parse(&d[..10]).is_err());
    }
}
