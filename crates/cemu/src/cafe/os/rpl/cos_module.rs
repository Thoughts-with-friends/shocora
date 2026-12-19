//! Port of `src/Cafe/OS/RPL/COSModule.h` / `COSModule.cpp`: the HLE Cafe OS libraries.

/// `COSModule`: base of HLE RPL implementations
pub trait COSModule: Sync {
    fn GetName(&self) -> &'static str;
    fn GetDependencies(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// RPL mapped into process
    fn RPLMapped(&self) {}
    /// RPL unmapped
    fn RPLUnmapped(&self) {}
    /// `rpl_entry(moduleHandle, coreinit::RplEntryReason)`
    fn rpl_entry(&self, _moduleHandle: u32, _reason: u32) {}
}

/// `GetCOSModules`. Cemu lists coreinit, zlib125, gx2, dmae, padscore, vpad, snd_core, ...
/// (COSModule.cpp); each is added here when its library is ported.
pub fn GetCOSModules() -> Vec<&'static dyn COSModule> {
    vec![crate::cafe::os::libs::coreinit::coreinit::GetModule()]
}
