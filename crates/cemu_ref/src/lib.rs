//! Reference values captured from Cemu, for equality tests of `crates/cemu`.
//!
//! Cemu (a separate copy with `xtask/cemu/trace.patch`) runs the developer's own ROM and
//! writes what it saw into the git-ignored `cemu_ref/` directory at the workspace root.
//! Tests of `crates/cemu` read it back here and check that the port produces the same values.
//! Nothing read from a ROM is stored in the repository. Without a capture (a fresh clone, CI)
//! [`require!`] prints why and the test passes.
use std::path::{Path, PathBuf};

pub mod expheap;
pub mod snapshot;
pub mod sysarea;
pub mod trace;

/// The workspace root.
pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The git-ignored capture directory, `<workspace>/cemu_ref`.
pub fn capture_root() -> PathBuf {
    workspace_root().join("cemu_ref")
}

/// The keys of `shocora.toml` that locate the developer's ROMs.
#[derive(serde::Deserialize, Debug, Default)]
struct Config {
    last_title: Option<PathBuf>,
    #[serde(default)]
    rom_dirs: Vec<PathBuf>,
}

fn config() -> Config {
    std::fs::read_to_string(workspace_root().join("shocora.toml"))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

/// Whether `dir` is an installed title: `code/app.xml` and `meta/meta.xml` are there.
pub fn is_title(dir: &Path) -> bool {
    dir.join("code/app.xml").is_file() && dir.join("meta/meta.xml").is_file()
}

/// Every title of `shocora.toml`: `last_title` first, then those directly inside `rom_dirs`.
pub fn titles() -> Vec<PathBuf> {
    let config = config();
    let mut titles: Vec<PathBuf> = config.last_title.into_iter().filter(|t| is_title(t)).collect();
    for dir in &config.rom_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut found: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| is_title(p)).collect();
        found.sort();
        found.retain(|t| !titles.contains(t));
        titles.extend(found);
    }
    titles
}

/// Captures under [`capture_root`], one directory per run, sorted by name.
pub fn captures() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(capture_root()) else { return Vec::new() };
    let mut found: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    found.sort();
    found
}

/// Evaluates to the value of an `Option`, or prints why and returns from the test.
#[macro_export]
macro_rules! require {
    ($value:expr, $why:expr) => {
        match $value {
            Some(value) => value,
            None => {
                eprintln!("skipped: {}", $why);
                return;
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_root_is_in_the_workspace() {
        assert!(capture_root().ends_with("cemu_ref"));
        assert!(workspace_root().join("Cargo.toml").is_file());
    }
}
