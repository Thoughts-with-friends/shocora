//! Port of `src/Cafe/OS/common/OSUtil.h`: calling HLE exports with the PowerPC ABI.
//!
//! `cafeExportRegister(lib, func, logType)` becomes [`cafe_export_register!`], which defines one
//! wrapper function per registration (Cemu instantiates one template per registration too, so
//! two registrations of the same function get two HLE indices in both).
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;
use crate::cafe::hw::mmu::mmu::{MPTR, memory_read_u32, memory_read_u64};

/// A guest pointer argument or result (`MEMPTR<T>` / `T*` in Cemu): the guest address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct MEMPTR(pub MPTR);

/// `cafeExportParamWrapper::getParamWrapper`
pub trait CafeParam: Sized {
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, fprIndex: &mut usize) -> Self;
}

/// The next 32-bit GPR argument; past r10 they are on the stack at r1 + 8.
fn gpr32(hCPU: &PPCInterpreter_t, gprIndex: &mut usize) -> u32 {
    let v = if *gprIndex >= 8 {
        let off = u32::try_from(gprIndex.wrapping_sub(8)).unwrap_or(0).wrapping_mul(4);
        memory_read_u32(hCPU.gpr[1].wrapping_add(8).wrapping_add(off))
    } else {
        hCPU.gpr[3_usize.wrapping_add(*gprIndex)]
    };
    *gprIndex = gprIndex.wrapping_add(1);
    v
}

fn gpr64(hCPU: &PPCInterpreter_t, gprIndex: &mut usize) -> u64 {
    // 64-bit values start on an even register index
    *gprIndex = gprIndex.wrapping_add(1) & !1;
    let v = if *gprIndex >= 8 {
        let off = u32::try_from(gprIndex.wrapping_sub(8)).unwrap_or(0).wrapping_mul(4);
        memory_read_u64(hCPU.gpr[1].wrapping_add(8).wrapping_add(off))
    } else {
        let hi = u64::from(hCPU.gpr[3_usize.wrapping_add(*gprIndex)]);
        let lo = u64::from(hCPU.gpr[4_usize.wrapping_add(*gprIndex)]);
        hi.checked_shl(32).unwrap_or(0) | lo
    };
    *gprIndex = gprIndex.wrapping_add(2);
    v
}

macro_rules! param32 {
    ($($t:ty),*) => {$(
        impl CafeParam for $t {
            #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
            fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, _: &mut usize) -> Self {
                // (T)gpr: truncation / reinterpretation as the C cast
                gpr32(hCPU, gprIndex) as $t
            }
        }
    )*};
}
param32!(u32, i32, u16, i16, u8, i8);

impl CafeParam for bool {
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, _: &mut usize) -> Self {
        // (bool)gpr: any non-zero value
        gpr32(hCPU, gprIndex) != 0
    }
}

impl CafeParam for u64 {
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, _: &mut usize) -> Self {
        gpr64(hCPU, gprIndex)
    }
}

impl CafeParam for i64 {
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, _: &mut usize) -> Self {
        gpr64(hCPU, gprIndex).cast_signed()
    }
}

impl CafeParam for MEMPTR {
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, _: &mut usize) -> Self {
        Self(gpr32(hCPU, gprIndex))
    }
}

impl CafeParam for f64 {
    fn get(hCPU: &PPCInterpreter_t, _: &mut usize, fprIndex: &mut usize) -> Self {
        let v = hCPU.fpr[1_usize.wrapping_add(*fprIndex)].fp0();
        *fprIndex = fprIndex.wrapping_add(1);
        v
    }
}

impl CafeParam for f32 {
    #[allow(clippy::cast_possible_truncation)]
    fn get(hCPU: &PPCInterpreter_t, gprIndex: &mut usize, fprIndex: &mut usize) -> Self {
        // (float)fpr
        f64::get(hCPU, gprIndex, fprIndex) as Self
    }
}

/// `cafeExportParamWrapper::setReturnResult`
pub trait CafeReturn {
    fn set(self, hCPU: &mut PPCInterpreter_t);
}

impl CafeReturn for () {
    fn set(self, _: &mut PPCInterpreter_t) {}
}

macro_rules! ret32 {
    ($($t:ty),*) => {$(
        impl CafeReturn for $t {
            #[allow(clippy::cast_sign_loss, clippy::cast_lossless)]
            fn set(self, hCPU: &mut PPCInterpreter_t) {
                // (uint32)r: sign extension for signed types, as the C cast
                hCPU.gpr[3] = (self as i64) as u32;
            }
        }
    )*};
}
ret32!(i32, i16, i8);

macro_rules! retu32 {
    ($($t:ty),*) => {$(
        impl CafeReturn for $t {
            fn set(self, hCPU: &mut PPCInterpreter_t) {
                hCPU.gpr[3] = u32::from(self);
            }
        }
    )*};
}
retu32!(u32, u16, u8, bool);

impl CafeReturn for MEMPTR {
    fn set(self, hCPU: &mut PPCInterpreter_t) {
        hCPU.gpr[3] = self.0;
    }
}

impl CafeReturn for u64 {
    #[allow(clippy::cast_possible_truncation)]
    fn set(self, hCPU: &mut PPCInterpreter_t) {
        hCPU.gpr[3] = self.checked_shr(32).unwrap_or(0) as u32; // high
        hCPU.gpr[4] = self as u32; // low
    }
}

impl CafeReturn for i64 {
    fn set(self, hCPU: &mut PPCInterpreter_t) {
        self.cast_unsigned().set(hCPU);
    }
}

/// A Rust function callable as an HLE export (`cafeExportBuildArgTuple` + `std::apply`).
pub trait CafeExportFn<Args> {
    fn call(&self, hCPU: &mut PPCInterpreter_t);
}

macro_rules! export_fn {
    ($($a:ident),*) => {
        impl<F, R, $($a: CafeParam),*> CafeExportFn<($($a,)*)> for F
        where
            F: Fn($($a),*) -> R,
            R: CafeReturn,
        {
            #[allow(non_snake_case, unused_variables, unused_mut)]
            fn call(&self, hCPU: &mut PPCInterpreter_t) {
                let mut gprIndex = 0_usize;
                let mut fprIndex = 0_usize;
                $(let $a = $a::get(hCPU, &mut gprIndex, &mut fprIndex);)*
                self($($a),*).set(hCPU);
            }
        }
    };
}
export_fn!();
export_fn!(A1);
export_fn!(A1, A2);
export_fn!(A1, A2, A3);
export_fn!(A1, A2, A3, A4);
export_fn!(A1, A2, A3, A4, A5);
export_fn!(A1, A2, A3, A4, A5, A6);
export_fn!(A1, A2, A3, A4, A5, A6, A7);
export_fn!(A1, A2, A3, A4, A5, A6, A7, A8);
export_fn!(A1, A2, A3, A4, A5, A6, A7, A8, A9);
export_fn!(A1, A2, A3, A4, A5, A6, A7, A8, A9, A10);

/// `cafeExportCallWrapper`: reads the arguments, calls `f`, writes the result and returns to LR.
/// Cemu also logs the call with its arguments when `logType` is enabled; here only the name.
pub fn cafeExportCallWrapper<Args>(
    hCPU: &mut PPCInterpreter_t,
    f: impl CafeExportFn<Args>,
    lib: &str,
    func: &str,
    logType: crate::cemu::logging::cemu_logging::LogType,
) {
    if crate::cemu::logging::cemu_logging::cemu_log_is_logging_enabled(logType) {
        cemu_log!(logType, "{}.{}", lib, func);
    }
    f.call(hCPU);
    // return from func
    hCPU.instruction_pointer = hCPU.spr.LR;
}

/// `cafeExportRegister(lib, func, logType)`
#[macro_export]
macro_rules! cafe_export_register {
    ($lib:expr, $func:path, $logType:expr) => {
        $crate::cafe_export_register!($lib, $func, stringify!($func), $logType)
    };
    ($lib:expr, $func:path, $name:expr, $logType:expr) => {{
        fn wrapper(hCPU: &mut $crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t) {
            $crate::cafe::os::common::os_util::cafeExportCallWrapper(
                hCPU, $func, $lib, $name, $logType,
            );
        }
        // the export name is the last path segment, as `#__func` in Cemu
        let name: &str = $name;
        let name = name.rsplit("::").next().unwrap_or(name).trim();
        $crate::cafe::os::common::os_common::osLib_addFunction($lib, name, wrapper);
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cemu::logging::cemu_logging::LogType;

    fn add3(a: u32, b: i16, c: u64) -> u64 {
        u64::from(a).wrapping_add(c).wrapping_add_signed(i64::from(b))
    }

    fn neg(x: f64) -> i32 {
        #[allow(clippy::cast_possible_truncation)]
        let r = (x as i32).wrapping_neg();
        r
    }

    #[test]
    fn abi_marshalling() {
        let mut cpu = PPCInterpreter_t::default();
        cpu.gpr[3] = 10;
        cpu.gpr[4] = 0xFFFF_FFFE; // (sint16) -2
        // argument index 2 is even: the u64 is r5 (high) : r6 (low)
        cpu.gpr[5] = 0xDEAD;
        cpu.gpr[6] = 1;
        cpu.spr.LR = 0x1234;
        cafeExportCallWrapper(&mut cpu, add3, "t", "add3", LogType::Placeholder);
        // 10 + 0xDEAD_0000_0001 - 2
        assert_eq!((cpu.gpr[3], cpu.gpr[4]), (0xDEAD, 9));
        assert_eq!(cpu.instruction_pointer, 0x1234);
        cpu.fpr[1].set_fp0(5.0);
        cafeExportCallWrapper(&mut cpu, neg, "t", "neg", LogType::Placeholder);
        assert_eq!(cpu.gpr[3], (-5_i32).cast_unsigned());
    }

    fn first_and_u64(_a: u32, b: u64) -> u64 {
        b
    }

    #[test]
    fn u64_after_one_argument_skips_r4() {
        let mut cpu = PPCInterpreter_t::default();
        // index 1 rounds up to 2: r4 is skipped, the value is r5 : r6
        cpu.gpr[4] = 0xFFFF;
        cpu.gpr[5] = 1;
        cpu.gpr[6] = 2;
        cafeExportCallWrapper(&mut cpu, first_and_u64, "t", "f", LogType::Placeholder);
        assert_eq!((cpu.gpr[3], cpu.gpr[4]), (1, 2));
    }

    #[test]
    fn register_names_the_last_segment() {
        let _lock = crate::cafe::os::common::os_common::test_lock();
        cafe_export_register!("os_util_test", self::add3, LogType::Placeholder);
        assert!(
            crate::cafe::os::common::os_common::osLib_getFunctionIndex("os_util_test", "add3") >= 0
        );
    }
}
