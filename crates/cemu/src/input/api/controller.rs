//! Port of `src/input/api/Controller.h` / `Controller.cpp`.
use super::controller_state::{ControllerButtonState, ControllerState};
use super::input_api;
use glam::Vec2;
use std::sync::{Arc, Mutex, PoisonError};

/// `Buttons2`: general buttons are 0..=31, then these.
pub mod Buttons2 {
    pub const kButton0: u64 = 0;
    // Trigger
    pub const kButtonZL: u64 = 32;
    pub const kButtonZR: u64 = 33;
    // DPAD
    pub const kButtonUp: u64 = 34;
    pub const kButtonDown: u64 = 35;
    pub const kButtonLeft: u64 = 36;
    pub const kButtonRight: u64 = 37;
    // positive values
    pub const kAxisXP: u64 = 38;
    pub const kAxisYP: u64 = 39;
    pub const kRotationXP: u64 = 40;
    pub const kRotationYP: u64 = 41;
    pub const kTriggerXP: u64 = 42;
    pub const kTriggerYP: u64 = 43;
    // negative values
    pub const kAxisXN: u64 = 44;
    pub const kAxisYN: u64 = 45;
    pub const kRotationXN: u64 = 46;
    pub const kRotationYN: u64 = 47;
    pub const kTriggerXN: u64 = 48;
    pub const kTriggerYN: u64 = 49;
    pub const kButtonMAX: u64 = 50;
    pub const kButtonNoneAxisMAX: u64 = kButtonRight;
    pub const kButtonAxisStart: u64 = kAxisXP;

    /// `kButtonN`
    pub const fn kButton(n: u64) -> u64 {
        n
    }
}
use Buttons2::*;

/// `ControllerBase::AxisSetting`
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxisSetting {
    pub deadzone: f32,
    pub range: f32,
}

impl Default for AxisSetting {
    fn default() -> Self {
        Self { deadzone: 0.25, range: 1.0 }
    }
}

/// `ControllerBase::Settings`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settings {
    pub axis: AxisSetting,
    pub rotation: AxisSetting,
    pub trigger: AxisSetting,
    pub rumble: f32,
    /// only valid when has_motion is true
    pub motion: bool,
}

/// The data members of `ControllerBase`.
#[derive(Debug, Default)]
pub struct ControllerBaseData {
    pub m_uuid: String,
    pub m_display_name: String,
    pub m_last_state: ControllerState,
    pub m_is_calibrated: bool,
    pub m_default_state: ControllerState,
    pub m_settings: Mutex<Settings>,
}

impl ControllerBaseData {
    pub fn new(uuid: &str, display_name: &str) -> Self {
        Self { m_uuid: uuid.to_owned(), m_display_name: display_name.to_owned(), ..Self::default() }
    }
}

fn apply_axis_button(buttons: &mut ControllerButtonState, axis: Vec2, flag: u64) {
    let neg = kAxisXN.wrapping_sub(kAxisXP);
    let id = |f: u64| u32::try_from(f).unwrap_or(u32::MAX);
    if axis.x < -ControllerState::kAxisThreshold {
        buttons.SetButtonState(id(flag.wrapping_add(neg)), true);
    } else if axis.x > ControllerState::kAxisThreshold {
        buttons.SetButtonState(id(flag), true);
    }
    if axis.y < -ControllerState::kAxisThreshold {
        buttons.SetButtonState(id(flag.wrapping_add(1).wrapping_add(neg)), true);
    } else if axis.y > ControllerState::kAxisThreshold {
        buttons.SetButtonState(id(flag.wrapping_add(1)), true);
    }
}

/// `ControllerBase::apply_axis_setting`
pub fn apply_axis_setting(axis: &mut Vec2, default_value: Vec2, setting: &AxisSetting) {
    const kMaxValue: f32 = 1.0 + ControllerState::kMinAxisValue;
    if setting.deadzone < 1.0 {
        if axis.x < default_value.x {
            axis.x = (axis.x - default_value.x) / (kMaxValue + default_value.x);
        } else {
            axis.x = (axis.x - default_value.x) / (kMaxValue - default_value.x);
        }
        if axis.y < default_value.y {
            axis.y = (axis.y - default_value.y) / (kMaxValue + default_value.y);
        } else {
            axis.y = (axis.y - default_value.y) / (kMaxValue - default_value.y);
        }
        let mut len = axis.length();
        if len >= setting.deadzone {
            *axis *= setting.range;
            len = axis.length();
            // Scaled Radial Dead Zone
            if len > 0.0 {
                *axis = axis.normalize();
                *axis *= (len - setting.deadzone) / (kMaxValue - setting.deadzone);
                if axis.length() > 1.0 {
                    *axis = axis.normalize();
                }
            }
            if axis.x != 0.0 || axis.y != 0.0 {
                if axis.x.abs() < ControllerState::kMinAxisValue {
                    axis.x = ControllerState::kMinAxisValue;
                }
                if axis.y.abs() < ControllerState::kMinAxisValue {
                    axis.y = ControllerState::kMinAxisValue;
                }
            }
            return;
        }
    }
    *axis = Vec2::ZERO;
}

/// `ControllerBase`. Shared members live in [`ControllerBaseData`].
pub trait ControllerBase: Send {
    fn data(&self) -> &ControllerBaseData;
    fn data_mut(&mut self) -> &mut ControllerBaseData;

    fn api_name(&self) -> &'static str {
        input_api::to_string(self.api())
    }
    fn api(&self) -> input_api::Type;
    fn update(&mut self) {}
    fn connect(&mut self) -> bool {
        self.is_connected()
    }
    fn is_connected(&mut self) -> bool;
    fn has_battery(&mut self) -> bool {
        false
    }
    fn has_low_battery(&mut self) -> bool {
        false
    }
    fn raw_state(&mut self) -> ControllerState;
    fn has_axis(&self) -> bool {
        true
    }
    fn has_motion(&mut self) -> bool {
        false
    }
    fn has_position(&mut self) -> bool {
        false
    }
    fn get_position(&mut self) -> Vec2 {
        Vec2::ZERO
    }
    fn has_rumble(&mut self) -> bool {
        false
    }
    fn start_rumble(&mut self) {}
    fn stop_rumble(&mut self) {}

    fn uuid(&self) -> &str {
        &self.data().m_uuid
    }
    fn display_name(&self) -> &str {
        &self.data().m_display_name
    }
    fn get_state(&self) -> &ControllerState {
        &self.data().m_last_state
    }
    fn is_calibrated(&self) -> bool {
        self.data().m_is_calibrated
    }
    fn use_motion(&mut self) -> bool {
        self.has_motion() && self.get_settings().motion
    }

    /// `ControllerBase::calibrate`
    fn calibrate(&mut self) -> ControllerState {
        let state = self.raw_state();
        self.data_mut().m_default_state = state;
        let connected = self.is_connected();
        self.data_mut().m_is_calibrated = connected;
        self.data().m_default_state.clone()
    }

    fn get_default_state(&mut self) -> ControllerState {
        if self.is_calibrated() { self.data().m_default_state.clone() } else { self.calibrate() }
    }

    /// `ControllerBase::update_state`
    fn update_state(&mut self) -> &ControllerState {
        if !self.data().m_is_calibrated {
            self.calibrate();
        }
        let mut result = self.raw_state();
        let d = self.data();
        // ignore default buttons
        result.buttons.UnsetButtons(&d.m_default_state.buttons);
        // apply deadzone and range and ignore default axis values
        let settings = self.get_settings();
        apply_axis_setting(&mut result.axis, d.m_default_state.axis, &settings.axis);
        apply_axis_setting(&mut result.rotation, d.m_default_state.rotation, &settings.rotation);
        apply_axis_setting(&mut result.trigger, d.m_default_state.trigger, &settings.trigger);
        let (axis, rotation, trigger) = (result.axis, result.rotation, result.trigger);
        apply_axis_button(&mut result.buttons, axis, kAxisXP);
        apply_axis_button(&mut result.buttons, rotation, kRotationXP);
        apply_axis_button(&mut result.buttons, trigger, kTriggerXP);
        // WindowSystem::CaptureInput (hotkey capture of the input settings window) is a GUI part
        self.data_mut().m_last_state = result;
        &self.data().m_last_state
    }

    /// `ControllerBase::get_axis_value`
    fn get_axis_value(&self, button: u64) -> f32 {
        let s = &self.data().m_last_state;
        if s.buttons.GetButtonState(u32::try_from(button).unwrap_or(u32::MAX)) {
            if button <= kButtonNoneAxisMAX || !self.has_axis() {
                return 1.0;
            }
            return match button {
                kAxisXP | kAxisXN => s.axis.x.abs(),
                kAxisYP | kAxisYN => s.axis.y.abs(),
                kRotationXP | kRotationXN => s.rotation.x.abs(),
                kRotationYP | kRotationYN => s.rotation.y.abs(),
                kTriggerXP | kTriggerXN => s.trigger.x.abs(),
                kTriggerYP | kTriggerYN => s.trigger.y.abs(),
                _ => 0.0,
            };
        }
        0.0
    }

    /// `ControllerBase::get_button_name`
    fn get_button_name(&self, button: u64) -> String {
        base_button_name(button)
    }

    fn get_settings(&self) -> Settings {
        *self.data().m_settings.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn set_settings(&self, settings: Settings) {
        *self.data().m_settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
    }
    fn set_rumble(&self, rumble: f32) {
        self.data().m_settings.lock().unwrap_or_else(PoisonError::into_inner).rumble = rumble;
    }
    fn set_use_motion(&self, state: bool) {
        self.data().m_settings.lock().unwrap_or_else(PoisonError::into_inner).motion = state;
    }
}

/// `ControllerBase::get_button_name` (the base version)
pub fn base_button_name(button: u64) -> String {
    match button {
        kButtonZL => "ZL".into(),
        kButtonZR => "ZR".into(),
        kButtonUp => "DPAD-Up".into(),
        kButtonDown => "DPAD-Down".into(),
        kButtonLeft => "DPAD-Left".into(),
        kButtonRight => "DPAD-Right".into(),
        kAxisXP => "X-Axis+".into(),
        kAxisYP => "Y-Axis+".into(),
        kAxisXN => "X-Axis-".into(),
        kAxisYN => "Y-Axis-".into(),
        kRotationXP => "X-Rotation+".into(),
        kRotationYP => "Y-Rotation+".into(),
        kRotationXN => "X-Rotation-".into(),
        kRotationYN => "Y-Rotation-".into(),
        kTriggerXP => "X-Trigger+".into(),
        kTriggerYP => "Y-Trigger+".into(),
        kTriggerXN => "X-Trigger-".into(),
        kTriggerYN => "y-Trigger-".into(),
        _ => format!("Button {button}"),
    }
}

/// `ControllerPtr`
pub type ControllerPtr = Arc<Mutex<dyn ControllerBase>>;

/// `ControllerBase::operator==`
pub fn same_controller(a: &dyn ControllerBase, b: &dyn ControllerBase) -> bool {
    a.api() == b.api() && a.uuid() == b.uuid()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radial_deadzone() {
        let s = AxisSetting { deadzone: 0.25, range: 1.0 };
        let mut a = Vec2::new(0.2, 0.0);
        apply_axis_setting(&mut a, Vec2::ZERO, &s);
        assert_eq!(a, Vec2::ZERO);
        let mut a = Vec2::new(1.0, 0.0);
        apply_axis_setting(&mut a, Vec2::ZERO, &s);
        assert!((a.x - 1.0).abs() < 1e-5);
        // the centered axis gets the tiny bias
        assert_eq!(a.y.to_bits(), ControllerState::kMinAxisValue.to_bits());
    }
}
