//! Port of the parts of `src/input/InputManager.h` / `InputManager.cpp` that the emulated
//! controllers read: mouse state reported by the window and the controller slots.
//!
//! Ported: profile XML loading (`InputManager::load`) for GamePad profiles with XInput
//! controllers. Not yet: saving, migration of `.txt` profiles, other APIs and emulated types.
use crate::input::emulated::vpad_controller::VPADController;
use glam::{IVec2, Vec2};
use std::sync::{Mutex, PoisonError};

/// `InputManager::MouseInfo` (the position of a held button and whether it is on the pad window)
#[derive(Clone, Copy, Debug, Default)]
pub struct MouseInfo {
    pub position: Vec2,
    pub pad_view: bool,
}

/// `InputManager`
#[derive(Default)]
pub struct InputManager {
    pub m_main_left_down: Option<MouseInfo>,
    pub m_main_right_down: Option<MouseInfo>,
    pub m_mouse_wheel: f32,
    /// `LatteRenderTarget_getScreenImageArea` for the TV (index 0) and pad (index 1) window, as
    /// (position, size); set by the window that draws the image
    pub m_screen_image_area: [(IVec2, IVec2); 2],
}

impl InputManager {
    /// `InputManager::get_left_down_mouse_info`
    pub fn get_left_down_mouse_info(&self) -> Option<MouseInfo> {
        self.m_main_left_down
    }

    /// `InputManager::get_right_down_mouse_info`
    pub fn get_right_down_mouse_info(&self) -> Option<MouseInfo> {
        self.m_main_right_down
    }
}

/// `InputManager::instance()`
pub fn instance() -> std::sync::MutexGuard<'static, InputManager> {
    static INSTANCE: std::sync::LazyLock<Mutex<InputManager>> =
        std::sync::LazyLock::new(Mutex::default);
    INSTANCE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `InputManager::get_vpad_controller` slots. Kept apart from [`instance`] because
/// `VPADController::VPADRead` reads the mouse state of the instance while its slot is locked.
pub fn get_vpad_controller(
    index: usize,
) -> Option<std::sync::MutexGuard<'static, Option<VPADController>>> {
    static VPAD: [Mutex<Option<VPADController>>; 2] = [Mutex::new(None), Mutex::new(None)];
    VPAD.get(index).map(|m| m.lock().unwrap_or_else(PoisonError::into_inner))
}

fn child<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn child_value<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    child(n, name).map(|c| c.text().unwrap_or(""))
}

/// `ControllerFactory::CreateController`
fn create_controller(
    api: crate::input::api::input_api::Type,
    uuid: &str,
) -> Result<crate::input::api::controller::ControllerPtr, String> {
    use crate::input::api::input_api::Type;
    match api {
        #[cfg(windows)]
        Type::XInput => {
            let index = crate::util::helpers::helpers::ConvertString_u32(uuid);
            let c = crate::input::api::xinput::xinput_controller::XInputController::new(index)
                .ok_or_else(|| format!("invalid xinput index {index} (must be smaller than 4)"))?;
            Ok(std::sync::Arc::new(Mutex::new(c)))
        }
        _ => {
            Err(format!("unsupported input api: {}", crate::input::api::input_api::to_string(api)))
        }
    }
}

/// `InputManager::load(player_index, filename)` with the profile path already resolved
/// (`<config>/controllerProfiles/controller{N}.xml`). Returns the loaded GamePad.
pub fn load_profile(player_index: usize, file_path: &std::path::Path) -> Option<VPADController> {
    use crate::cemu::logging::cemu_logging::LogType;
    use crate::input::api::input_api;
    use crate::input::emulated::emulated_controller::{Type, type_from_string};
    use crate::util::helpers::helpers::{ConvertString_bool, ConvertString_f32, ConvertString_u64};

    let xml = std::fs::read_to_string(file_path).ok().filter(|x| !x.is_empty())?;
    let doc = match roxmltree::Document::parse(&xml) {
        Ok(d) => d,
        Err(e) => {
            cemu_log!(LogType::Force, "can't load config file: {}", e);
            return None;
        }
    };
    let root = doc.root_element();
    let emulate = type_from_string(child_value(root, "type")?);
    if emulate != Some(Type::VPAD) {
        cemu_log!(LogType::Force, "can't load config file: only Wii U GamePad profiles are ported");
        return None;
    }
    let mut emulated_controller = VPADController::new(player_index);
    if let Some(p) = child_value(root, "profile") {
        emulated_controller.base.m_profile_name = p.to_owned();
    }
    // custom settings (VPADController::load)
    if let Some(v) = child_value(root, "toggle_display") {
        emulated_controller.set_screen_toggle(ConvertString_bool(v));
    }
    for cnode in root.children().filter(|c| c.has_tag_name("controller")) {
        let (Some(api), Some(uuid)) = (child_value(cnode, "api"), child_value(cnode, "uuid"))
        else {
            continue;
        };
        let controller = match input_api::from_string(api)
            .ok_or_else(|| format!("unknown input api: {api}"))
            .and_then(|api| create_controller(api, uuid))
        {
            Ok(c) => c,
            Err(e) => {
                cemu_log!(LogType::Force, "can't load controller: {}", e);
                continue;
            }
        };
        emulated_controller.base.add_controller(std::sync::Arc::clone(&controller));
        {
            let c = controller.lock().unwrap_or_else(PoisonError::into_inner);
            // load optional settings
            let mut settings = c.get_settings();
            for (name, axis) in [
                ("axis", &mut settings.axis),
                ("rotation", &mut settings.rotation),
                ("trigger", &mut settings.trigger),
            ] {
                if let Some(n) = child(cnode, name) {
                    if let Some(v) = child_value(n, "deadzone") {
                        axis.deadzone = ConvertString_f32(v);
                    }
                    if let Some(v) = child_value(n, "range") {
                        axis.range = ConvertString_f32(v);
                    }
                }
            }
            if let Some(v) = child_value(cnode, "rumble") {
                settings.rumble = ConvertString_f32(v);
            }
            if let Some(v) = child_value(cnode, "motion") {
                settings.motion = ConvertString_bool(v);
            }
            c.set_settings(settings);
        }
        // mappings
        if let Some(mappings_node) = child(cnode, "mappings") {
            for enode in mappings_node.children().filter(|c| c.has_tag_name("entry")) {
                let (Some(m), Some(b)) =
                    (child_value(enode, "mapping"), child_value(enode, "button"))
                else {
                    continue;
                };
                emulated_controller.base.set_mapping(
                    ConvertString_u64(m),
                    &controller,
                    ConvertString_u64(b),
                );
            }
        }
    }
    Some(emulated_controller)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn loads_a_cemu_gamepad_profile() {
        let dir = std::env::temp_dir().join(format!("cemu_profile_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("controller0.xml");
        std::fs::write(
            &path,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<emulated_controller>
	<type>Wii U GamePad</type>
	<profile>xbox</profile>
	<toggle_display>1</toggle_display>
	<controller>
		<api>XInput</api>
		<uuid>0</uuid>
		<display_name>Controller 1</display_name>
		<rumble>0.5</rumble>
		<axis><deadzone>0.2</deadzone><range>1</range></axis>
		<mappings>
			<entry><mapping>1</mapping><button>13</button></entry>
			<entry><mapping>7</mapping><button>42</button></entry>
		</mappings>
	</controller>
</emulated_controller>"#,
        )
        .unwrap();
        let vpad = load_profile(0, &path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(vpad.base.m_profile_name, "xbox");
        assert!(vpad.is_screen_active_toggle());
        assert_eq!(vpad.base.m_controllers.len(), 1);
        assert_eq!(vpad.base.m_mappings.get(&1).unwrap().button, 13);
        assert_eq!(vpad.base.m_mappings.get(&7).unwrap().button, 42);
        let s = vpad.base.m_controllers[0].lock().unwrap().get_settings();
        assert_eq!(s.axis.deadzone.to_bits(), 0.2_f32.to_bits());
        assert_eq!(s.rotation.deadzone.to_bits(), 0.15_f32.to_bits());
        assert_eq!(s.rumble.to_bits(), 0.5_f32.to_bits());
    }
}
