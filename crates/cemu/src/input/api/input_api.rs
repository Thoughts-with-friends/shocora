//! Port of `src/input/api/InputAPI.h`.

/// `InputAPI::Type`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Keyboard,
    SDLController,
    XInput,
    DirectInput,
    DSUClient,
    GameCube,
    Wiimote,
    WGIGamepad,
    WGIRawController,
}

/// `InputAPI::to_string`
pub const fn to_string(t: Type) -> &'static str {
    match t {
        Type::Keyboard => "Keyboard",
        Type::DirectInput => "DirectInput",
        Type::XInput => "XInput",
        Type::Wiimote => "Wiimote",
        Type::GameCube => "GameCube",
        Type::DSUClient => "DSUController",
        Type::WGIGamepad => "WGIGamepad",
        Type::WGIRawController => "WGIRawController",
        Type::SDLController => "SDLController",
    }
}

/// `InputAPI::from_string` (Cemu throws on an unknown name; this returns `None`)
pub fn from_string(s: &str) -> Option<Type> {
    Some(match s {
        "Keyboard" => Type::Keyboard,
        "DirectInput" => Type::DirectInput,
        "XInput" => Type::XInput,
        "Wiimote" => Type::Wiimote,
        "GameCube" => Type::GameCube,
        "DSUController" | "DSU" => Type::DSUClient,
        "SDLController" => Type::SDLController,
        _ => return None,
    })
}
