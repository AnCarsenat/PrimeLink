//! Simulated calculator behind the `Transport` trait, for testing the CLI, GUI and FUSE mount
//! without hardware. It speaks the same protocol as `protocol.rs`, so it only proves that our
//! two sides agree with each other, not that the real calculator agrees.

use crate::crc::crc16;
use crate::error::Result;
use crate::files::{utf16le, FileType, PrimeFile};
use crate::packet::{with_header, HEADER_LEN, PAYLOAD_PER_REPORT};
use crate::protocol as p;
use crate::transport::Transport;
use std::collections::VecDeque;
use std::time::Duration;

pub struct FakeCalc {
    pub files: Vec<PrimeFile>,
    incoming: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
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
        Self { files, incoming: Vec::new(), outgoing: VecDeque::new() }
    }

    fn reply(&mut self, msg: &[u8]) {
        let mut seq = 0u8;
        for chunk in msg.chunks(PAYLOAD_PER_REPORT) {
            let mut r = vec![seq];
            r.extend_from_slice(chunk);
            if r.len() < 64 && chunk.len() == PAYLOAD_PER_REPORT {
                r.resize(64, 0);
            }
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
                let mut body = vec![0x00, 0x00];
                for s in ["PrimeLink fake calculator", "Software Version: 2.1.14730", "Hardware: D"] {
                    body.extend(utf16le(s));
                    body.extend([0, 0]);
                }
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
                if let Ok(Some(f)) = p::decode_file(msg) {
                    self.files.retain(|g| !(g.name == f.name && g.kind == f.kind));
                    self.files.push(f);
                }
                self.reply(&[0x01]);
            }
            _ => {} // set time, key, chat: no reply
        }
    }
}

impl Transport for FakeCalc {
    fn write_report(&mut self, data: &[u8]) -> Result<()> {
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

/// Minimal PNG encoder (stored deflate blocks), gradient test pattern.
fn test_png(w: u32, h: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((w * 3 + 1) * h) as usize);
    for y in 0..h {
        raw.push(0); // filter: none
        for x in 0..w {
            let border = x < 4 || y < 4 || x >= w - 4 || y >= h - 4;
            let (r, g, b) = if border { (40, 40, 40) } else { ((x * 255 / w) as u8, (y * 255 / h) as u8, 160) };
            raw.extend([r, g, b]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, blk) in blocks.iter().enumerate() {
        z.push(u8::from(i == blocks.len() - 1));
        let len = blk.len() as u16;
        z.extend(len.to_le_bytes());
        z.extend((!len).to_le_bytes());
        z.extend_from_slice(blk);
    }
    z.extend(adler32(&raw).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]); // 8-bit RGB
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    png
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend(crc32(&out[start..]).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Calculator, ScreenshotFormat};

    #[test]
    fn full_session_against_fake() {
        let mut c = Calculator::with_transport(Box::new(FakeCalc::new()));
        c.timeout = Duration::from_millis(100);
        assert_eq!(c.check_ready().unwrap(), vec![0x01]);
        assert!(c.info().unwrap().strings.iter().any(|s| s.contains("2.1.14730")));
        let png = c.screenshot(ScreenshotFormat::default()).unwrap();
        assert!(png.starts_with(b"\x89PNG"));

        let new = PrimeFile::from_text("NEWPROG", FileType::Program, &"x".repeat(500));
        c.push(&new).unwrap();
        assert_eq!(c.pull(FileType::Program, "NEWPROG").unwrap(), new);
        let all = c.backup(|_| {}).unwrap();
        assert_eq!(all.len(), 7);
        assert!(c.pull(FileType::Program, "MISSING").is_err());
    }
}
