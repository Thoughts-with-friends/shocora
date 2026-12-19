//! Port of `src/input/emulated/VPADController.h` / `VPADController.cpp`.
use super::emulated_controller::{EmulatedController, Type};
use crate::cafe::os::libs::vpad::vpad::{
    BtnRepeat, VPADStatus_t, beVec2D_t, beVec3D_t, kTpInvalid, kTpTouchOff, kTpTouchOn, kTpValid,
};
use crate::input::api::controller::{Buttons2::*, ControllerPtr};
use crate::input::api::input_api;
use crate::input::input_manager;
use glam::{IVec2, Vec2};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// `VPADController::ButtonId`
pub mod ButtonId {
    pub const kButtonId_None: u64 = 0;
    pub const kButtonId_A: u64 = 1;
    pub const kButtonId_B: u64 = 2;
    pub const kButtonId_X: u64 = 3;
    pub const kButtonId_Y: u64 = 4;
    pub const kButtonId_L: u64 = 5;
    pub const kButtonId_R: u64 = 6;
    pub const kButtonId_ZL: u64 = 7;
    pub const kButtonId_ZR: u64 = 8;
    pub const kButtonId_Plus: u64 = 9;
    pub const kButtonId_Minus: u64 = 10;
    pub const kButtonId_Up: u64 = 11;
    pub const kButtonId_Down: u64 = 12;
    pub const kButtonId_Left: u64 = 13;
    pub const kButtonId_Right: u64 = 14;
    pub const kButtonId_StickL: u64 = 15;
    pub const kButtonId_StickR: u64 = 16;
    pub const kButtonId_StickL_Up: u64 = 17;
    pub const kButtonId_StickL_Down: u64 = 18;
    pub const kButtonId_StickL_Left: u64 = 19;
    pub const kButtonId_StickL_Right: u64 = 20;
    pub const kButtonId_StickR_Up: u64 = 21;
    pub const kButtonId_StickR_Down: u64 = 22;
    pub const kButtonId_StickR_Left: u64 = 23;
    pub const kButtonId_StickR_Right: u64 = 24;
    pub const kButtonId_Mic: u64 = 25;
    pub const kButtonId_Screen: u64 = 26;
    pub const kButtonId_Home: u64 = 27;
    pub const kButtonId_Max: u64 = 28;
}
use ButtonId::*;

// ControllerVPADMapping2
pub const VPAD_A: u32 = 0x8000;
pub const VPAD_B: u32 = 0x4000;
pub const VPAD_X: u32 = 0x2000;
pub const VPAD_Y: u32 = 0x1000;
pub const VPAD_L: u32 = 0x0020;
pub const VPAD_R: u32 = 0x0010;
pub const VPAD_ZL: u32 = 0x0080;
pub const VPAD_ZR: u32 = 0x0040;
pub const VPAD_PLUS: u32 = 0x0008;
pub const VPAD_MINUS: u32 = 0x0004;
pub const VPAD_HOME: u32 = 0x0002;
pub const VPAD_UP: u32 = 0x0200;
pub const VPAD_DOWN: u32 = 0x0100;
pub const VPAD_LEFT: u32 = 0x0800;
pub const VPAD_RIGHT: u32 = 0x0400;
pub const VPAD_STICK_R: u32 = 0x0002_0000;
pub const VPAD_STICK_L: u32 = 0x0004_0000;
pub const VPAD_STICK_L_UP: u32 = 0x1000_0000;
pub const VPAD_STICK_L_DOWN: u32 = 0x0800_0000;
pub const VPAD_STICK_L_LEFT: u32 = 0x4000_0000;
pub const VPAD_STICK_L_RIGHT: u32 = 0x2000_0000;
pub const VPAD_STICK_R_UP: u32 = 0x0100_0000;
pub const VPAD_STICK_R_DOWN: u32 = 0x0080_0000;
pub const VPAD_STICK_R_LEFT: u32 = 0x0400_0000;
pub const VPAD_STICK_R_RIGHT: u32 = 0x0200_0000;
/// special flag
pub const VPAD_REPEAT: u32 = 0x8000_0000;

/// `VPADController`
pub struct VPADController {
    pub base: EmulatedController,
    m_mic_active: bool,
    m_screen_active: bool,
    m_screen_active_toggle: bool,
    m_last_holdvalue: u32,
    /// Cemu's default `time_point{}` is the clock epoch, i.e. long ago: `None` here
    m_last_hold_change: Option<Instant>,
    m_last_pulse: Option<Instant>,
    m_last_rumble_check: Option<Instant>,
    m_rumble_queue: VecDeque<Vec<bool>>,
    m_parser: u8,
    m_last_touch_position: IVec2,
}

fn has_flag(v: u32, f: u32) -> bool {
    v & f == f
}

fn later(t: Option<Instant>, ms: i32) -> Option<Instant> {
    let d = Duration::from_millis(u64::try_from(ms).unwrap_or(0));
    t.and_then(|t| t.checked_add(d))
}

impl VPADController {
    pub fn new(player_index: usize) -> Self {
        Self {
            base: EmulatedController::new(player_index),
            m_mic_active: false,
            m_screen_active: false,
            m_screen_active_toggle: false,
            m_last_holdvalue: 0,
            m_last_hold_change: None,
            m_last_pulse: None,
            m_last_rumble_check: None,
            m_rumble_queue: VecDeque::new(),
            m_parser: 0,
            m_last_touch_position: IVec2::ZERO,
        }
    }

    pub const fn r#type(&self) -> Type {
        Type::VPAD
    }

    pub fn is_mic_active(&self) -> bool {
        self.m_mic_active
    }
    pub fn is_screen_active(&self) -> bool {
        self.m_screen_active
    }
    pub fn is_screen_active_toggle(&self) -> bool {
        self.m_screen_active_toggle
    }
    pub fn set_screen_toggle(&mut self, toggle: bool) {
        self.m_screen_active_toggle = toggle;
    }

    pub const fn get_highest_mapping_id(&self) -> u64 {
        kButtonId_Max
    }
    pub const fn is_axis_mapping(&self, mapping: u64) -> bool {
        mapping >= kButtonId_StickL_Up && mapping <= kButtonId_StickR_Right
    }
    pub fn is_home_down(&self) -> bool {
        self.base.is_mapping_down(kButtonId_Home)
    }

    /// `VPADController::VPADRead`
    pub fn VPADRead(&mut self, status: &mut VPADStatus_t, repeat: &BtnRepeat) {
        self.base.controllers_update_states();
        self.m_mic_active = false;
        self.m_screen_active = false;
        let mut hold = status.hold.value();
        for i in kButtonId_A..kButtonId_Max {
            // axis will be aplied later
            if self.is_axis_mapping(i) {
                continue;
            }
            if self.base.is_mapping_down(i) {
                let value = Self::get_emulated_button_flag(i);
                if value == 0 {
                    // special buttons
                    if i == kButtonId_Mic {
                        self.m_mic_active = true;
                    } else if i == kButtonId_Screen {
                        self.m_screen_active = true;
                    }
                    continue;
                }
                hold |= value;
            }
        }
        self.base.m_homebutton_down |= self.is_home_down();

        let axis = self.get_axis();
        status.leftStick = beVec2D_t::new(axis.x, axis.y);
        const kAxisThreshold: f32 = 0.5;
        const kHoldAxisThreshold: f32 = 0.1;
        let last_hold = self.m_last_holdvalue;
        let stick = |hold: &mut u32, v: Vec2, left: u32, right: u32, down: u32, up: u32| {
            if v.x <= -kAxisThreshold || (has_flag(last_hold, left) && v.x <= -kHoldAxisThreshold) {
                *hold |= left;
            } else if v.x >= kAxisThreshold
                || (has_flag(last_hold, right) && v.x >= kHoldAxisThreshold)
            {
                *hold |= right;
            }
            if v.y <= -kAxisThreshold || (has_flag(last_hold, down) && v.y <= -kHoldAxisThreshold) {
                *hold |= down;
            } else if v.y >= kAxisThreshold
                || (has_flag(last_hold, up) && v.y >= kHoldAxisThreshold)
            {
                *hold |= up;
            }
        };
        stick(
            &mut hold,
            axis,
            VPAD_STICK_L_LEFT,
            VPAD_STICK_L_RIGHT,
            VPAD_STICK_L_DOWN,
            VPAD_STICK_L_UP,
        );
        let rotation = self.get_rotation();
        status.rightStick = beVec2D_t::new(rotation.x, rotation.y);
        stick(
            &mut hold,
            rotation,
            VPAD_STICK_R_LEFT,
            VPAD_STICK_R_RIGHT,
            VPAD_STICK_R_DOWN,
            VPAD_STICK_R_UP,
        );

        // button repeat
        let now = Instant::now();
        let currentHold = hold;
        if currentHold != self.m_last_holdvalue {
            self.m_last_hold_change = Some(now);
            self.m_last_pulse = Some(now);
        }
        if repeat.pulse > 0
            && currentHold != 0
            && later(self.m_last_hold_change, repeat.delay).is_none_or(|t| t <= now)
            && later(self.m_last_pulse, repeat.pulse).is_none_or(|t| t < now)
        {
            self.m_last_pulse = Some(now);
            hold |= VPAD_REPEAT;
        }
        status.hold.set(hold);

        // general
        status.release.set(self.m_last_holdvalue & !currentHold);
        status.trig.set(!self.m_last_holdvalue & currentHold);
        self.m_last_holdvalue = currentHold;

        // touch
        self.update_touch(status);

        // motion
        status.dir.x = beVec3D_t::new(1.0, 0.0, 0.0);
        status.dir.y = beVec3D_t::new(0.0, 1.0, 0.0);
        status.dir.z = beVec3D_t::new(0.0, 0.0, 1.0);
        status.accXY = beVec2D_t::new(1.0, 0.0);
        self.update_motion(status);
    }

    /// `VPADController::update`. `CafeSystem::IsTitleRunning()` is passed in.
    pub fn update(&mut self, title_running: bool) {
        self.base.update();
        if !title_running {
            return;
        }
        let Some(it) = self.m_rumble_queue.front() else {
            self.m_parser = 0;
            self.base.stop_rumble();
            return;
        };
        let tick = Instant::now();
        if self.m_last_rumble_check.is_some_and(|t| tick.duration_since(t).as_millis() < 1000 / 60)
        {
            return;
        }
        self.m_last_rumble_check = Some(tick);
        let on = it.get(usize::from(self.m_parser)).copied().unwrap_or(false);
        let len = it.len();
        if on {
            self.base.start_rumble();
        } else {
            self.base.stop_rumble();
        }
        self.m_parser = self.m_parser.wrapping_add(1);
        if usize::from(self.m_parser) >= len {
            self.m_rumble_queue.pop_front();
            self.m_parser = 0;
        }
    }

    /// `VPADController::update_touch`
    fn update_touch(&mut self, status: &mut VPADStatus_t) {
        status.tpData.touch.set(kTpTouchOff);
        status.tpData.validity.set(kTpInvalid);
        // keep x,y from previous update; NGDK games rely on x/y remaining intact after release
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let to16 = |v: i32| v as u16;
        status.tpData.x.set(to16(self.m_last_touch_position.x));
        status.tpData.y.set(to16(self.m_last_touch_position.y));
        // (uint16)float: truncation toward zero, as the C++ cast
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let f16 = |v: f32| v as u16;
        if self.base.has_position() {
            let mouse = self.base.get_position();
            status.tpData.touch.set(kTpTouchOn);
            status.tpData.validity.set(kTpValid);
            status.tpData.x.set(f16(mouse.x * 3883.0 + 92.0));
            status.tpData.y.set(f16(4095.0 - mouse.y * 3694.0 - 254.0));
            self.m_last_touch_position =
                IVec2::new(i32::from(status.tpData.x.value()), i32::from(status.tpData.y.value()));
        } else {
            let mouse = {
                let im = input_manager::instance();
                im.get_left_down_mouse_info()
                    .map(|m| (m, im.m_screen_image_area[usize::from(m.pad_view)]))
            };
            if let Some((left_mouse, (image_pos, image_size))) = mouse {
                let size = image_size.as_vec2();
                let mut rel = left_mouse.position - image_pos.as_vec2();
                rel = Vec2::new(rel.x.min(size.x), rel.y.min(size.y));
                rel = Vec2::new(rel.x.max(0.0), rel.y.max(0.0));
                rel /= size;
                status.tpData.touch.set(kTpTouchOn);
                status.tpData.validity.set(kTpValid);
                status.tpData.x.set(f16((rel.x * 3883.0) + 92.0));
                status.tpData.y.set(f16(4095.0 - (rel.y * 3694.0) - 254.0));
                self.m_last_touch_position = IVec2::new(
                    i32::from(status.tpData.x.value()),
                    i32::from(status.tpData.y.value()),
                );
            }
        }
        status.tpProcessed1 = status.tpData;
        status.tpProcessed2 = status.tpData;
    }

    /// `VPADController::update_motion`. Not ported yet: the motion sample path (no ported API
    /// controller has motion) and the right-mouse gyro emulation.
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
    const fn update_motion(&mut self, _status: &mut VPADStatus_t) {}

    /// `VPADController::get_button_name`
    pub fn get_button_name(id: u64) -> &'static str {
        match id {
            kButtonId_A => "A",
            kButtonId_B => "B",
            kButtonId_X => "X",
            kButtonId_Y => "Y",
            kButtonId_L => "L",
            kButtonId_R => "R",
            kButtonId_ZL => "ZL",
            kButtonId_ZR => "ZR",
            kButtonId_Plus => "+",
            kButtonId_Minus => "-",
            kButtonId_Up | kButtonId_StickL_Up | kButtonId_StickR_Up => "up",
            kButtonId_Down | kButtonId_StickL_Down | kButtonId_StickR_Down => "down",
            kButtonId_Left | kButtonId_StickL_Left | kButtonId_StickR_Left => "left",
            kButtonId_Right | kButtonId_StickL_Right | kButtonId_StickR_Right => "right",
            kButtonId_StickL | kButtonId_StickR => "click",
            kButtonId_Home => "home",
            _ => "",
        }
    }

    /// `VPADController::clear_rumble`
    pub fn clear_rumble(&mut self) {
        self.m_rumble_queue.clear();
        self.m_parser = 0;
    }

    /// `VPADController::push_rumble`
    pub fn push_rumble(&mut self, pattern: Option<&[u8]>, length: u8) -> bool {
        let Some(pattern) = pattern.filter(|_| length != 0) else {
            self.clear_rumble();
            return true;
        };
        if self.m_rumble_queue.len() >= 5 {
            cemu_log!(
                crate::cemu::logging::cemu_logging::LogType::Force,
                "VPADControlMotor(): Pattern too long"
            );
            return false;
        }
        // len = max 15 bytes of data = 120 bits = 1 seconds; we will use 60 hz for 1 second
        let mut bitset = Vec::new();
        let mut byte = 0_usize;
        let mut len = i32::from(length);
        while len > 0 {
            let p = pattern.get(byte).copied().unwrap_or(0);
            let mut j = 0_i32;
            while j < 8 && j < len {
                let mask = 3_u32.checked_shl(j.unsigned_abs()).unwrap_or(0);
                bitset.push(u32::from(p) & mask != 0);
                j = j.wrapping_add(2);
            }
            byte = byte.wrapping_add(1);
            len = len.wrapping_sub(8);
        }
        self.m_rumble_queue.push_back(bitset);
        self.m_last_rumble_check = None;
        true
    }

    /// `VPADController::get_emulated_button_flag`
    pub const fn get_emulated_button_flag(id: u64) -> u32 {
        match id {
            kButtonId_A => VPAD_A,
            kButtonId_B => VPAD_B,
            kButtonId_X => VPAD_X,
            kButtonId_Y => VPAD_Y,
            kButtonId_L => VPAD_L,
            kButtonId_R => VPAD_R,
            kButtonId_ZL => VPAD_ZL,
            kButtonId_ZR => VPAD_ZR,
            kButtonId_Plus => VPAD_PLUS,
            kButtonId_Minus => VPAD_MINUS,
            kButtonId_Up => VPAD_UP,
            kButtonId_Down => VPAD_DOWN,
            kButtonId_Left => VPAD_LEFT,
            kButtonId_Right => VPAD_RIGHT,
            kButtonId_StickL => VPAD_STICK_L,
            kButtonId_StickR => VPAD_STICK_R,
            kButtonId_StickL_Up => VPAD_STICK_L_UP,
            kButtonId_StickL_Down => VPAD_STICK_L_DOWN,
            kButtonId_StickL_Left => VPAD_STICK_L_LEFT,
            kButtonId_StickL_Right => VPAD_STICK_L_RIGHT,
            kButtonId_StickR_Up => VPAD_STICK_R_UP,
            kButtonId_StickR_Down => VPAD_STICK_R_DOWN,
            kButtonId_StickR_Left => VPAD_STICK_R_LEFT,
            kButtonId_StickR_Right => VPAD_STICK_R_RIGHT,
            _ => 0,
        }
    }

    fn stick(&self, left: u64, right: u64, up: u64, down: u64) -> Vec2 {
        let left = self.base.get_axis_value(left);
        let right = self.base.get_axis_value(right);
        let up = self.base.get_axis_value(up);
        let down = self.base.get_axis_value(down);
        let result =
            Vec2::new(if left > right { -left } else { right }, if up > down { up } else { -down });
        if result.length() > 1.0 { result.normalize() } else { result }
    }

    pub fn get_axis(&self) -> Vec2 {
        self.stick(
            kButtonId_StickL_Left,
            kButtonId_StickL_Right,
            kButtonId_StickL_Up,
            kButtonId_StickL_Down,
        )
    }

    pub fn get_rotation(&self) -> Vec2 {
        self.stick(
            kButtonId_StickR_Left,
            kButtonId_StickR_Right,
            kButtonId_StickR_Up,
            kButtonId_StickR_Down,
        )
    }

    pub fn get_trigger(&self) -> Vec2 {
        Vec2::new(self.base.get_axis_value(kButtonId_ZL), self.base.get_axis_value(kButtonId_ZR))
    }

    /// `VPADController::set_default_mapping`. SDL controllers are not ported (no SDL provider).
    pub fn set_default_mapping(&mut self, controller: &ControllerPtr) -> bool {
        let api = controller.lock().unwrap_or_else(std::sync::PoisonError::into_inner).api();
        let mapping: &[(u64, u64)] = match api {
            input_api::Type::XInput => &[
                (kButtonId_A, kButton(13)),
                (kButtonId_B, kButton(12)),
                (kButtonId_X, kButton(15)),
                (kButtonId_Y, kButton(14)),
                (kButtonId_L, kButton(8)),
                (kButtonId_R, kButton(9)),
                (kButtonId_ZL, kTriggerXP),
                (kButtonId_ZR, kTriggerYP),
                (kButtonId_Plus, kButton(4)),
                (kButtonId_Minus, kButton(5)),
                (kButtonId_Up, kButton(0)),
                (kButtonId_Down, kButton(1)),
                (kButtonId_Left, kButton(2)),
                (kButtonId_Right, kButton(3)),
                (kButtonId_StickL, kButton(6)),
                (kButtonId_StickR, kButton(7)),
                (kButtonId_StickL_Up, kAxisYP),
                (kButtonId_StickL_Down, kAxisYN),
                (kButtonId_StickL_Left, kAxisXN),
                (kButtonId_StickL_Right, kAxisXP),
                (kButtonId_StickR_Up, kRotationYP),
                (kButtonId_StickR_Down, kRotationYN),
                (kButtonId_StickR_Left, kRotationXN),
                (kButtonId_StickR_Right, kRotationXP),
            ],
            _ => &[],
        };
        let mut mapping_updated = false;
        for &(m, b) in mapping {
            if !self.base.m_mappings.contains_key(&m) {
                self.base.set_mapping(m, controller, b);
                mapping_updated = true;
            }
        }
        mapping_updated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::api::controller::{ControllerBase, ControllerBaseData};
    use crate::input::api::controller_state::ControllerState;
    use std::sync::{Arc, Mutex};

    /// An XInput-like pad whose raw state the test sets.
    struct Fake(ControllerBaseData, ControllerState);
    impl ControllerBase for Fake {
        fn data(&self) -> &ControllerBaseData {
            &self.0
        }
        fn data_mut(&mut self) -> &mut ControllerBaseData {
            &mut self.0
        }
        fn api(&self) -> input_api::Type {
            input_api::Type::XInput
        }
        fn is_connected(&mut self) -> bool {
            true
        }
        fn raw_state(&mut self) -> ControllerState {
            self.1.clone()
        }
    }

    #[test]
    fn xinput_a_and_stick_reach_the_status() {
        let fake = Arc::new(Mutex::new(Fake(
            ControllerBaseData::new("0", "Fake"),
            ControllerState::default(),
        )));
        let ptr: ControllerPtr = Arc::<Mutex<Fake>>::clone(&fake);
        let mut vpad = VPADController::new(0);
        vpad.base.add_controller(Arc::clone(&ptr));
        assert!(vpad.set_default_mapping(&ptr));
        vpad.base.calibrate();
        {
            let mut f = fake.lock().unwrap();
            // XINPUT_GAMEPAD_B (bit 13) is the right face button, the GamePad A
            f.1.buttons.SetButtonState(13, true);
            f.1.axis = Vec2::new(1.0, 0.0);
        }
        let mut status = VPADStatus_t::default();
        vpad.VPADRead(&mut status, &BtnRepeat::default());
        let hold = status.hold.value();
        assert_eq!(hold & VPAD_A, VPAD_A);
        assert_eq!(hold & VPAD_STICK_L_RIGHT, VPAD_STICK_L_RIGHT);
        assert_eq!(status.trig.value(), hold);
        assert!(status.leftStick.x.value() > 0.99);
        assert_eq!(status.tpData.validity.value(), kTpInvalid);
        // release on the next read
        fake.lock().unwrap().1 = ControllerState::default();
        let mut status2 = VPADStatus_t::default();
        vpad.VPADRead(&mut status2, &BtnRepeat::default());
        assert_eq!(status2.hold.value(), 0);
        assert_eq!(status2.release.value(), hold);
    }

    #[test]
    fn rumble_pattern_bits() {
        let mut vpad = VPADController::new(0);
        assert!(vpad.push_rumble(Some(&[0b1100_0011]), 8));
        assert_eq!(vpad.m_rumble_queue.front().unwrap(), &vec![true, false, false, true]);
    }
}
