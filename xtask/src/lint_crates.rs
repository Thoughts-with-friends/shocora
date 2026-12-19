//! `cargo xtask lint-crates`: the integer rule of `crates/` that clippy cannot check.
//!
//! Every `crates/*` lib denies `clippy::arithmetic_side_effects`, which catches `+ - * / %`
//! and their compound forms, but not the shift operators. This scans `crates/**/*.rs` for
//! `<<`, `>>`, `<<=` and `>>=` used as operators (with a space on both sides) outside comments
//! and string literals, and asks for `wrapping_shl` / `wrapping_shr` / `checked_*` instead.
use std::path::{Path, PathBuf};

/// Shift operators written with a space on both sides. `Vec<Vec<u8>>` has no space before
/// `>>`, so generics never match.
const SHIFTS: [&str; 4] = [" <<= ", " >>= ", " << ", " >> "];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// The code part of `line`: up to a `//` comment, with string literals blanked.
fn code_of(line: &str) -> String {
    let mut code = String::with_capacity(line.len());
    let mut in_string = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_string {
            if c == '\\' {
                chars.next();
            } else if c == '"' {
                in_string = false;
            }
            code.push(' ');
            continue;
        }
        if c == '"' {
            in_string = true;
            code.push(' ');
        } else if c == '/' && chars.peek() == Some(&'/') {
            break;
        } else {
            code.push(c);
        }
    }
    code
}

/// Lines of `text` that use a shift operator, as `(line number, line)`.
fn shift_lines(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let code = code_of(line);
            SHIFTS.iter().any(|op| code.contains(op))
        })
        .map(|(i, line)| (i + 1, line))
        .collect()
}

pub fn run() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    files.sort();
    let mut found = 0_usize;
    for file in &files {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        for (number, line) in shift_lines(&text) {
            println!("{}:{number}: {}", file.display(), line.trim());
            found += 1;
        }
    }
    if found == 0 {
        println!("lint-crates: {} files, no bare shift operators", files.len());
        Ok(())
    } else {
        Err(format!("lint-crates: {found} bare shift operators; use wrapping_shl/wrapping_shr"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_operators_not_generics_or_comments() {
        let text = "let a = x << 2;\nlet v: Vec<Vec<u8>> = x;\n// a >> b\nlet s = \"a >> b\";\nx >>= 1;";
        let lines: Vec<usize> = shift_lines(text).into_iter().map(|(n, _)| n).collect();
        assert_eq!(lines, [1, 5]);
    }
}
