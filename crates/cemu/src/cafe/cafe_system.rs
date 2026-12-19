//! `src/Cafe/CafeSystem.cpp`: starting a title.
//!
//! Only the steps whose parts are ported run so far: guest memory, the RPL loader's heaps,
//! loading and linking the title's RPX (`LoadMainExecutable`, `RPLLoader_Link`). Running it needs
//! the HLE OS modules (coreinit, ...) and Latte; until then [`load_title`] reports what is
//! missing instead of pretending to start.
use crate::cafe::hw::mmu::mmu::{
    memory_init, memory_map_for_current_title, memory_unmap_for_current_title,
};
use crate::cafe::os::rpl::rpl::{
    CURRENT_TITLE_CODE_DIR, RPLLoader_AddDependency, RPLLoader_GetModuleEntrypoint,
    RPLLoader_InitState, RPLLoader_LoadCoreinit, RPLLoader_LoadFromMemory, RPLLoader_SetMainModule,
    RPLLoader_UnloadAll, RPLLoader_UpdateDependencies,
};
use std::path::{Path, PathBuf};

/// Parts that must be ported before a title can run.
pub const MISSING: &str = "HLE OS modules (coreinit, gx2, vpad, ...), the PPC scheduler, GX2/Latte";

/// The RPX of a title: `path` itself if it is a file, else the only `.rpx` in `<path>/code`.
pub fn find_rpx(path: &Path) -> Result<PathBuf, String> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    let code = path.join("code");
    let entries = std::fs::read_dir(&code).map_err(|e| format!("{}: {e}", code.display()))?;
    entries
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpx")))
        .ok_or_else(|| format!("{}: no .rpx", code.display()))
}

/// Prepares memory and the loader for `path` (a title directory or an RPX) and reads its RPX.
/// Returns an error naming the missing parts: titles cannot run on this core yet.
pub fn load_title(path: &Path) -> Result<(), String> {
    let rpx = find_rpx(path)?;
    let mut data = std::fs::read(&rpx).map_err(|e| format!("{}: {e}", rpx.display()))?;
    let size = u32::try_from(data.len()).map_err(|_| format!("{}: too large", rpx.display()))?;
    // a title loaded before: CafeSystem::ShutdownTitle unloads its modules, then
    // DestroyMemorySpace unmaps its memory
    RPLLoader_UnloadAll();
    memory_unmap_for_current_title();
    memory_init();
    memory_map_for_current_title();
    *CURRENT_TITLE_CODE_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
        rpx.parent().map(Path::to_path_buf);
    RPLLoader_InitState();
    // coreinit is bootstrapped first and then the main game executable is loaded
    RPLLoader_LoadCoreinit();
    // LoadMainExecutable
    let name = rpx.to_string_lossy().replace('\\', "/");
    RPLLoader_AddDependency(&name, true);
    // SAFETY: `data` outlives the call; Cemu frees rpxData right after loading too
    let rpl = unsafe { RPLLoader_LoadFromMemory(data.as_mut_ptr(), size, &name) };
    if rpl.is_null() {
        return Err(format!(
            "{}: failed to run this title because the executable is damaged",
            rpx.display()
        ));
    }
    // SAFETY: just loaded and listed
    unsafe { RPLLoader_SetMainModule(rpl) };
    let entrypoint = RPLLoader_GetModuleEntrypoint(unsafe { &*rpl });
    // link all modules
    RPLLoader_UpdateDependencies();
    Err(format!(
        "crates/cemu loaded and linked {} (entry point {entrypoint:08x}) but cannot run titles yet: \
         {MISSING} are not ported",
        rpx.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real title loads and links twice in a row (the second load unloads the first).
    #[test]
    fn real_title_loads_twice() {
        let Some(title) = cemu_ref::titles().into_iter().next() else {
            eprintln!("no titles in shocora.toml; skipped");
            return;
        };
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for _ in 0..2 {
            let err = load_title(&title).unwrap_err();
            assert!(err.contains("loaded and linked"), "{err}");
        }
    }

    #[test]
    fn missing_title_is_an_error() {
        let err = load_title(Path::new("does/not/exist")).unwrap_err();
        assert!(err.contains("code"), "{err}");
    }

    /// The system area allocations of a title load (the coreinit static data, `gCoreinitData`, the
    /// RPX name, ...) match Cemu's `CEMU_SYSAREA` capture in order, size, alignment and, when this
    /// process had not used the system area before, address. Also the coreinit static variable
    /// layout.
    #[test]
    fn sysarea_allocations_match_cemu() {
        use crate::cafe::os::libs::coreinit::coreinit::g_coreinitStaticData;
        use crate::cafe::os::libs::coreinit::coreinit_mem::SYSAREA_LOG;
        use cemu_ref::sysarea::Event;
        let Some(capture) = cemu_ref::sysarea::captures().into_iter().next() else {
            eprintln!("no cemu_ref/*/sysarea.txt; skipped");
            return;
        };
        let Some(title) = cemu_ref::titles().into_iter().next() else {
            eprintln!("no titles in shocora.toml; skipped");
            return;
        };
        let events = cemu_ref::sysarea::read(&capture).unwrap();
        let _lock = crate::cafe::os::rpl::rpl::LOADER_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // the coreinit static variables
        let cemu_vars = events
            .iter()
            .skip_while(|e| **e != Event::Mapped("coreinit".into()))
            .find_map(|e| match e {
                Event::Static { vars, .. } => Some(vars),
                _ => None,
            })
            .unwrap();
        let ours = g_coreinitStaticData.vars();
        assert_eq!(ours.len(), cemu_vars.len());
        for (i, (v, (size, alignment, name))) in ours.iter().zip(cemu_vars).enumerate() {
            assert_eq!((v.size(), v.alignment()), (*size, *alignment), "coreinit static #{i} ({name})");
        }
        // the allocations of a load
        let fresh = SYSAREA_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty();
        SYSAREA_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        let _ = load_title(&title);
        let ours = std::mem::take(&mut *SYSAREA_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let cemu: Vec<(u32, u32, u32)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Alloc { size, alignment, result } => Some((*size, *alignment, *result)),
                _ => None,
            })
            .collect();
        assert!(!ours.is_empty());
        if !fresh {
            // a title was loaded before in this process: `gCoreinitData` is kept, so the sequence
            // is the one of a second load, which the capture does not have
            eprintln!("the system area was used before in this process; compared the layout only");
            return;
        }
        for (i, (o, c)) in ours.iter().zip(&cemu).enumerate() {
            assert_eq!(*o, *c, "allocation #{i}: (size, alignment, address)");
        }
        eprintln!("{} system area allocations match Cemu", ours.len());
    }

}
