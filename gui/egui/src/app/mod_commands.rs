//! The mod command window (F10): commands that enabled graphic packs offer the player.
//!
//! A pack that keeps a mailbox in its code cave can ship a `mod_commands.txt` next to its
//! `rules.txt`, and translations as `mod_commands.<language>.txt` (`.ja`, the language setting's code). The window
//! lists its commands; choosing one writes its words into the cave
//! of the named patch group, where the pack's code picks them up. The file:
//!
//! ```text
//! // A line starting with `//` is a comment; commenting out a command hides it.
//! // group: the patch group whose code cave holds the mailbox
//! group = TPHD_Spawner
//! // offset: byte offset of the mailbox in that cave
//! offset = 0
//! // label = words written from the offset on
//! Fado = 0x244, 0xFFFFFFFF
//! // Zelda's door = 0x33, 0xFFFFFFFF
//! ```
//!
//! A pack can also take a line of text with each command. The window then shows a text box;
//! sending a command first writes the text, encoded and NUL-terminated, at `text_offset`:
//!
//! ```text
//! // text_offset: byte offset of the text in the cave
//! text_offset = 0x14
//! // text_size: bytes there, the NUL included
//! text_size = 256
//! // text_encoding: an encoding label (WHATWG), UTF-8 if left out
//! text_encoding = shift_jis
//! // text_default: what the box starts with
//! text_default = Hello.
//! ```
use super::*;

/// One command of a pack: what the list shows and the words it writes.
#[derive(Debug, Clone)]
struct ModCommand {
    label: String,
    words: Vec<u32>,
    /// What the search looks in: the label and, for a translated file, the plain file's label
    /// for the same words, both [`normalize`]d.
    search: String,
}

/// The commands of one pack.
#[derive(Debug, Clone)]
struct ModCommands {
    pack: String,
    group: String,
    offset: u32,
    commands: Vec<ModCommand>,
    text: Option<TextField>,
}

/// A line of text a pack takes with its commands.
#[derive(Debug, Clone)]
struct TextField {
    offset: u32,
    size: u32,
    encoding: &'static encoding_rs::Encoding,
    /// What the box holds; starts as the file's `text_default`.
    value: String,
}

impl TextField {
    /// The words to write: the text in the field's encoding, NUL-terminated and padded to a
    /// word. `None` when a character has no code in the encoding or the text is too long.
    fn words(&self) -> Option<Vec<u32>> {
        let (bytes, _, unmappable) = self.encoding.encode(&self.value);
        if unmappable || bytes.len() >= self.size as usize {
            return None;
        }
        let mut bytes = bytes.into_owned();
        bytes.push(0);
        bytes.resize(bytes.len().div_ceil(4) * 4, 0);
        Some(
            bytes
                .chunks(4)
                .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
                .collect(),
        )
    }
}

/// The window's state while it is open.
#[derive(Debug, Default)]
pub(super) struct ModCommandWindow {
    packs: Vec<ModCommands>,
    filter: String,
    /// Pack and command chosen in the list.
    selected: Option<(usize, usize)>,
    message: String,
}

/// Folds text for searching: lower case, full-width ASCII to half width, hiragana to katakana,
/// so `ふぁど`, `ファド` and `either kana find the same entries.
fn normalize(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            // Full-width ASCII (！..～) and the ideographic space.
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            // Hiragana ぁ..ゖ and the iteration marks to katakana.
            '\u{3041}'..='\u{3096}' | '\u{309D}'..='\u{309E}' => {
                char::from_u32(c as u32 + 0x60).unwrap_or(c)
            }
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether every space-separated part of `query` (already normalized) is in `search`.
fn matches(search: &str, query: &str) -> bool {
    query.split_whitespace().all(|part| search.contains(part))
}

fn parse_number(text: &str) -> Option<u32> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse::<i64>().ok().map(|value| value as u32),
    }
}

/// Reads a `mod_commands.txt`; lines it cannot read are skipped.
fn parse_commands(pack: &str, text: &str) -> Option<ModCommands> {
    let mut group = None;
    let mut offset = 0;
    let mut commands = Vec::new();
    let (mut text_offset, mut text_size, mut encoding, mut default) =
        (None, 256, encoding_rs::UTF_8, String::new());
    for line in text.lines() {
        // A line starting with `//` is a comment; commenting out a command hides it.
        let line = line.trim();
        if line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "group" => group = Some(value.to_owned()),
            "offset" => offset = parse_number(value).unwrap_or(0),
            "text_offset" => text_offset = parse_number(value),
            "text_size" => text_size = parse_number(value).unwrap_or(text_size),
            "text_encoding" => {
                encoding = encoding_rs::Encoding::for_label(value.as_bytes()).unwrap_or(encoding);
            }
            "text_default" => default = value.to_owned(),
            _ => {
                let words: Option<Vec<u32>> = value.split(',').map(parse_number).collect();
                if let Some(words) = words.filter(|words| !words.is_empty()) {
                    let search = normalize(key);
                    commands.push(ModCommand { label: key.to_owned(), words, search });
                }
            }
        }
    }
    let text =
        text_offset.map(|offset| TextField { offset, size: text_size, encoding, value: default });
    Some(ModCommands { pack: pack.to_owned(), group: group?, offset, commands, text })
}

/// Adds the labels of `other` (the same commands in another language) to the search text of
/// the commands with the same words.
fn add_search_labels(commands: &mut ModCommands, other: &ModCommands) {
    let labels: std::collections::HashMap<&[u32], &str> =
        other.commands.iter().map(|c| (c.words.as_slice(), c.search.as_str())).collect();
    for command in &mut commands.commands {
        if let Some(label) = labels.get(command.words.as_slice()) {
            command.search.push('\n');
            command.search.push_str(label);
        }
    }
}

impl ModCommandWindow {
    /// Reads the command files of the enabled packs.
    fn load(
        dir: &std::path::Path,
        packs: &wiiu_graphic_pack::PackSettings,
        language: &str,
    ) -> Self {
        let mut window = Self::default();
        for (key, setting) in packs {
            if !setting.enabled {
                continue;
            }
            let rules = dir.join(key);
            let Some(folder) = rules.parent() else { continue };
            // `mod_commands.<language>.txt` (for example `.ja`) first, then the plain file.
            // The plain file's labels stay searchable next to the translated ones.
            let plain = std::fs::read_to_string(folder.join("mod_commands.txt")).ok();
            let localized =
                std::fs::read_to_string(folder.join(format!("mod_commands.{language}.txt"))).ok();
            let Some(text) = localized.as_ref().or(plain.as_ref()) else { continue };
            let name = folder.file_name().map(|n| n.to_string_lossy().into_owned());
            let Some(mut commands) = parse_commands(&name.unwrap_or_default(), text) else {
                continue;
            };
            if localized.is_some()
                && let Some(plain) = plain.as_deref().and_then(|text| parse_commands("", text))
            {
                add_search_labels(&mut commands, &plain);
            }
            window.packs.push(commands);
        }
        if window.packs.is_empty() {
            window.message = tr("mods.none").to_string();
        }
        window
    }
}

impl ShocoraApp {
    /// F10 opens and closes the window while a title runs.
    pub(super) fn mod_command_hotkey(&mut self, ctx: &egui::Context) {
        if self.title.is_none() || !ctx.input(|input| input.key_pressed(egui::Key::F10)) {
            return;
        }
        self.mod_commands = match self.mod_commands {
            Some(_) => None,
            None => Some(ModCommandWindow::load(
                &self.config.graphic_pack_dir,
                &self.config.graphic_packs,
                &self.config.language,
            )),
        };
    }

    pub(super) fn mod_command_window(&mut self, ctx: &egui::Context) {
        let Some(window) = &mut self.mod_commands else { return };
        let mut open = true;
        let mut send = None;
        egui::Window::new(tr("mods.title"))
            .open(&mut open)
            .default_size(egui::vec2(360.0, 480.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr("mods.filter"));
                    ui.text_edit_singleline(&mut window.filter);
                });
                let filter = normalize(&window.filter);
                let height = (ui.available_height() - 60.0).max(120.0);
                egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                    for (p, pack) in window.packs.iter_mut().enumerate() {
                        ui.strong(&pack.pack);
                        if let Some(text) = &mut pack.text {
                            ui.horizontal(|ui| {
                                ui.label(tr("mods.text"));
                                ui.text_edit_singleline(&mut text.value);
                            });
                        }
                        for (c, command) in pack.commands.iter().enumerate() {
                            if !matches(&command.search, &filter) {
                                continue;
                            }
                            let chosen = window.selected == Some((p, c));
                            let row = ui.selectable_label(chosen, &command.label);
                            if row.clicked() {
                                window.selected = Some((p, c));
                            }
                            if row.double_clicked() {
                                send = Some((p, c));
                            }
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let button = ui
                        .add_enabled(window.selected.is_some(), egui::Button::new(tr("mods.send")));
                    if button.clicked() {
                        send = window.selected;
                    }
                    ui.label(&window.message);
                });
            });
        if let Some((p, c)) = send {
            let pack = &window.packs[p];
            let command = &pack.commands[c];
            if let Some(text) = &pack.text {
                // The text goes first: the command's words are what the pack's code acts on.
                let Some(words) = text.words() else {
                    window.message = tr("mods.bad_text").to_string();
                    return;
                };
                self.console.send(ConsoleCommand::PatchCave {
                    group: pack.group.clone(),
                    offset: text.offset,
                    words,
                });
            }
            self.console.send(ConsoleCommand::PatchCave {
                group: pack.group.clone(),
                offset: pack.offset,
                words: command.words.clone(),
            });
            window.message = trf("mods.sent", &[("label", &command.label)]);
        }
        if !open {
            self.mod_commands = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_group_offset_and_commands() {
        let text = "// spawner\ngroup = G\noffset = 0x8\nFado = 0x244, 0xFFFFFFFF\nbad = x\n// Door = 0x33\nBomb = 546\n";
        let commands = parse_commands("pack", text).expect("has a group");
        assert_eq!(commands.group, "G");
        assert_eq!(commands.offset, 8);
        assert_eq!(commands.commands.len(), 2);
        assert_eq!(commands.commands[0].words, vec![0x244, 0xFFFF_FFFF]);
        assert_eq!(commands.commands[1].words, vec![546]);
    }

    #[test]
    fn search_folds_kana_width_and_case() {
        assert_eq!(normalize("ふぁど ＡＢＣ"), "ファド abc");
        let mut ja =
            parse_commands("p", "group = G\nファド (d_a_npc_aru) = 0x244\n").expect("group");
        let en = parse_commands("p", "group = G\nFado (d_a_npc_aru) = 0x244\n").expect("group");
        add_search_labels(&mut ja, &en);
        let search = &ja.commands[0].search;
        assert!(matches(search, &normalize("ふぁど")));
        assert!(matches(search, &normalize("fado")));
        assert!(matches(search, &normalize("npc ファド")));
        assert!(!matches(search, &normalize("ゴロン")));
    }

    #[test]
    fn text_is_encoded_and_terminated() {
        let text =
            "group = G\ntext_offset = 0x14\ntext_encoding = shift_jis\ntext_default = こんにちは\n";
        let commands = parse_commands("p", text).expect("group");
        let field = commands.text.expect("has a text field");
        assert_eq!(field.offset, 0x14);
        assert_eq!(field.words(), Some(vec![0x82B1_82F1, 0x82C9_82BF, 0x82CD_0000]));
        let ascii = TextField { value: "Hello.".into(), ..field.clone() };
        assert_eq!(ascii.words(), Some(vec![0x4865_6C6C, 0x6F2E_0000]));
        let too_long = TextField { size: 4, ..field };
        assert_eq!(too_long.words(), None);
    }

    #[test]
    fn needs_a_group() {
        assert!(parse_commands("pack", "Fado = 1\n").is_none());
    }
}
