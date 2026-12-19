//! Port of `src/input/emulated/EmulatedController.h` / `EmulatedController.cpp`.
//!
//! mapping = wii u controller button id, button = api button id.
use crate::input::api::controller::{ControllerBase, ControllerPtr, same_controller};
use std::collections::HashMap;
use std::sync::{Arc, MutexGuard, PoisonError, Weak};

/// `EmulatedController::Type`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    VPAD,
    Pro,
    Classic,
    Wiimote,
}

/// `EmulatedController::type_to_string`
pub const fn type_to_string(t: Type) -> &'static str {
    match t {
        Type::VPAD => "Wii U GamePad",
        Type::Pro => "Wii U Pro Controller",
        Type::Classic => "Wii U Classic Controller",
        Type::Wiimote => "Wiimote",
    }
}

/// `EmulatedController::type_from_string` (Cemu throws on an unknown name)
pub fn type_from_string(s: &str) -> Option<Type> {
    Some(match s {
        "Wii U GamePad" => Type::VPAD,
        "Wii U Pro Controller" => Type::Pro,
        "Wii U Classic Controller" => Type::Classic,
        "Wiimote" => Type::Wiimote,
        _ => return None,
    })
}

/// `EmulatedController::Mapping`
#[derive(Clone)]
pub struct Mapping {
    pub controller: Weak<std::sync::Mutex<dyn ControllerBase>>,
    pub button: u64,
}

fn lock(c: &ControllerPtr) -> MutexGuard<'_, dyn ControllerBase + 'static> {
    c.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The non-virtual part of `EmulatedController`. Cemu's `m_mutex` is replaced by `&mut self`:
/// the input manager owns each emulated controller behind a mutex.
#[derive(Default)]
pub struct EmulatedController {
    pub m_player_index: usize,
    pub m_profile_name: String,
    pub m_controllers: Vec<ControllerPtr>,
    pub m_rumble: bool,
    pub m_mappings: HashMap<u64, Mapping>,
    pub m_homebutton_down: bool,
}

impl EmulatedController {
    pub fn new(player_index: usize) -> Self {
        Self { m_player_index: player_index, m_profile_name: "default".into(), ..Self::default() }
    }

    pub fn has_profile_name(&self) -> bool {
        !self.m_profile_name.is_empty() && self.m_profile_name != "default"
    }

    pub fn calibrate(&self) {
        for c in &self.m_controllers {
            lock(c).calibrate();
        }
    }

    pub fn connect(&self) {
        for c in &self.m_controllers {
            lock(c).connect();
        }
    }

    pub fn update(&self) {
        for c in &self.m_controllers {
            lock(c).update();
        }
    }

    pub fn controllers_update_states(&self) {
        for c in &self.m_controllers {
            lock(c).update_state();
        }
    }

    pub fn start_rumble(&mut self) {
        self.m_rumble = true;
        for c in &self.m_controllers {
            lock(c).start_rumble();
        }
    }

    pub fn stop_rumble(&mut self) {
        if !self.m_rumble {
            return;
        }
        self.m_rumble = false;
        for c in &self.m_controllers {
            lock(c).stop_rumble();
        }
    }

    pub fn is_battery_low(&self) -> bool {
        self.m_controllers.iter().any(|c| lock(c).has_low_battery())
    }

    pub fn has_motion(&self) -> bool {
        self.m_controllers.iter().any(|c| lock(c).use_motion())
    }

    pub fn has_position(&self) -> bool {
        self.m_controllers.iter().any(|c| lock(c).has_position())
    }

    pub fn get_position(&self) -> glam::Vec2 {
        for c in &self.m_controllers {
            let mut c = lock(c);
            if c.has_position() {
                return c.get_position();
            }
        }
        glam::Vec2::ZERO
    }

    pub fn add_controller(&mut self, controller: ControllerPtr) {
        lock(&controller).connect();
        self.m_controllers.push(controller);
    }

    pub fn remove_controller(&mut self, controller: &ControllerPtr) {
        let Some(pos) = self.m_controllers.iter().position(|c| Arc::ptr_eq(c, controller)) else {
            return;
        };
        self.m_controllers.remove(pos);
        let removed = lock(controller);
        self.m_mappings.retain(|_, m| {
            m.controller.upgrade().is_none_or(|mc| {
                // the removed controller is locked above; it is the same object
                if std::ptr::addr_eq(Arc::as_ptr(&mc), Arc::as_ptr(controller)) {
                    return false;
                }
                !same_controller(&*lock(&mc), &*removed)
            })
        });
    }

    pub fn clear_controllers(&mut self) {
        self.m_controllers.clear();
    }

    /// `EmulatedController::get_axis_value`
    pub fn get_axis_value(&self, mapping: u64) -> f32 {
        if let Some(m) = self.m_mappings.get(&mapping)
            && let Some(c) = m.controller.upgrade()
        {
            return lock(&c).get_axis_value(m.button);
        }
        0.0
    }

    /// `EmulatedController::is_mapping_down`
    pub fn is_mapping_down(&self, mapping: u64) -> bool {
        if let Some(m) = self.m_mappings.get(&mapping)
            && let Some(c) = m.controller.upgrade()
        {
            return lock(&c)
                .get_state()
                .buttons
                .GetButtonState(u32::try_from(m.button).unwrap_or(u32::MAX));
        }
        false
    }

    pub fn get_mapping_name(&self, mapping: u64) -> String {
        if let Some(m) = self.m_mappings.get(&mapping)
            && let Some(c) = m.controller.upgrade()
        {
            return lock(&c).get_button_name(m.button);
        }
        String::new()
    }

    pub fn get_mapping_controller(&self, mapping: u64) -> Option<ControllerPtr> {
        self.m_mappings.get(&mapping).and_then(|m| m.controller.upgrade())
    }

    pub fn delete_mapping(&mut self, mapping: u64) {
        self.m_mappings.remove(&mapping);
    }

    pub fn clear_mappings(&mut self) {
        self.m_mappings.clear();
    }

    pub fn set_mapping(&mut self, mapping: u64, controller: &ControllerPtr, button: u64) {
        self.m_mappings.insert(mapping, Mapping { controller: Arc::downgrade(controller), button });
    }

    /// `was_home_button_down`
    pub fn was_home_button_down(&mut self) -> bool {
        std::mem::take(&mut self.m_homebutton_down)
    }
}
