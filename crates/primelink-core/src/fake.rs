//! Simulated calculator behind the `Transport` trait, for testing the CLI, GUI and FUSE mount
//! without hardware. It speaks the same protocol as `protocol.rs`, so it only proves that our
//! two sides agree with each other, not that the real calculator agrees.

use crate::crc::crc16;
use crate::error::Result;
use crate::files::{utf16le, FileType, PrimeFile};
use crate::packet::{with_header, HEADER_LEN};
use crate::protocol as p;
use crate::transport::Transport;
use std::collections::VecDeque;
use std::time::Duration;

pub struct FakeCalc {
    pub files: Vec<PrimeFile>,
    incoming: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
    report_size: usize,
}

impl Default for FakeCalc {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeCalc {
    pub fn new() -> Self {
        let files = vec![
            PrimeFile::from_text(
                "HELLO",
                FileType::Program,
                "EXPORT HELLO()\nBEGIN\n  PRINT(\"Hello from PrimeLink\");\nEND;\n",
            ),
            PrimeFile::from_text("QUADRATIC", FileType::Program, "EXPORT QUADRATIC(a,b,c)\nBEGIN\n  RETURN {(-b+√(b²-4*a*c))/(2*a),(-b-√(b²-4*a*c))/(2*a)};\nEND;\n"),
            PrimeFile::from_text("Todo", FileType::Note, "Revise derivatives\nFinish NSI project"),
            PrimeFile::new("L1", FileType::List, vec![1, 2, 3, 4]),
            // Stand-in for a compiled program on a jailbroken calculator (not valid UTF-16 text).
            PrimeFile::new("ROCKET", FileType::Program, vec![0x7F, b'E', b'L', b'F', 0x01, 0x01, 0x01, 0x00, 0x00]),
            PrimeFile::new("calc.settings", FileType::Settings, vec![0; 16]),
        ];
        Self { files, incoming: Vec::new(), outgoing: VecDeque::new(), report_size: crate::transport::REPORT_SIZE }
    }

    /// A fake calculator holding nothing (e.g. a clone target).
    pub fn empty() -> Self {
        Self { files: Vec::new(), ..Self::new() }
    }

    /// Simulate a G2 (1024-byte reports) or any other report size.
    pub fn with_report_size(mut self, size: usize) -> Self {
        self.report_size = size;
        self
    }

    fn reply(&mut self, msg: &[u8]) {
        let mut seq = 0u8;
        for chunk in msg.chunks(self.report_size - 1) {
            let mut r = vec![seq];
            r.extend_from_slice(chunk);
            self.outgoing.push_back(r);
            seq = if seq >= 0xFE { 0 } else { seq + 1 };
        }
    }

    /// Is `incoming` a complete message?
    fn complete(&self) -> bool {
        let m = &self.incoming;
        match m.first() {
            None => false,
            Some(&(p::CMD_CHECK_READY | p::CMD_GET_INFO | p::CMD_BACKUP | p::CMD_SCREENSHOT)) => true,
            Some(_) if m.len() >= HEADER_LEN => {
                let size = u32::from_be_bytes([m[2], m[3], m[4], m[5]]) as usize;
                m.len() >= size + HEADER_LEN
            }
            _ => false,
        }
    }

    fn handle(&mut self) {
        let msg = std::mem::take(&mut self.incoming);
        match msg[0] {
            p::CMD_CHECK_READY => self.reply(&[0x01]),
            p::CMD_GET_INFO => {
                // Same layout as a real Prime: 64-byte UTF-16 name, 12 unknown bytes, then
                // NUL-padded ASCII version and serial.
                let mut body = vec![0u8; 108];
                let name = utf16le("Fake Prime");
                body[..name.len()].copy_from_slice(&name);
                body[64..76].copy_from_slice(&[0x00, 0x10, 0, 0, 0x18, 0x20, 0x06, 0x37, 0x29, 0x36, 0, 0]);
                body[76..86].copy_from_slice(b"V0.050.640");
                body[92..102].copy_from_slice(b"FAKE000001");
                self.reply(&with_header(p::CMD_GET_INFO, &body));
            }
            p::CMD_SCREENSHOT => {
                let fmt = msg.get(1).copied().unwrap_or(8);
                let (w, h) = if fmt >= 10 { (160, 120) } else { (320, 240) };
                let mut body = vec![0, 0, fmt, 0xFF, 0xFF, 0xFF, 0xFF];
                body.extend(test_png(w, h));
                let mut m = with_header(p::CMD_SCREENSHOT, &body);
                let crc = crc16(&m[6..]);
                m[6..8].copy_from_slice(&crc.to_be_bytes());
                self.reply(&m);
            }
            p::CMD_BACKUP => {
                for f in self.files.clone() {
                    self.reply(&p::encode_send_file(&f).expect("fake file"));
                }
                self.reply(&with_header(p::CMD_BACKUP, &[]));
            }
            p::CMD_REQ_FILE => {
                let req = p::decode_file(msg.clone()).ok().flatten();
                let found = req.and_then(|r| self.files.iter().find(|f| f.name == r.name && f.kind == r.kind).cloned());
                match found {
                    Some(f) => self.reply(&p::encode_send_file(&f).expect("fake file")),
                    None => self.reply(&with_header(p::CMD_BACKUP, &[])),
                }
            }
            p::CMD_FILE => {
                if let Ok(Some(mut f)) = p::decode_file(msg) {
                    // Like the original Prime: text gets a trailing UTF-16 NUL (if missing), and no reply.
                    if f.kind.is_text() && !f.data.ends_with(&[0, 0]) {
                        f.data.extend([0, 0]);
                    }
                    self.files.retain(|g| !(g.name == f.name && g.kind == f.kind));
                    self.files.push(f);
                }
            }
            _ => {} // set time, key, chat: no reply
        }
    }
}

impl Transport for FakeCalc {
    fn report_size(&self) -> usize {
        self.report_size
    }

    fn write_report(&mut self, data: &[u8]) -> Result<()> {
        assert!(data.len() <= self.report_size, "report larger than the device's report size");
        if data.first() == Some(&0) {
            self.incoming.clear(); // seq 0 starts a new message
        }
        self.incoming.extend_from_slice(&data[1..]);
        if self.complete() {
            self.handle();
        }
        Ok(())
    }

    fn read_report(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let r = self.outgoing.pop_front();
        if r.is_none() {
            // Behave like a real quiet device instead of spinning.
            std::thread::sleep(timeout.min(Duration::from_millis(50)));
        }
        Ok(r)
    }
}

/// Test pattern in the real calculator's format: a 16-bit grayscale PNG whose samples are
/// little-endian RGB555 pixels.
fn test_png(w: u32, h: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((w * h * 2) as usize);
    for y in 0..h {
        for x in 0..w {
            let border = x < 4 || y < 4 || x >= w - 4 || y >= h - 4;
            let (r, g, b) = if border { (5, 5, 5) } else { (x * 31 / w, y * 31 / h, 20) };
            let v = ((r << 10) | (g << 5) | b) as u16;
            data.extend(v.to_le_bytes());
        }
    }
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Grayscale);
    enc.set_depth(png::BitDepth::Sixteen);
    let mut wr = enc.write_header().expect("png header");
    wr.write_image_data(&data).expect("png data");
    drop(wr);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Calculator, ScreenshotFormat};

    #[test]
    fn full_session_against_fake() {
        session(FakeCalc::new());
    }

    #[test]
    fn full_session_with_g2_report_size() {
        session(FakeCalc::new().with_report_size(crate::transport::REPORT_SIZE_G2));
    }

    fn session(fake: FakeCalc) {
        let mut c = Calculator::with_transport(Box::new(fake));
        c.timeout = Duration::from_millis(100);
        assert_eq!(c.check_ready().unwrap(), vec![0x01]);
        let info = c.info().unwrap();
        assert_eq!(info.fields.name.as_deref(), Some("Fake Prime"));
        assert_eq!(info.fields.version.as_deref(), Some("V0.050.640"));
        let png_bytes = c.screenshot(ScreenshotFormat::default()).unwrap();
        // Converted to 8-bit RGB.
        let r = png::Decoder::new(std::io::Cursor::new(&png_bytes)).read_info().unwrap();
        assert_eq!((r.info().color_type, r.info().bit_depth), (png::ColorType::Rgb, png::BitDepth::Eight));

        let new = PrimeFile::from_text("NEWPROG", FileType::Program, &"x".repeat(500));
        c.push_verified(&new).unwrap();
        let back = c.pull(FileType::Program, "NEWPROG").unwrap();
        assert_eq!(back.text(), new.text());
        let all = c.backup(|_| {}).unwrap();
        assert_eq!(all.len(), 7);
        assert!(c.pull(FileType::Program, "MISSING").is_err());
    }
}
