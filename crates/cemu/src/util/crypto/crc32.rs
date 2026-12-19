//! `src/util/crypto/crc32.cpp`: the reflected CRC-32 (0xEDB88320), computed with `crc32fast`.

/// `crc32_calc`: continues the CRC `c` over `data` (0 starts a new one).
pub fn crc32_calc(c: u32, data: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new_with_initial(c);
    h.update(data);
    h.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cemu's `CRCTest`
    #[test]
    fn matches_cemu() {
        let test_data: Vec<u8> = (0..89).collect();
        assert_eq!(crc32_calc(0, &test_data), 0x3fc61683);
        let first = crc32_calc(0, &test_data[..3]);
        assert_eq!(crc32_calc(first, &test_data[3..10]), crc32_calc(0, &test_data[..10]));
        // Cemu returns c unchanged for empty input
        assert_eq!(crc32_calc(0x1234, &[]), 0x1234);
    }
}
