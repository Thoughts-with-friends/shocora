//! Port of `src/Cafe/OS/libs/vpad/vpad.h` (so far: the guest structures).
use crate::common::betype::{float32be, sint8be, uint16be, uint32be};

pub const VPAD_MAX_CONTROLLERS: usize = 2;

/// `BtnRepeat`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BtnRepeat {
    pub delay: i32,
    pub pulse: i32,
}

// VPADTouchValidity
pub const kTpValid: u16 = 0;
/// only x invalid
pub const kTpInvalidX: u16 = 1;
/// only y invalid
pub const kTpInvalidY: u16 = 2;
pub const kTpInvalid: u16 = kTpInvalidX | kTpInvalidY;
// VPADTouchState
pub const kTpTouchOff: u16 = 0;
pub const kTpTouchOn: u16 = 1;

/// `beVec2D_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct beVec2D_t {
    pub x: float32be,
    pub y: float32be,
}

impl beVec2D_t {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x: x.into(), y: y.into() }
    }
}

/// `beVec3D_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct beVec3D_t {
    pub x: float32be,
    pub y: float32be,
    pub z: float32be,
}

impl beVec3D_t {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x: x.into(), y: y.into(), z: z.into() }
    }
}

/// `VPADDir`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct VPADDir {
    pub x: beVec3D_t,
    pub y: beVec3D_t,
    pub z: beVec3D_t,
}
const _: () = assert!(size_of::<VPADDir>() == 0x24);

/// `VPADTPData_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct VPADTPData_t {
    pub x: uint16be,
    pub y: uint16be,
    pub touch: uint16be,
    pub validity: uint16be,
}
const _: () = assert!(size_of::<VPADTPData_t>() == 8);

/// `VPADStatus_t`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct VPADStatus_t {
    pub hold: uint32be,
    pub trig: uint32be,
    pub release: uint32be,
    pub leftStick: beVec2D_t,
    pub rightStick: beVec2D_t,
    pub acc: beVec3D_t,
    pub accMagnitude: float32be,
    pub accAcceleration: float32be,
    pub accXY: beVec2D_t,
    pub gyroChange: beVec3D_t,
    pub gyroOrientation: beVec3D_t,
    pub vpadErr: sint8be,
    pub padding1: [u8; 1],
    pub tpData: VPADTPData_t,
    pub tpProcessed1: VPADTPData_t,
    pub tpProcessed2: VPADTPData_t,
    pub padding2: [u8; 2],
    pub dir: VPADDir,
    pub headphoneStatus: u8,
    pub padding3: [u8; 3],
    pub magnet: beVec3D_t,
    pub slideVolume: u8,
    pub batteryLevel: u8,
    pub micStatus: u8,
    pub slideVolume2: u8,
    pub padding4: [u8; 8],
}
const _: () = assert!(size_of::<VPADStatus_t>() == 0xAC);
const _: () = assert!(std::mem::offset_of!(VPADStatus_t, vpadErr) == 0x50);
const _: () = assert!(std::mem::offset_of!(VPADStatus_t, tpData) == 0x52);
const _: () = assert!(std::mem::offset_of!(VPADStatus_t, dir) == 0x6C);
const _: () = assert!(std::mem::offset_of!(VPADStatus_t, magnet) == 0x94);
