#![no_std]

// Reflected Castagnoli polynomial. Build the 1 KiB table at compile time so
// all guest architectures use the same code without CPU feature probing.
static TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < table.len() {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ (0x82f6_3b78 & (value & 1).wrapping_neg());
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
};

/// Updates the uncomplemented state. Start with `!0` and complement once
/// after the final chunk, including any padding covered by the record.
pub fn update(mut state: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        state = (state >> 8) ^ TABLE[((state as u8) ^ byte) as usize];
    }
    state
}

pub fn crc32c(bytes: &[u8]) -> u32 {
    !update(!0, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn castagnoli_check_value_is_independent_of_chunking() {
        let input = b"123456789";
        assert_eq!(crc32c(b""), 0);
        assert_eq!(crc32c(input), 0xe306_9283);
        for (left, right) in (0..=input.len()).map(|i| input.split_at(i)) {
            assert_eq!(!update(update(!0, left), right), 0xe306_9283);
        }
    }
}
