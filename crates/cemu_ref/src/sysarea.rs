//! `CEMU_SYSAREA` captures (`sysarea.txt`): Cemu's system area allocations and static data blocks.
//!
//! Lines: `A <size> <alignment> <result>` (`coreinit_allocFromSysArea`), `F <mptr>` (free),
//! `S <mode> <size> <alignment> <address> <count>` (`CafeStaticData::Allocate`) followed by one
//! `V <size> <alignment> <type>` per variable, and `M <module>` before each HLE module's `RPLMapped`.
//! Numbers are hexadecimal except `mode` and `count`.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Alloc { size: u32, alignment: u32, result: u32 },
    Free(u32),
    Static { mode: u32, size: u32, alignment: u32, address: u32, vars: Vec<(u32, u32, String)> },
    Mapped(String),
}

fn hex(s: Option<&str>) -> Result<u32, String> {
    let s = s.ok_or("missing field")?;
    u32::from_str_radix(s, 16).map_err(|e| format!("{s}: {e}"))
}

/// Parses a capture.
pub fn parse(text: &str) -> Result<Vec<Event>, String> {
    let mut events = Vec::new();
    for line in text.lines().map(str::trim_end) {
        let mut it = line.split(' ');
        match it.next() {
            Some("A") => events.push(Event::Alloc {
                size: hex(it.next())?,
                alignment: hex(it.next())?,
                result: hex(it.next())?,
            }),
            Some("F") => events.push(Event::Free(hex(it.next())?)),
            Some("S") => events.push(Event::Static {
                mode: it.next().and_then(|s| s.parse().ok()).ok_or("bad mode")?,
                size: hex(it.next())?,
                alignment: hex(it.next())?,
                address: hex(it.next())?,
                vars: Vec::new(),
            }),
            Some("V") => {
                let size = hex(it.next())?;
                let alignment = hex(it.next())?;
                let name = it.collect::<Vec<_>>().join(" ");
                match events.last_mut() {
                    Some(Event::Static { vars, .. }) => vars.push((size, alignment, name)),
                    _ => return Err(format!("V without S: {line}")),
                }
            }
            Some("M") => events.push(Event::Mapped(it.next().unwrap_or_default().to_owned())),
            Some("") | None => {}
            Some(_) => return Err(format!("unknown line: {line}")),
        }
    }
    Ok(events)
}

/// Reads `path`.
pub fn read(path: &Path) -> Result<Vec<Event>, String> {
    parse(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
}

/// Every `cemu_ref/*/sysarea.txt`.
pub fn captures() -> Vec<PathBuf> {
    crate::captures().into_iter().map(|d| d.join("sysarea.txt")).filter(|p| p.is_file()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines() {
        let e = parse("M coreinit\nA 0038d9a0 00000040 0e000000\nS 0 00000010 00000020 0e000000 1\nV 00000010 00000020 struct a b\nF 0e000000\n").unwrap();
        assert_eq!(e[0], Event::Mapped("coreinit".into()));
        assert_eq!(e[1], Event::Alloc { size: 0x38d9a0, alignment: 0x40, result: 0x0e00_0000 });
        let Event::Static { vars, .. } = &e[2] else { panic!() };
        assert_eq!(vars[0], (0x10, 0x20, "struct a b".into()));
        assert_eq!(e[3], Event::Free(0x0e00_0000));
    }
}
