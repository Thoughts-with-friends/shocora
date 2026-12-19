//! Port of `src/input/api/ControllerState.h` / `ControllerState.cpp`.
use glam::Vec2;

/// `ControllerButtonState`. Cemu guards the list with a spinlock; here the owning controller sits
/// behind a mutex, so the list itself is plain.
#[derive(Clone, Debug, Default)]
pub struct ControllerButtonState {
    /// since only very few buttons are pressed at a time, a vector with linear scan
    m_pressedButtons: Vec<u32>,
}

impl ControllerButtonState {
    pub fn SetButtonState(&mut self, buttonId: u32, isPressed: bool) {
        if isPressed {
            if self.m_pressedButtons.contains(&buttonId) {
                return;
            }
            self.m_pressedButtons.push(buttonId);
        } else {
            self.m_pressedButtons.retain(|&b| b != buttonId);
        }
    }

    /// set multiple buttons at once
    pub fn SetPressedButtons(&mut self, buttonList: &[u32]) {
        for &buttonId in buttonList {
            if !self.m_pressedButtons.contains(&buttonId) {
                self.m_pressedButtons.push(buttonId);
            }
        }
    }

    /// returns true if pressed
    pub fn GetButtonState(&self, buttonId: u32) -> bool {
        self.m_pressedButtons.contains(&buttonId)
    }

    /// remove pressed state for all pressed buttons in buttonsToUnset
    pub fn UnsetButtons(&mut self, buttonsToUnset: &Self) {
        self.m_pressedButtons.retain(|b| !buttonsToUnset.m_pressedButtons.contains(b));
    }

    /// returns true if no buttons are pressed
    pub fn IsIdle(&self) -> bool {
        self.m_pressedButtons.is_empty()
    }

    pub fn GetButtonList(&self) -> Vec<u32> {
        self.m_pressedButtons.clone()
    }
}

impl PartialEq for ControllerButtonState {
    fn eq(&self, other: &Self) -> bool {
        self.m_pressedButtons.len() == other.m_pressedButtons.len()
            && self.m_pressedButtons.iter().all(|b| other.m_pressedButtons.contains(b))
    }
}

/// `ControllerState`
#[derive(Clone, Debug, Default)]
pub struct ControllerState {
    /// [-1; 1]
    pub axis: Vec2,
    pub rotation: Vec2,
    pub trigger: Vec2,
    pub buttons: ControllerButtonState,
    pub last_state: u64,
}

impl ControllerState {
    /// when does a axis counts as pressed
    pub const kAxisThreshold: f32 = 0.1;
    /// on the real console the stick x or y values never really reach 0.0 if one of the axis is
    /// moved; some games rely on this, so a slight bias is simulated near the center
    pub const kMinAxisValue: f32 = 0.000_000_1;
}

/// Cemu compares only the buttons (the axis part is commented out).
impl PartialEq for ControllerState {
    fn eq(&self, other: &Self) -> bool {
        self.buttons == other.buttons
    }
}
