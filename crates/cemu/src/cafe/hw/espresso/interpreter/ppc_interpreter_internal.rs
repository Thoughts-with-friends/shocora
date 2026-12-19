//! Port of `src/Cafe/HW/Espresso/Interpreter/PPCInterpreterInternal.h`.
//!
//! The `PPCInterpreter_*` instruction functions it declares live in the files that define
//! them (`ppc_interpreter_fpu`, `ppc_interpreter_ps`, `ppc_interpreter_opc`).
use crate::cafe::hw::espresso::ppc_state::PPCInterpreter_t;

// SPR constants
pub const SPR_XER: u32 = 1;
pub const SPR_LR: u32 = 8;
pub const SPR_CTR: u32 = 9;
pub const SPR_DEC: u32 = 22;
pub const SPR_SRR0: u32 = 26;
pub const SPR_SRR1: u32 = 27;
pub const SPR_HID0: u32 = 1008;
pub const SPR_HID1: u32 = 1009;
pub const SPR_HID2: u32 = 920;
pub const SPR_TBL: u32 = 268;
pub const SPR_TBU: u32 = 269;
pub const SPR_DMAU: u32 = 922;
pub const SPR_DMAL: u32 = 923;

// graphics quantization registers
pub const SPR_GQR0: u32 = 912;
pub const SPR_GQR1: u32 = 913;
pub const SPR_GQR2: u32 = 914;
pub const SPR_GQR3: u32 = 915;
pub const SPR_GQR4: u32 = 916;
pub const SPR_GQR5: u32 = 917;
pub const SPR_GQR6: u32 = 918;
pub const SPR_GQR7: u32 = 919;

// user graphics quantization registers
pub const SPR_UGQR0: u32 = 896;
pub const SPR_UGQR1: u32 = 897;
pub const SPR_UGQR2: u32 = 898;
pub const SPR_UGQR3: u32 = 899;
pub const SPR_UGQR4: u32 = 900;
pub const SPR_UGQR5: u32 = 901;
pub const SPR_UGQR6: u32 = 902;
pub const SPR_UGQR7: u32 = 903;

/// used by the OS to store values
pub const SPR_FPECR: u32 = 1022;

/// processor version, for Wii U this must be 0x7001xxxx - this register is only readable
pub const SPR_PVR: u32 = 287;
/// core index
pub const SPR_UPIR: u32 = 1007;
/// core control
pub const SPR_SCR: u32 = 947;
pub const SPR_SDR1: u32 = 25;

// reversed CR bit indices
pub const CR_BIT_LT: u32 = 0;
pub const CR_BIT_GT: u32 = 1;
pub const CR_BIT_EQ: u32 = 2;
pub const CR_BIT_SO: u32 = 3;

/// carry bit index. To accelerate frequent access, this bit is stored as a separate uint8
pub const XER_BIT_CA: u32 = 29;
/// summary overflow, counterpart to CR SO
pub const XER_BIT_SO: u32 = 31;
pub const XER_BIT_OV: u32 = 30;

// FPSCR
pub const FPSCR_VXSNAN: u32 = 1_u32.wrapping_shl(24);
pub const FPSCR_VXVC: u32 = 1_u32.wrapping_shl(19);

pub const MSR_SF: u32 = 1_u32.wrapping_shl(31);
pub const MSR_UNKNOWN: u32 = 1_u32.wrapping_shl(30);
pub const MSR_UNKNOWN2: u32 = 1_u32.wrapping_shl(27);
pub const MSR_VEC: u32 = 1_u32.wrapping_shl(25);
pub const MSR_POW: u32 = 1_u32.wrapping_shl(18);
pub const MSR_TGPR: u32 = 1_u32.wrapping_shl(15);
pub const MSR_ILE: u32 = 1_u32.wrapping_shl(16);
pub const MSR_EE: u32 = 1_u32.wrapping_shl(15);
pub const MSR_PR: u32 = 1_u32.wrapping_shl(14);
pub const MSR_FP: u32 = 1_u32.wrapping_shl(13);
pub const MSR_ME: u32 = 1_u32.wrapping_shl(12);
pub const MSR_FE0: u32 = 1_u32.wrapping_shl(11);
pub const MSR_SE: u32 = 1_u32.wrapping_shl(10);
pub const MSR_BE: u32 = 1_u32.wrapping_shl(9);
pub const MSR_FE1: u32 = 1_u32.wrapping_shl(8);
pub const MSR_IP: u32 = 1_u32.wrapping_shl(6);
pub const MSR_IR: u32 = 1_u32.wrapping_shl(5);
pub const MSR_DR: u32 = 1_u32.wrapping_shl(4);
pub const MSR_PM: u32 = 1_u32.wrapping_shl(2);
pub const MSR_RI: u32 = 1_u32.wrapping_shl(1);
pub const MSR_LE: u32 = 1;

/// `GET_MSR_BIT`
#[inline]
pub const fn get_msr_bit(h_cpu: &PPCInterpreter_t, bit: u32) -> bool {
    (h_cpu.spr_extended.msr & bit) != 0
}

/// `opHasRC`
#[inline]
pub const fn op_has_rc(opcode: u32) -> bool {
    (opcode & PPC_OPC_RC) != 0
}

// assume fixed values for PSE/LSQE. This optimization is possible because Wii U applications
// run only in user mode (todo - handle this correctly in LLE mode)
pub const PPC_LSQE: u32 = 1;
pub const PPC_PSE: u32 = 1;

pub const PPC_OPC_RC: u32 = 1;
pub const PPC_OPC_OE: u32 = 1_u32.wrapping_shl(10);
pub const PPC_OPC_LK: u32 = 1;
pub const PPC_OPC_AA: u32 = 1_u32.wrapping_shl(1);

/// `(opc >> shift) & 0x1f` as an index
#[inline]
const fn field5(opc: u32, shift: u32) -> usize {
    (opc.wrapping_shr(shift) & 0x1f) as usize
}

/// `PPC_OPC_TEMPL_A`: (rD, rA, rB, rC)
#[inline]
pub const fn ppc_opc_templ_a(opc: u32) -> (usize, usize, usize, usize) {
    (field5(opc, 21), field5(opc, 16), field5(opc, 11), field5(opc, 6))
}

/// `PPC_OPC_TEMPL_B`: (BO, BI, BD)
#[inline]
pub const fn ppc_opc_templ_b(opc: u32) -> (u32, u32, u32) {
    (
        opc.wrapping_shr(21) & 0x1f,
        opc.wrapping_shr(16) & 0x1f,
        (opc & 0xfffc) as u16 as i16 as i32 as u32,
    )
}

/// `PPC_OPC_TEMPL_D_SImm`: (rD, rA, imm)
#[inline]
pub const fn ppc_opc_templ_d_simm(opc: u32) -> (usize, usize, u32) {
    (field5(opc, 21), field5(opc, 16), (opc & 0xffff) as u16 as i16 as i32 as u32)
}

/// `PPC_OPC_TEMPL_D_UImm`: (rD, rA, imm)
#[inline]
pub const fn ppc_opc_templ_d_uimm(opc: u32) -> (usize, usize, u32) {
    (field5(opc, 21), field5(opc, 16), opc & 0xffff)
}

/// `PPC_OPC_TEMPL_D_Shift16`: (rD, rA, imm)
#[inline]
pub const fn ppc_opc_templ_d_shift16(opc: u32) -> (usize, usize, u32) {
    (field5(opc, 21), field5(opc, 16), opc.wrapping_shl(16))
}

/// `PPC_OPC_TEMPL_I`: LI
#[inline]
pub const fn ppc_opc_templ_i(opc: u32) -> u32 {
    let mut li = opc & 0x3fffffc;
    if (li & 0x02000000) != 0 {
        li |= 0xfc000000;
    }
    li
}

/// `PPC_OPC_TEMPL_M`: (rS, rA, SH, MB, ME)
#[inline]
pub const fn ppc_opc_templ_m(opc: u32) -> (usize, usize, u32, u32, u32) {
    (
        field5(opc, 21),
        field5(opc, 16),
        opc.wrapping_shr(11) & 0x1f,
        opc.wrapping_shr(6) & 0x1f,
        opc.wrapping_shr(1) & 0x1f,
    )
}

/// `PPC_OPC_TEMPL_X`: (rS, rA, rB)
#[inline]
pub const fn ppc_opc_templ_x(opc: u32) -> (usize, usize, usize) {
    (field5(opc, 21), field5(opc, 16), field5(opc, 11))
}

/// `PPC_OPC_TEMPL_XFX`: (rS, CRM)
#[inline]
pub const fn ppc_opc_templ_xfx(opc: u32) -> (usize, u32) {
    (field5(opc, 21), opc.wrapping_shr(12) & 0xff)
}

/// `PPC_OPC_TEMPL_XO`: (rS, rA, rB)
#[inline]
pub const fn ppc_opc_templ_xo(opc: u32) -> (usize, usize, usize) {
    ppc_opc_templ_x(opc)
}

/// `PPC_OPC_TEMPL_XL`: (BO, BI, BD)
#[inline]
pub const fn ppc_opc_templ_xl(opc: u32) -> (u32, u32, u32) {
    (opc.wrapping_shr(21) & 0x1f, opc.wrapping_shr(16) & 0x1f, opc.wrapping_shr(11) & 0x1f)
}

/// `PPC_OPC_TEMPL_XFL`: (rB, FM)
#[inline]
pub const fn ppc_opc_templ_xfl(opc: u32) -> (usize, u32) {
    (field5(opc, 11), opc.wrapping_shr(17) & 0xff)
}

/// `PPC_OPC_TEMPL3_XO`: (rD, rA, rB)
#[inline]
pub const fn ppc_opc_templ3_xo(opcode: u32) -> (usize, usize, usize) {
    ppc_opc_templ_x(opcode)
}

/// `PPC_OPC_TEMPL_X_CR`: (crD, crA, crB)
#[inline]
pub const fn ppc_opc_templ_x_cr(opcode: u32) -> (usize, usize, usize) {
    ppc_opc_templ_x(opcode)
}

/// `ppc_update_cr0`
#[inline]
pub fn ppc_update_cr0(h_cpu: &mut PPCInterpreter_t, r: u32) {
    debug_assert!(h_cpu.xer_so <= 1);
    h_cpu.cr[CR_BIT_SO as usize] = h_cpu.xer_so;
    h_cpu.cr[CR_BIT_LT as usize] = u8::from(r != 0) & u8::from((r & 0x80000000) != 0);
    h_cpu.cr[CR_BIT_EQ as usize] = u8::from(r == 0);
    // this works because EQ and LT can never be set at the same time. So the only case where GT
    // becomes 1 is when LT=0 and EQ=0
    h_cpu.cr[CR_BIT_GT as usize] = h_cpu.cr[CR_BIT_EQ as usize] ^ h_cpu.cr[CR_BIT_LT as usize] ^ 1;
}

/// `ppc_getCRBit`
#[inline]
pub fn ppc_get_cr_bit(h_cpu: &PPCInterpreter_t, r: u32) -> u8 {
    h_cpu.cr[r as usize]
}

/// `ppc_MTCRFMaskHasCRFieldSet`: 1000 0000 (0x80) -> cr0, 0000 0001 (0x01) -> cr7
#[inline]
pub const fn ppc_mtcrf_mask_has_cr_field_set(mtcrf_mask: u32, cr_index: u32) -> bool {
    (mtcrf_mask & 1_u32.wrapping_shl(7_u32.wrapping_sub(cr_index))) != 0
}

/// `ppc_MTCRFMaskToCRBitMask`: returns CR mask with CR0.LT in LSB
#[inline]
pub const fn ppc_mtcrf_mask_to_cr_bit_mask(mtcrf_mask: u32) -> u32 {
    let mut cr_mask = 0_u32;
    let mut cr_f = 0_u32;
    while cr_f < 8 {
        if ppc_mtcrf_mask_has_cr_field_set(mtcrf_mask, cr_f) {
            cr_mask |= 0xF_u32.wrapping_shl(cr_f.wrapping_mul(4));
        }
        cr_f = cr_f.wrapping_add(1);
    }
    cr_mask
}

/// `ppc_setCRBit`
#[inline]
pub fn ppc_set_cr_bit(h_cpu: &mut PPCInterpreter_t, r: u32, v: u8) {
    h_cpu.cr[r as usize] = v;
}

/// `ppc_setCR`
#[inline]
pub fn ppc_set_cr(h_cpu: &mut PPCInterpreter_t, cr: u32) {
    let mut temp_cr = cr;
    for i in (0..32_u32).rev() {
        ppc_set_cr_bit(h_cpu, i, (temp_cr & 1) as u8);
        temp_cr = temp_cr.wrapping_shr(1);
    }
}

/// `ppc_getCR`
#[inline]
pub fn ppc_get_cr(h_cpu: &PPCInterpreter_t) -> u32 {
    let mut cr = 0_u32;
    for i in 0..32_u32 {
        cr = cr.wrapping_shl(1);
        if ppc_get_cr_bit(h_cpu, i) != 0 {
            cr |= 1;
        }
    }
    cr
}

// FPU helper

/// `IS_NAN`
#[inline]
pub const fn is_nan(x: u64) -> bool {
    ((x & 0x000fffffffffffff) != 0) && ((x & 0x7ff0000000000000) == 0x7ff0000000000000)
}

/// `IS_QNAN`
#[inline]
pub const fn is_qnan(x: u64) -> bool {
    ((x & 0x000fffffffffffff) != 0) && ((x & 0x7ff8000000000000) == 0x7ff8000000000000)
}

/// `IS_SNAN`
#[inline]
pub const fn is_snan(x: u64) -> bool {
    ((x & 0x000fffffffffffff) != 0) && ((x & 0x7ff8000000000000) == 0x7ff0000000000000)
}

pub const FPSCR_VE: u32 = 1_u32.wrapping_shl(7);

/// `roundTo25BitAccuracy`
#[inline]
pub fn round_to_25bit_accuracy(d: f64) -> f64 {
    let v = d.to_bits();
    let v = (v & 0xFFFFFFFFF8000000).wrapping_add(v & 0x8000000);
    f64::from_bits(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cr_round_trip_and_cr0() {
        let mut cpu = PPCInterpreter_t::default();
        ppc_set_cr(&mut cpu, 0x8421_0F0F);
        assert_eq!(ppc_get_cr(&cpu), 0x8421_0F0F);
        assert_eq!(cpu.cr[0], 1);
        ppc_update_cr0(&mut cpu, 0xFFFF_FFFF);
        assert_eq!(&cpu.cr[0..4], &[1, 0, 0, 0]);
        ppc_update_cr0(&mut cpu, 0);
        assert_eq!(&cpu.cr[0..4], &[0, 0, 1, 0]);
        ppc_update_cr0(&mut cpu, 5);
        assert_eq!(&cpu.cr[0..4], &[0, 1, 0, 0]);
    }

    #[test]
    fn templates_sign_extend() {
        // addi r3, r1, -8
        let (rd, ra, imm) = ppc_opc_templ_d_simm(0x3861_FFF8);
        assert_eq!((rd, ra, imm), (3, 1, 0xFFFF_FFF8));
        assert_eq!(ppc_opc_templ_i(0x4BFF_FFFC), 0xFFFF_FFFC);
        assert_eq!(ppc_mtcrf_mask_to_cr_bit_mask(0x80), 0xF);
        assert_eq!(ppc_mtcrf_mask_to_cr_bit_mask(0x01), 0xF000_0000);
    }
}
