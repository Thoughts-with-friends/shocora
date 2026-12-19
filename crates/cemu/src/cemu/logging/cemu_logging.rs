//! Port of `src/Cemu/Logging/CemuLogging.h`.
//!
//! Cemu writes `log.txt` itself; the port hands every line to the `log` crate instead, and
//! only when the `log` feature is on. [`cemu_log!`] is the only way the port logs.
use std::sync::atomic::{AtomicU64, Ordering};

/// `enum class LogType`. IDs must be in range 0..=63.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
pub enum LogType {
    Force = 63,
    Placeholder = 62,
    APIErrors = 61,

    CoreinitFile = 0,
    GX2 = 1,
    UnsupportedAPI = 2,
    SoundAPI = 4,
    InputAPI = 5,
    Socket = 6,
    Save = 7,
    H264 = 9,
    OpenGLLogging = 10,
    TextureCache = 11,
    VulkanValidation = 12,
    Patches = 14,
    CoreinitMem = 8,
    CoreinitMP = 15,
    CoreinitThread = 16,
    CoreinitLogging = 17,
    CoreinitMemoryMapping = 18,
    CoreinitAlarm = 22,
    CoreinitThreadSync = 3,

    PPC_IPC = 19,
    NN_AOC = 20,
    NN_PDM = 21,
    NN_OLV = 23,
    NN_NFP = 13,
    NN_FP = 24,
    NN_BOSS = 25,
    NN_SL = 26,

    TextureReadback = 29,
    ProcUi = 39,
    nlibcurl = 41,
    SWKBD = 45,

    PRUDP = 40,

    NFC = 43,
    NTAG = 44,
    Recompiler = 60,
}

/// `s_loggingFlagMask`
pub static S_LOGGING_FLAG_MASK: AtomicU64 = AtomicU64::new(1_u64.wrapping_shl(63));

/// `cemuLog_getFlag`
#[inline]
pub const fn cemu_log_get_flag(log_type: LogType) -> u64 {
    1_u64.wrapping_shl(log_type as u32)
}

/// `cemuLog_setActiveLoggingFlags`
pub fn cemu_log_set_active_logging_flags(flag_mask: u64) {
    S_LOGGING_FLAG_MASK.store(flag_mask | cemu_log_get_flag(LogType::Force), Ordering::Relaxed);
}

/// `cemuLog_isLoggingEnabled`
#[inline]
pub fn cemu_log_is_logging_enabled(log_type: LogType) -> bool {
    (S_LOGGING_FLAG_MASK.load(Ordering::Relaxed) & cemu_log_get_flag(log_type)) != 0
}

/// Writes one line when `log_type` is enabled. Use [`cemu_log!`] instead of calling this.
#[doc(hidden)]
pub fn cemu_log_write(log_type: LogType, args: std::fmt::Arguments<'_>) -> bool {
    if !cemu_log_is_logging_enabled(log_type) {
        return false;
    }
    #[cfg(feature = "log")]
    log::info!(target: "cemu", "{args}");
    #[cfg(not(feature = "log"))]
    let _ = args;
    true
}

/// `cemuLog_log(LogType, fmt, ...)`. Compiles to nothing without the `log` feature.
#[macro_export]
macro_rules! cemu_log {
    ($log_type:expr, $($arg:tt)*) => {{
        #[cfg(feature = "log")]
        {
            $crate::cemu::logging::cemu_logging::cemu_log_write($log_type, format_args!($($arg)*))
        }
        #[cfg(not(feature = "log"))]
        {
            let _ = $log_type;
            false
        }
    }};
}

/// `cemuLog_logDebug`: only in debug builds, like Cemu's `CEMU_DEBUG_ASSERT`.
#[macro_export]
macro_rules! cemu_log_debug {
    ($log_type:expr, $($arg:tt)*) => {{
        if cfg!(debug_assertions) {
            $crate::cemu_log!($log_type, $($arg)*);
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_is_always_enabled() {
        cemu_log_set_active_logging_flags(0);
        assert!(cemu_log_is_logging_enabled(LogType::Force));
        assert!(!cemu_log_is_logging_enabled(LogType::GX2));
        assert_eq!(cemu_log_get_flag(LogType::GX2), 2);
    }
}
