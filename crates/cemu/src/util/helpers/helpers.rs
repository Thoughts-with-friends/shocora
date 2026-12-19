//! Port of `ConvertString` from `src/util/helpers/helpers.h`.
//!
//! `std::from_chars` reads the longest valid prefix and fails only when there is none; an empty
//! string or a failure gives `T{}`.

/// `ltrim`: drops leading whitespace
fn ltrim(s: &str) -> &str {
    s.trim_start()
}

/// The longest prefix of `s` that matches `pred` char by char.
fn prefix(s: &str, mut pred: impl FnMut(usize, char) -> bool) -> &str {
    let end = s.char_indices().find(|&(i, c)| !pred(i, c)).map_or(s.len(), |(i, _)| i);
    s.get(..end).unwrap_or("")
}

/// `ConvertString<bool>`
pub fn ConvertString_bool(s: &str) -> bool {
    let s = ltrim(s);
    s == "1" || s.eq_ignore_ascii_case("true")
}

/// `ConvertString<float>` (`std::from_chars` general format)
pub fn ConvertString_f32(s: &str) -> f32 {
    let s = ltrim(s).trim_start_matches('+');
    // [-]digits[.digits][(e|E)[+-]digits]
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i = i.wrapping_add(1);
        }
        *i != start
    };
    let mut any = digits(&mut i);
    if b.get(i) == Some(&b'.') {
        let mut j = i.wrapping_add(1);
        if digits(&mut j) || any {
            any = true;
            i = j;
        }
    }
    if !any {
        return 0.0;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i.wrapping_add(1);
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j = j.wrapping_add(1);
        }
        if digits(&mut j) {
            i = j;
        }
    }
    s.get(..i).and_then(|p| p.parse().ok()).unwrap_or(0.0)
}

/// `ConvertString<T>(str, base)` for unsigned `T` (Cemu negates a leading `-` for base 16;
/// `from_chars` rejects `-` for unsigned base 10)
fn convert_unsigned(s: &str, base: u32) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let s = ltrim(s);
    if base == 16 {
        let neg = s.starts_with('-');
        let body = if neg { s.get(1..).unwrap_or("") } else { s };
        let body = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")).unwrap_or(body);
        let digits = prefix(body, |_, c| c.is_ascii_hexdigit());
        let v = u64::from_str_radix(digits, 16).ok()?;
        return Some(if neg { v.wrapping_neg() } else { v });
    }
    let digits = prefix(s, |_, c| c.is_ascii_digit());
    digits.parse().ok()
}

/// `ConvertString<uint64>`
pub fn ConvertString_u64(s: &str) -> u64 {
    let t = ltrim(s);
    let body = t.strip_prefix('-').unwrap_or(t);
    let hex = body.len() >= 2
        && body.starts_with('0')
        && matches!(body.as_bytes().get(1), Some(b'x' | b'X'));
    convert_unsigned(s, if hex { 16 } else { 10 }).unwrap_or(0)
}

/// `ConvertString<uint32>`
pub fn ConvertString_u32(s: &str) -> u32 {
    // from_chars into uint32 fails on overflow -> 0
    u32::try_from(ConvertString_u64(s)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_chars_prefixes() {
        assert_eq!(ConvertString_f32("0.15").to_bits(), 0.15_f32.to_bits());
        assert_eq!(ConvertString_f32(" +1e2x").to_bits(), 100.0_f32.to_bits());
        assert_eq!(ConvertString_f32("abc").to_bits(), 0.0_f32.to_bits());
        assert_eq!(ConvertString_u64("43"), 43);
        assert_eq!(ConvertString_u64("0x10"), 16);
        assert_eq!(ConvertString_u64("12ab"), 12);
        assert!(ConvertString_bool("TRUE"));
        assert!(!ConvertString_bool("0"));
    }
}
