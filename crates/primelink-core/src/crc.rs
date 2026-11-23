//! CRC-16/XMODEM (CCITT polynomial 0x1021, init 0x0000, no reflection, no final xor).
//! Used by the Prime for file and screenshot payloads.

const fn make_table() -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

static TABLE: [u16; 256] = make_table();

pub fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0u16, |crc, &b| TABLE[((crc >> 8) as u8 ^ b) as usize] ^ (crc << 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_reference() {
        // First entries of the table used by libhpcalcs.
        assert_eq!(&TABLE[..8], &[0x0000, 0x1021, 0x2042, 0x3063, 0x4084, 0x50a5, 0x60c6, 0x70e7]);
        assert_eq!(TABLE[255], 0x1ef0);
    }

    #[test]
    fn xmodem_check_value() {
        // Standard CRC-16/XMODEM check value.
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }
}
