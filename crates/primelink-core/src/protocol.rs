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

/// Signature at the start of the calculator's own object format (and of Connectivity Kit
/// exports: `.hpapp`, `.hpappprgm`, newer `.hpprgm`).
pub const OBJECT_MAGIC: [u8; 4] = [0x7c, 0x61, 0x8a, 0xb2];

/// Build an app object the way the calculator sends them (seen on a Prime G2): sections, each a
/// u32 big-endian length then the bytes: the app (`.hpapp` content), its note, its program.
/// Built-in apps carry `00 00` for an empty note or program. Extra app files (Python scripts,
/// icon) are not included: their encoding is unknown yet.
pub fn app_object(app: &[u8], note: Option<&[u8]>, program: Option<&[u8]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(app.len() + 16);
    for part in [app, note.unwrap_or(&[0, 0]), program.unwrap_or(&[0, 0])] {
        out.extend((part.len() as u32).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

/// Is this app data already in the calculator's sectioned form (vs. a bare `.hpapp` export)?
pub fn is_app_object(data: &[u8]) -> bool {
    data.len() >= 8 && data[4..8] == OBJECT_MAGIC && {
        let n = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        n + 4 <= data.len()
    }
}

pub fn encode_send_file(f: &PrimeFile) -> Result<Vec<u8>> {
    // A bare Connectivity Kit `.hpapp` is ignored by the calculator: wrap it.
    if f.kind == FileType::App && !is_app_object(&f.data) && f.data.starts_with(&OBJECT_MAGIC) {
        return encode_file_msg(CMD_FILE, f.kind, &f.name, &app_object(&f.data, None, None));
    }
    // Compiled programs share the Program type but are not text: send their bytes untouched.
    if !f.kind.is_text() || crate::naming::decode_text(&f.data).is_none() {
        return encode_file_msg(CMD_FILE, f.kind, &f.name, &f.data);
    }
    let mut data = f.data.as_slice();
    // Old firmware chokes on a UTF-16LE BOM.
    if data.starts_with(&[0xFF, 0xFE]) {
        data = &data[2..];
    }
    // Text must end with a UTF-16 NUL. Without it, a Prime G2 (firmware V2.060.650) stores
    // 12 extra bytes of leftover memory after the source, different on every read; the
    // original Prime added the NUL itself.
    let mut text = data.to_vec(); // even length: decode_text accepted it as UTF-16
    if !text.ends_with(&[0, 0]) {
        text.extend([0, 0]);
    }
    encode_file_msg(CMD_FILE, f.kind, &f.name, &text)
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

/// Fields decoded from the info (`FA`) reply.
///
/// Layout observed on a Prime (USB id 03f0:1541, 2015 hardware), body after the 6-byte header:
/// bytes 0..64 calculator name (UTF-16LE, NUL padded; empty when no name is set),
/// 64..76 unknown numbers, then NUL-separated ASCII strings: a version (`V0.050.640`) and the
/// serial number (`1AB23456C7`). Which component the version belongs to is not known yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoFields {
    pub name: Option<String>,
    pub version: Option<String>,
    pub serial: Option<String>,
}

pub fn decode_info(msg: &[u8]) -> InfoFields {
    let body = msg.get(HEADER_LEN..).unwrap_or_default();
    let name_bytes = &body[..body.len().min(64)];
    let name = from_utf16le(name_bytes).trim_end_matches('\0').trim().to_string();
    let ascii: Vec<String> = body
        .get(64..)
        .unwrap_or_default()
        .split(|&b| !(0x20..0x7F).contains(&b))
        .filter(|run| run.len() >= 4)
        .map(|run| String::from_utf8_lossy(run).into_owned())
        .collect();
    InfoFields {
        name: (!name.is_empty() && !name.chars().any(char::is_control)).then_some(name),
        version: ascii.first().cloned(),
        serial: ascii.get(1).cloned(),
    }
}

/// Human-readable lines for the info reply. The first line is a display name.
pub fn info_strings(msg: &[u8]) -> Vec<String> {
    let f = decode_info(msg);
    let mut out = vec![f.name.unwrap_or_else(|| "HP Prime".into())];
    if let Some(v) = f.version {
        out.push(format!("Version {v}"));
    }
    if let Some(s) = f.serial {
        out.push(format!("Serial {s}"));
    }
    out
}

/// Turn the calculator's screenshot PNG into an ordinary 8-bit RGB PNG.
///
/// Observed on a real Prime (03f0:1541):
/// - 16-bit formats (`08`, `0A`) are labelled 16-bit grayscale, but each sample is really a
///   little-endian RGB555 pixel.
/// - 4-bit formats (`09`, `0B`) are paletted, with red and blue swapped in the palette.
///
/// Other PNGs are returned unchanged.
pub fn fix_screenshot_png(png_bytes: &[u8]) -> Result<Vec<u8>> {
    let bad = |e: &dyn std::fmt::Display| Error::Protocol(format!("screenshot PNG: {e}"));
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    // Expand palettes to RGB; keep 16-bit samples as they are.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| bad(&e))?;
    let info = reader.info();
    let (w, h) = (info.width, info.height);
    let (color, depth) = (info.color_type, info.bit_depth);
    let mut buf = vec![0; reader.output_buffer_size().ok_or_else(|| bad(&"image too large"))?];
    let frame = reader.next_frame(&mut buf).map_err(|e| bad(&e))?;
    let data = &buf[..frame.buffer_size()];

    let rgb: Vec<u8> = match (color, depth) {
        (png::ColorType::Grayscale, png::BitDepth::Sixteen) => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|px| {
                // PNG stores samples big-endian; the calculator wrote the pixel little-endian.
                let v = u16::from_le_bytes(*px);
                let c = |shift: u16| (((v >> shift) & 31) as u32 * 255 / 31) as u8;
                [c(10), c(5), c(0)]
            })
            .collect(),
        (png::ColorType::Indexed, _) => {
            // After EXPAND the frame is RGB (or RGBA with transparency): swap red and blue.
            let ch = frame.color_type.samples();
            data.chunks_exact(ch).flat_map(|p| [p[2], p[1], p[0]]).collect()
        }
        _ => return Ok(png_bytes.to_vec()),
    };
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| bad(&e))?;
        wr.write_image_data(&rgb).map_err(|e| bad(&e))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_file_layout() {
        let f = PrimeFile::from_text("AB", FileType::Program, "X");
        let m = encode_send_file(&f).unwrap();
        // header: size = type + namelen + crc(2) + name(4) + "X\0" (4)
        assert_eq!(&m[..6], &[0xF7, 0x01, 0, 0, 0, 4 + 4 + 4]);
        assert_eq!(m[6], 0x06);
        assert_eq!(m[7], 4);
        assert_eq!(&m[10..14], &[b'A', 0, b'B', 0]);
        // Text is NUL-terminated.
        assert_eq!(&m[14..], &[b'X', 0, 0, 0]);
        // CRC over the first `size` bytes with the crc field zeroed
        let size = m.len() - 6;
        let mut z = m.clone();
        z[8] = 0;
        z[9] = 0;
        assert_eq!(u16::from_le_bytes([m[8], m[9]]), crc16(&z[..size]));
    }

    #[test]
    fn file_roundtrip() {
        let f = PrimeFile::from_text("Hello", FileType::Note, "some note text");
        let m = encode_send_file(&f).unwrap();
        let back = decode_file(m).unwrap().unwrap();
        assert_eq!((back.name.as_str(), back.kind, back.text()), (f.name.as_str(), f.kind, f.text()));
        assert!(back.crc_ok);
    }

    #[test]
    fn app_objects() {
        // Shape of the G2's own `&Python` app: [180][body][2][61 00][2][00 00].
        let body: Vec<u8> = OBJECT_MAGIC.iter().copied().chain(std::iter::repeat_n(0xAB, 176)).collect();
        let obj = app_object(&body, Some(&[0x61, 0x00]), None);
        assert_eq!(&obj[..4], &[0, 0, 0, 180]);
        assert_eq!(&obj[obj.len() - 12..], &[0, 0, 0, 2, 0x61, 0, 0, 0, 0, 2, 0, 0]);
        assert_eq!(obj.len(), body.len() + 16);
        assert!(is_app_object(&obj));
        assert!(!is_app_object(&body));
        // A bare export is wrapped when sent; an app object is sent as-is.
        let bare = PrimeFile::new("A", FileType::App, body.clone());
        let m = encode_send_file(&bare).unwrap();
        assert_eq!(&m[12..16], &[0, 0, 0, 180]);
        let wrapped = PrimeFile::new("A", FileType::App, obj.clone());
        assert_eq!(&encode_send_file(&wrapped).unwrap()[12..], &obj[..]);
    }

    #[test]
    fn text_nul_terminated_once() {
        let mut f = PrimeFile::from_text("P", FileType::Program, "AB");
        let once = encode_send_file(&f).unwrap();
        f.data.extend([0, 0]);
        assert_eq!(encode_send_file(&f).unwrap(), once, "existing terminator not doubled");
        // Binary objects are sent untouched.
        let elf = vec![0x7F, b'E', b'L', b'F', 0x01, 0x01, 0x01, 0x00, 0x00];
        let bin = PrimeFile::new("R", FileType::Program, elf.clone());
        let m = encode_send_file(&bin).unwrap();
        assert_eq!(&m[m.len() - elf.len()..], &elf[..]);
    }

    #[test]
    fn bom_is_stripped() {
        let mut f = PrimeFile::from_text("P", FileType::Program, "A");
        f.data.splice(0..0, [0xFF, 0xFE]);
        let m = encode_send_file(&f).unwrap();
        assert_eq!(&m[m.len() - 4..], &[b'A', 0, 0, 0]);
        assert_eq!(&m[12..14], &[b'A', 0], "BOM removed");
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
    fn info_layout_from_real_calculator() {
        // Reply captured from a real Prime (03f0:1541).
        let raw: Vec<u8> = (0..114)
            .map(|i| match i {
                0 => 0xfa,
                1 => 0x01,
                5 => 0x6c,
                71 => 0x10,
                74 => 0x18,
                75 => 0x20,
                76 => 0x06,
                77 => 0x37,
                78 => 0x29,
                79 => 0x36,
                _ => 0,
            })
            .collect();
        let mut raw = raw;
        raw[82..92].copy_from_slice(b"V0.050.640");
        raw[98..108].copy_from_slice(b"1AB23456C7");
        let f = decode_info(&raw);
        assert_eq!(f, InfoFields { name: None, version: Some("V0.050.640".into()), serial: Some("1AB23456C7".into()) });
        assert_eq!(info_strings(&raw), vec!["HP Prime", "Version V0.050.640", "Serial 1AB23456C7"]);
        // With a name set.
        raw[6..14].copy_from_slice(&utf16le("Ana!"));
        assert_eq!(decode_info(&raw).name.as_deref(), Some("Ana!"));
    }

    #[test]
    fn screenshot_rgb555_is_converted() {
        // 2x1 grayscale-16 PNG holding LE RGB555 pixels: white (0x7fff) and pure red (0x7c00).
        let mut src = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src, 2, 1);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Sixteen);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0xff, 0x7f, 0x00, 0x7c]).unwrap();
        }
        let out = fix_screenshot_png(&src).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(&out)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[..6], &[255, 255, 255, 255, 0, 0]);
    }

    #[test]
    fn screenshot_palette_red_blue_swapped() {
        // 1x1 paletted PNG whose palette entry is stored as (B, G, R) = (200, 10, 50).
        let mut src = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src, 1, 1);
            enc.set_color(png::ColorType::Indexed);
            enc.set_depth(png::BitDepth::Four);
            enc.set_palette(vec![200, 10, 50]);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[0x00]).unwrap();
        }
        let out = fix_screenshot_png(&src).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(&out)).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[..3], &[50, 10, 200]);
    }
}
