//! Command IDs and pure encode/decode functions (no I/O, unit-testable).

use crate::crc::crc16;
use crate::error::{Error, Result};
use crate::files::{from_utf16le, utf16le, FileType, PrimeFile};
use crate::packet::{with_header, HEADER_LEN};

pub const CMD_CHECK_READY: u8 = 0xFF;
pub const CMD_GET_INFO: u8 = 0xFA;
pub const CMD_SCREENSHOT: u8 = 0xFC;
pub const CMD_BACKUP: u8 = 0xF9;
pub const CMD_REQ_FILE: u8 = 0xF8;
pub const CMD_FILE: u8 = 0xF7;
pub const CMD_CHAT: u8 = 0xF2;
pub const CMD_KEY: u8 = 0xEC;
pub const CMD_SET_TIME: u8 = 0xE7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScreenshotFormat {
    /// 320x240, 16 bpp PNG.
    #[default]
    Png320x240x16 = 8,
    Png320x240x4 = 9,
    Png160x120x16 = 10,
    Png160x120x4 = 11,
}

pub fn encode_simple(cmd: u8) -> Vec<u8> {
    vec![cmd]
}

pub fn encode_screenshot(fmt: ScreenshotFormat) -> Vec<u8> {
    vec![CMD_SCREENSHOT, fmt as u8]
}

/// Decode screenshot reply. Returns the PNG bytes.
///
/// Layout: `FC 01 size(4) crc(2, BE) fmt FF FF FF FF png...`.
/// CRC covers everything from offset 6 with the CRC bytes zeroed.
pub fn decode_screenshot(mut msg: Vec<u8>, fmt: ScreenshotFormat) -> Result<Vec<u8>> {
    if msg.len() <= 13 {
        return Err(Error::Protocol(format!("screenshot reply too short ({} bytes)", msg.len())));
    }
    let embedded = u16::from_be_bytes([msg[6], msg[7]]);
    msg[6] = 0;
    msg[7] = 0;
    let computed = crc16(&msg[6..]);
    if computed != embedded {
        return Err(Error::Crc { expected: embedded, got: computed });
    }
    if msg[8] != fmt as u8 || msg[9..13] != [0xFF; 4] {
        log::warn!("unexpected screenshot marker {:02x?}", &msg[8..13]);
    }
    Ok(msg.split_off(13))
}

/// File-carrying message (`F7` send, `F8` request):
/// `cmd 01 size(4 BE) type namelen crc(2 LE) name(UTF-16LE) data`.
/// `size` counts the bytes after the 6-byte header. The CRC covers the first `size` bytes
/// of the whole message (so the *last* 6 bytes are excluded, as observed by libhpcalcs).
fn encode_file_msg(cmd: u8, kind: FileType, name: &str, data: &[u8]) -> Result<Vec<u8>> {
    let name = utf16le(name);
    let namelen = u8::try_from(name.len()).map_err(|_| Error::File("name too long".into()))?;
    let mut body = Vec::with_capacity(4 + name.len() + data.len());
    body.push(kind.to_byte());
    body.push(namelen);
    body.extend_from_slice(&[0, 0]);
    body.extend_from_slice(&name);
    body.extend_from_slice(data);
    let mut msg = with_header(cmd, &body);
    let size = body.len();
    let crc = crc16(&msg[..size]);
    msg[8..10].copy_from_slice(&crc.to_le_bytes());
    Ok(msg)
}

pub fn encode_send_file(f: &PrimeFile) -> Result<Vec<u8>> {
    let mut data = f.data.as_slice();
    // Old firmware chokes on a UTF-16LE BOM.
    if f.kind.is_text() && data.starts_with(&[0xFF, 0xFE]) {
        data = &data[2..];
    }
    encode_file_msg(CMD_FILE, f.kind, &f.name, data)
}

pub fn encode_request_file(kind: FileType, name: &str) -> Result<Vec<u8>> {
    encode_file_msg(CMD_REQ_FILE, kind, name, &[])
}

/// Decode an `F7` file message coming from the calculator.
/// Returns `None` for the end-of-transfer marker (a short `F9` message).
pub fn decode_file(mut msg: Vec<u8>) -> Result<Option<PrimeFile>> {
    if msg.len() < 11 {
        if msg.first() == Some(&CMD_BACKUP) || msg.len() <= HEADER_LEN {
            return Ok(None);
        }
        return Err(Error::Protocol(format!("file message too short ({} bytes)", msg.len())));
    }
    let embedded = u16::from_le_bytes([msg[8], msg[9]]);
    msg[8] = 0;
    msg[9] = 0;
    let computed = crc16(&msg[..msg.len() - HEADER_LEN]);
    let kind = FileType::from_byte(msg[6]);
    let namelen = msg[7] as usize;
    if 10 + namelen > msg.len() {
        return Err(Error::Protocol("name length past end of message".into()));
    }
    let name = from_utf16le(&msg[10..10 + namelen]);
    let data = msg[10 + namelen..].to_vec();
    if computed != embedded {
        log::warn!("CRC mismatch on '{name}': embedded {embedded:04X}, computed {computed:04X}");
    }
    Ok(Some(PrimeFile { name, kind, data, crc_ok: computed == embedded }))
}

pub fn encode_key(code: u8) -> Vec<u8> {
    with_header(CMD_KEY, &[code])
}

pub fn encode_chat(text: &str) -> Vec<u8> {
    with_header(CMD_CHAT, &utf16le(text))
}

/// Local date/time to set on the calculator.
#[derive(Debug, Clone, Copy)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

pub fn encode_set_time(t: DateTime) -> Vec<u8> {
    // Meaning of the first 4 bytes unknown; values copied from the official kit (via libhpcalcs).
    let body = [
        0x00,
        0x00,
        0x54,
        0x1E,
        t.year.saturating_sub(2000) as u8,
        t.month,
        t.day,
        t.hour,
        t.minute,
        t.second,
    ];
    with_header(CMD_SET_TIME, &body)
}

/// Pull readable UTF-16LE strings out of the (undocumented) info reply.
pub fn info_strings(msg: &[u8]) -> Vec<String> {
    let body = msg.get(HEADER_LEN..).unwrap_or_default();
    let mut out = Vec::new();
    for start in 0..2 {
        let mut cur = String::new();
        for c in body[start.min(body.len())..].as_chunks::<2>().0 {
            let u = u16::from_le_bytes([c[0], c[1]]);
            match char::from_u32(u as u32) {
                // Restrict to Latin scripts: binary fields otherwise decode as CJK.
                Some(ch) if !ch.is_control() && u != 0 && u < 0x0250 => cur.push(ch),
                _ => {
                    if cur.chars().count() >= 3 {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                }
            }
        }
        if cur.chars().count() >= 3 {
            out.push(cur);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_file_layout() {
        let f = PrimeFile::from_text("AB", FileType::Program, "X");
        let m = encode_send_file(&f).unwrap();
        // header
        assert_eq!(&m[..6], &[0xF7, 0x01, 0, 0, 0, 4 + 4 + 2]);
        assert_eq!(m[6], 0x06);
        assert_eq!(m[7], 4);
        assert_eq!(&m[10..14], &[b'A', 0, b'B', 0]);
        assert_eq!(&m[14..], &[b'X', 0]);
        // CRC over first `size` bytes with crc field zeroed
        let mut z = m.clone();
        z[8] = 0;
        z[9] = 0;
        assert_eq!(u16::from_le_bytes([m[8], m[9]]), crc16(&z[..10]));
    }

    #[test]
    fn file_roundtrip() {
        let f = PrimeFile::from_text("Hello", FileType::Note, "some note text");
        let m = encode_send_file(&f).unwrap();
        let back = decode_file(m).unwrap().unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn bom_is_stripped() {
        let mut f = PrimeFile::from_text("P", FileType::Program, "A");
        f.data.splice(0..0, [0xFF, 0xFE]);
        let m = encode_send_file(&f).unwrap();
        assert_eq!(&m[m.len() - 2..], &[b'A', 0]);
    }

    #[test]
    fn end_marker() {
        assert!(decode_file(vec![0xF9, 0x01, 0, 0, 0, 0]).unwrap().is_none());
    }

    #[test]
    fn screenshot_decode() {
        let png = b"\x89PNG fake".to_vec();
        let mut m = vec![0xFC, 0x01, 0, 0, 0, 0, 0, 0, 8, 0xFF, 0xFF, 0xFF, 0xFF];
        m.extend_from_slice(&png);
        let size = (m.len() - 6) as u32;
        m[2..6].copy_from_slice(&size.to_be_bytes());
        let crc = crc16(&m[6..]);
        m[6..8].copy_from_slice(&crc.to_be_bytes());
        assert_eq!(decode_screenshot(m, ScreenshotFormat::Png320x240x16).unwrap(), png);
    }

    #[test]
    fn info_string_extraction() {
        let mut m = vec![0xFA, 1, 0, 0, 0, 0, 0x12, 0x34];
        m.extend(utf16le("HP Prime"));
        m.extend([0, 0]);
        m.extend(utf16le("2.1.14730"));
        assert!(info_strings(&m).contains(&"HP Prime".to_string()));
        assert!(info_strings(&m).contains(&"2.1.14730".to_string()));
    }
}
