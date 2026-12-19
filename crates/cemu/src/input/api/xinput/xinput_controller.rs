//! Port of `src/input/api/XInput/XInputController.h` / `XInputController.cpp`.
//!
//! Cemu's `XInputControllerProvider` loads `xinput1_4.dll` (or 1_3 / 9_1_0) at run time; here
//! `windows-sys` links the same `XInput*` functions.
use crate::input::api::controller::{ControllerBase, ControllerBaseData, base_button_name};
use crate::input::api::controller_state::ControllerState;
use crate::input::api::input_api;
use windows_sys::Win32::Foundation::{ERROR_DEVICE_NOT_CONNECTED, ERROR_SUCCESS};
use windows_sys::Win32::UI::Input::XboxController::*;

/// `XInputController`
pub struct XInputController {
    base: ControllerBaseData,
    m_index: u32,
    m_connected: bool,
    m_has_battery: bool,
    m_has_rumble: bool,
}

impl XInputController {
    /// Cemu throws on an index of `XUSER_MAX_COUNT` or more; this returns `None`.
    pub fn new(index: u32) -> Option<Self> {
        if index >= XUSER_MAX_COUNT {
            return None;
        }
        let c = Self {
            base: ControllerBaseData::new(
                &format!("{index}"),
                &format!("Controller {}", index.wrapping_add(1)),
            ),
            m_index: index,
            m_connected: false,
            m_has_battery: false,
            m_has_rumble: false,
        };
        {
            let mut s = c.get_settings();
            s.axis.deadzone = 0.15;
            s.rotation.deadzone = 0.15;
            s.trigger.deadzone = 0.15;
            c.set_settings(s);
        }
        Some(c)
    }

    fn battery(&self) -> Option<XINPUT_BATTERY_INFORMATION> {
        let mut battery = XINPUT_BATTERY_INFORMATION { BatteryType: 0, BatteryLevel: 0 };
        // SAFETY: plain out pointer to a local
        let r = unsafe {
            XInputGetBatteryInformation(self.m_index, BATTERY_DEVTYPE_GAMEPAD, &mut battery)
        };
        (r == ERROR_SUCCESS).then_some(battery)
    }
}

/// `sint16 / numeric_limits<sint16>::max()` for positive, `-v / min()` for negative values
fn thumb(v: i16) -> f32 {
    if v > 0 {
        f32::from(v) / f32::from(i16::MAX)
    } else if v < 0 {
        -f32::from(v) / f32::from(i16::MIN)
    } else {
        0.0
    }
}

impl ControllerBase for XInputController {
    fn data(&self) -> &ControllerBaseData {
        &self.base
    }
    fn data_mut(&mut self) -> &mut ControllerBaseData {
        &mut self.base
    }
    fn api(&self) -> input_api::Type {
        input_api::Type::XInput
    }

    fn connect(&mut self) -> bool {
        if self.m_connected {
            return true;
        }
        self.m_has_battery = false;
        // SAFETY: zeroed POD out parameter
        let mut caps: XINPUT_CAPABILITIES = unsafe { std::mem::zeroed() };
        // SAFETY: plain out pointer to a local
        let r = unsafe { XInputGetCapabilities(self.m_index, XINPUT_FLAG_GAMEPAD, &mut caps) };
        self.m_connected = r != ERROR_DEVICE_NOT_CONNECTED;
        if !self.m_connected {
            return false;
        }
        self.m_has_rumble =
            caps.Vibration.wLeftMotorSpeed > 0 || caps.Vibration.wRightMotorSpeed > 0;
        if let Some(battery) = self.battery() {
            self.m_has_battery = battery.BatteryType == BATTERY_TYPE_ALKALINE
                || battery.BatteryType == BATTERY_TYPE_NIMH;
        }
        self.m_connected
    }

    fn is_connected(&mut self) -> bool {
        self.m_connected
    }
    fn has_rumble(&mut self) -> bool {
        self.m_has_rumble
    }
    fn has_battery(&mut self) -> bool {
        self.m_has_battery
    }

    fn has_low_battery(&mut self) -> bool {
        if !self.has_battery() {
            return false;
        }
        self.battery().is_some_and(|b| {
            (b.BatteryType == BATTERY_TYPE_ALKALINE || b.BatteryType == BATTERY_TYPE_NIMH)
                && b.BatteryLevel <= BATTERY_LEVEL_LOW
        })
    }

    fn start_rumble(&mut self) {
        let rumble = self.get_settings().rumble;
        if !self.has_rumble() || rumble <= 0.0 {
            return;
        }
        // static_cast<WORD>(rumble * 65535)
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let speed = (rumble * f32::from(u16::MAX)) as u16;
        let vibration = XINPUT_VIBRATION { wLeftMotorSpeed: speed, wRightMotorSpeed: speed };
        // SAFETY: pointer to a local
        unsafe { XInputSetState(self.m_index, &vibration) };
    }

    fn stop_rumble(&mut self) {
        if !self.has_rumble() {
            return;
        }
        let vibration = XINPUT_VIBRATION { wLeftMotorSpeed: 0, wRightMotorSpeed: 0 };
        // SAFETY: pointer to a local
        unsafe { XInputSetState(self.m_index, &vibration) };
    }

    fn get_button_name(&self, button: u64) -> String {
        let flag = if button < 16 {
            1_u16.checked_shl(u32::try_from(button).unwrap_or(16)).unwrap_or(0)
        } else {
            0
        };
        match flag {
            XINPUT_GAMEPAD_A => "A".into(),
            XINPUT_GAMEPAD_B => "B".into(),
            XINPUT_GAMEPAD_X => "X".into(),
            XINPUT_GAMEPAD_Y => "Y".into(),
            XINPUT_GAMEPAD_LEFT_SHOULDER => "L".into(),
            XINPUT_GAMEPAD_RIGHT_SHOULDER => "R".into(),
            XINPUT_GAMEPAD_START => "Start".into(),
            XINPUT_GAMEPAD_BACK => "Select".into(),
            XINPUT_GAMEPAD_LEFT_THUMB => "L-Stick".into(),
            XINPUT_GAMEPAD_RIGHT_THUMB => "R-Stick".into(),
            XINPUT_GAMEPAD_DPAD_UP => "DPAD-Up".into(),
            XINPUT_GAMEPAD_DPAD_DOWN => "DPAD-Down".into(),
            XINPUT_GAMEPAD_DPAD_LEFT => "DPAD-Left".into(),
            XINPUT_GAMEPAD_DPAD_RIGHT => "DPAD-Right".into(),
            _ => base_button_name(button),
        }
    }

    fn raw_state(&mut self) -> ControllerState {
        let mut result = ControllerState::default();
        if !self.m_connected {
            return result;
        }
        // SAFETY: zeroed POD out parameter
        let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
        // SAFETY: plain out pointer to a local
        if unsafe { XInputGetState(self.m_index, &mut state) } != ERROR_SUCCESS {
            self.m_connected = false;
            return result;
        }
        let g = state.Gamepad;
        // Buttons
        for i in 0..u16::BITS {
            let bit = 1_u16.checked_shl(i).unwrap_or(0);
            result.buttons.SetButtonState(i, g.wButtons & bit != 0);
        }
        result.axis.x = thumb(g.sThumbLX);
        result.axis.y = thumb(g.sThumbLY);
        // Right Stick
        result.rotation.x = thumb(g.sThumbRX);
        result.rotation.y = thumb(g.sThumbRY);
        // Trigger
        result.trigger.x = f32::from(g.bLeftTrigger) / f32::from(u8::MAX);
        result.trigger.y = f32::from(g.bRightTrigger) / f32::from(u8::MAX);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_scale() {
        assert_eq!(thumb(i16::MAX), 1.0);
        assert_eq!(thumb(i16::MIN), -1.0);
        assert_eq!(thumb(0), 0.0);
        assert!(XInputController::new(4).is_none());
        assert_eq!(XInputController::new(0).unwrap().get_button_name(12), "A");
    }
}
