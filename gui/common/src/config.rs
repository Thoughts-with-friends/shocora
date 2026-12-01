//! Front-end settings, stored as TOML.
use std::path::{Path, PathBuf};

use shocora_render::{ColorGrade, GraphicsApi, UpscaleConfig};
use wiiu_title::update::AddOnKind;

use crate::input::{KeyBindings, PadBindings};

/// Persisted front-end settings.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Graphics API used at the next start.
    pub graphics_api: GraphicsApi,
    /// Name of the GPU used at the next start; a discrete one is chosen without it.
    pub gpu: Option<String>,
    /// Last booted title or RPX.
    pub last_title: Option<PathBuf>,
    /// Root of per-title save data.
    pub save_dir: PathBuf,
    /// Folder holding the system fonts (CafeStd.ttf, ...), when not found automatically.
    pub fonts_dir: Option<PathBuf>,
    pub key_bindings: KeyBindings,
    pub pad_bindings: PadBindings,
    /// Screen post-processing.
    pub upscale: UpscaleConfig,
    /// Brightness and colour of the shown screens.
    pub color_grade: ColorGrade,
    /// Vertical blanks per flip, whatever the title asks for. `1` is 60 fps, and
    /// double speed in a title made for 30 whose logic counts frames.
    pub swap_interval: Option<u32>,
    /// Backdrop of the start screen, as RGBA: alpha lets the picture behind it show.
    pub launcher_background: [u8; 4],
    /// Generate a picture between frames: a title made for 30 fps shows at 60.
    pub frame_generation: bool,
    /// Compile shaders in the background: no stalls, but what uses a new one appears late.
    pub background_shaders: bool,
    /// Picture behind the start screen's color.
    pub launcher_image: Option<PathBuf>,
    /// Language of the window, as Google Translate names it (`ja`, `de`, `zh-CN`, ...). One
    /// without a translation file is machine-translated with [`Self::translation`].
    pub language: String,
    /// The service translating the window and graphic pack descriptions.
    pub translation: crate::translate::Service,
    /// Show the log under a running title.
    pub show_log: bool,
    /// Directories scanned for titles.
    pub rom_dirs: Vec<PathBuf>,
    /// The host a guest joins.
    pub netplay_host: String,
    /// This machine's address when hosting, optionally with `/prefix`. Open to this machine
    /// only until told otherwise.
    pub netplay_address: String,
    /// Lines of the TV picture a guest gets (16:9), as H.264 or HEVC. Zero sends small JPEG
    /// pictures as older versions did.
    pub netplay_stream_height: u32,
    /// Pictures per second a guest gets.
    pub netplay_stream_fps: u32,
    /// How many times larger than on the console the title's pictures are drawn.
    pub resolution_factor: u32,
    /// Least vertical blanks per flip: `2` caps a title at 30 fps.
    pub min_swap_interval: Option<u32>,
    /// Wii U system storage (`mlc01`) holding installed updates
    /// (`usr/title/0005000e/<id>`). Cemu's is searched after it.
    pub mlc_dir: Option<PathBuf>,
    /// Folders of updates for any titles, searched before `update/` next to the exe.
    /// Each one, or each of its subfolders, holds an update's `code/`, `content/`, `meta/`.
    pub update_dirs: Vec<PathBuf>,
    /// Folders of downloadable content, searched before `dlc/` next to the exe.
    pub dlc_dirs: Vec<PathBuf>,
    /// Let titles that refuse to start without an update start without one.
    pub skip_update_check: bool,
    /// Show the GamePad's screen in a window of its own.
    pub gamepad_window: bool,
    /// Run the console's three cores on host threads of their own, like Cemu's multi-core
    /// mode (from the next boot).
    pub multi_core: bool,
    /// Translate the GPU's commands on a thread of its own (from the next boot).
    pub gpu_thread: bool,
    /// Sound volume in percent (`0..=100`).
    pub volume: u8,
    /// How loud the microphone hears the player while the MIC button is held, in percent.
    pub mic_strength: u8,
    /// Use the motion sensors of a connected controller as the GamePad's.
    pub controller_motion: bool,
    /// Folder holding Cemu graphic packs; downloads go to `downloadedGraphicPacks` in it.
    pub graphic_pack_dir: PathBuf,
    /// Look for a newer release of the community graphic packs at start.
    pub check_graphic_pack_updates: bool,
    /// Enabled graphic packs and their presets, by `rules.txt` path inside the folder.
    pub graphic_packs: wiiu_graphic_pack::PackSettings,
    /// Size of the main window (points) when it was last resized, used at the next start.
    pub window_size: [u32; 2],
    /// What the status bar shows.
    pub status_bar: StatusBarItems,
}

/// The parts of the status bar, each shown or hidden by the player (View menu, or a right
/// click on the bar). All are shown by default; a part missing from the file is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct StatusBarItems {
    /// Running, paused, exited.
    pub state: bool,
    /// Frames per second and the frame rate mode.
    pub fps: bool,
    /// Emulation speed.
    pub speed: bool,
    /// Frame generation on or off.
    pub frame_generation: bool,
    /// Screen upscaling (xBRZ).
    pub upscale: bool,
    /// Microphone controls.
    pub mic: bool,
    /// Name of the running title.
    pub title: bool,
    /// Guest instructions run.
    pub instructions: bool,
    /// Netplay state and controls.
    pub netplay: bool,
    /// Graphics API and backend.
    pub graphics_api: bool,
}

impl Default for StatusBarItems {
    fn default() -> Self {
        Self {
            state: true,
            fps: true,
            speed: true,
            frame_generation: true,
            upscale: true,
            mic: true,
            title: true,
            instructions: true,
            netplay: true,
            graphics_api: true,
        }
    }
}

impl StatusBarItems {
    /// Every part with its translation key, in the order the bar shows them.
    pub fn items_mut(&mut self) -> [(&'static str, &mut bool); 10] {
        [
            ("status.item_state", &mut self.state),
            ("status.item_fps", &mut self.fps),
            ("status.item_speed", &mut self.speed),
            ("status.item_framegen", &mut self.frame_generation),
            ("status.item_upscale", &mut self.upscale),
            ("status.item_mic", &mut self.mic),
            ("status.item_title", &mut self.title),
            ("status.item_instructions", &mut self.instructions),
            ("status.item_netplay", &mut self.netplay),
            ("status.item_api", &mut self.graphics_api),
        ]
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            graphics_api: GraphicsApi::default(),
            gpu: None,
            last_title: None,
            save_dir: PathBuf::from("save"),
            fonts_dir: None,
            key_bindings: KeyBindings::default(),
            pad_bindings: PadBindings::default(),
            upscale: UpscaleConfig::default(),
            color_grade: ColorGrade::NEUTRAL,
            swap_interval: None,
            launcher_background: [231, 234, 237, 255],
            frame_generation: false,
            background_shaders: true,
            launcher_image: None,
            language: "ja".to_owned(),
            translation: crate::translate::Service::default(),
            show_log: false,
            rom_dirs: Vec::new(),
            netplay_host: "127.0.0.1".to_owned(),
            netplay_address: "127.0.0.1".to_owned(),
            netplay_stream_height: 720,
            netplay_stream_fps: 60,
            resolution_factor: 1,
            min_swap_interval: None,
            mlc_dir: None,
            update_dirs: Vec::new(),
            dlc_dirs: Vec::new(),
            skip_update_check: true,
            gamepad_window: false,
            multi_core: true,
            gpu_thread: true,
            volume: 100,
            mic_strength: 80,
            controller_motion: true,
            graphic_pack_dir: PathBuf::from("graphicPacks"),
            check_graphic_pack_updates: true,
            graphic_packs: wiiu_graphic_pack::PackSettings::new(),
            window_size: [1400, 640],
            status_bar: StatusBarItems::default(),
        }
    }
}

impl AppConfig {
    /// Default location: `shocora.toml` in the working directory.
    #[inline]
    pub fn default_path() -> PathBuf {
        PathBuf::from("shocora.toml")
    }

    /// Loads `path`, falling back to defaults when missing or invalid.
    pub fn load(path: &Path) -> Self {
        Self::read(path).unwrap_or_else(|error| {
            log::warn!("{error}; using defaults");
            Self::default()
        })
    }

    /// Reads `path`; a missing file means the defaults.
    ///
    /// # Errors
    /// Says what is wrong with a file that exists: it holds the user's settings, so it had
    /// better not be overwritten.
    pub fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// # Errors
    /// Fails if the file cannot be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    pub fn emulator_config(&self) -> wiiu_emu::Config {
        wiiu_emu::Config {
            save_dir: self.save_dir.clone(),
            fonts_dir: self.fonts_dir.clone(),
            swap_interval: self.swap_interval,
            resolution_factor: self.resolution_factor,
            min_swap_interval: self.min_swap_interval,
            mlc_dirs: self
                .mlc_dir
                .iter()
                .cloned()
                .chain(wiiu_title::update::default_mlc_dirs())
                .collect(),
            update_dirs: library_dirs(&self.update_dirs, AddOnKind::Update),
            dlc_dirs: library_dirs(&self.dlc_dirs, AddOnKind::Dlc),
            skip_update_check: self.skip_update_check,
            multi_core: self.multi_core,
            gpu_thread: self.gpu_thread,
            graphic_pack_dir: self.graphic_pack_dir.clone(),
            graphic_packs: self.graphic_packs.clone(),
            ..wiiu_emu::Config::default()
        }
    }
}

/// `dirs`, then the folder of this kind next to the exe.
fn library_dirs(dirs: &[PathBuf], kind: AddOnKind) -> Vec<PathBuf> {
    dirs.iter().cloned().chain(wiiu_title::update::default_library_dirs(kind)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let config = AppConfig {
            graphics_api: GraphicsApi::OpenGl,
            rom_dirs: vec![PathBuf::from("D:\\Roms")],
            netplay_host: "10.0.0.2".to_owned(),
            netplay_address: "10.0.0.1/8".to_owned(),
            graphic_packs: std::iter::once((
                "downloadedGraphicPacks/XCX/Graphics/rules.txt".to_owned(),
                wiiu_graphic_pack::PackSetting {
                    enabled: true,
                    presets: [
                        (String::new(), "2560x1440".to_owned()),
                        ("Mode".to_owned(), "A".to_owned()),
                    ]
                    .into_iter()
                    .collect(),
                },
            ))
            .collect(),
            status_bar: StatusBarItems { instructions: false, mic: false, ..Default::default() },
            ..AppConfig::default()
        };
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("graphics_api = \"opengl\""));
        assert!(text.contains("[status_bar]"));
        assert_eq!(toml::from_str::<AppConfig>(&text).unwrap(), config);
        // Missing fields fall back to defaults.
        assert_eq!(
            toml::from_str::<AppConfig>("graphics_api = \"vulkan\"").unwrap().save_dir,
            config.save_dir
        );
        // A status bar part missing from the file is shown.
        let partial = toml::from_str::<AppConfig>("[status_bar]\nfps = false").unwrap();
        assert!(!partial.status_bar.fps && partial.status_bar.title);
    }
}
