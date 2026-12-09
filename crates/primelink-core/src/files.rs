//! Calculator object types and on-disk file naming.

use crate::error::Result;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileType {
    Settings,
    App,
    List,
    Matrix,
    Note,
    Program,
    AppNote,
    AppProgram,
    Complex,
    Real,
    TestModeConfig,
    Unknown(u8),
}

impl FileType {
    pub fn from_byte(b: u8) -> Self {
        use FileType::*;
        match b {
            0x00 => Settings,
            0x02 => App,
            0x03 => List,
            0x04 => Matrix,
            0x05 => Note,
            0x06 => Program,
            0x07 => AppNote,
            0x08 => AppProgram,
            0x09 => Complex,
            0x0A => Real,
            0x0B => TestModeConfig,
            other => Unknown(other),
        }
    }

    pub fn to_byte(self) -> u8 {
        use FileType::*;
        match self {
            Settings => 0x00,
            App => 0x02,
            List => 0x03,
            Matrix => 0x04,
            Note => 0x05,
            Program => 0x06,
            AppNote => 0x07,
            AppProgram => 0x08,
            Complex => 0x09,
            Real => 0x0A,
            TestModeConfig => 0x0B,
            Unknown(b) => b,
        }
    }

    /// File extension used on disk (without the dot). Empty for types whose name already
    /// contains the extension (settings, test mode config).
    pub fn extension(self) -> &'static str {
        use FileType::*;
        match self {
            Settings | TestModeConfig => "",
            App => "hpapp",
            List => "hplist",
            Matrix => "hpmatrix",
            Note => "hpnote",
            Program => "hpprgm",
            AppNote => "hpappnote",
            AppProgram => "hpappprgm",
            Complex => "hpcomplex",
            Real => "hpreal",
            Unknown(_) => "bin",
        }
    }

    pub fn label(self) -> &'static str {
        use FileType::*;
        match self {
            Settings => "Settings",
            App => "Application",
            List => "List",
            Matrix => "Matrix",
            Note => "Note",
            Program => "Program",
            AppNote => "App note",
            AppProgram => "App program",
            Complex => "Complex",
            Real => "Real",
            TestModeConfig => "Exam mode config",
            Unknown(_) => "Unknown",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim_start_matches('.').to_ascii_lowercase();
        use FileType::*;
        Some(match s.as_str() {
            "prgm" | "program" | "hpprgm" => Program,
            "note" | "hpnote" => Note,
            "app" | "hpapp" => App,
            "list" | "hplist" => List,
            "matrix" | "hpmatrix" => Matrix,
            "appnote" | "hpappnote" => AppNote,
            "appprgm" | "hpappprgm" => AppProgram,
            "complex" | "hpcomplex" => Complex,
            "real" | "hpreal" => Real,
            "settings" => Settings,
            _ => return None,
        })
    }

    /// Types whose payload is UTF-16LE text.
    pub fn is_text(self) -> bool {
        matches!(self, FileType::Program | FileType::Note | FileType::AppProgram | FileType::AppNote)
    }
}

/// One object stored on the calculator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimeFile {
    pub name: String,
    pub kind: FileType,
    pub data: Vec<u8>,
    /// Set when the received CRC did not match.
    pub crc_ok: bool,
}

impl PrimeFile {
    pub fn new(name: impl Into<String>, kind: FileType, data: Vec<u8>) -> Self {
        Self { name: name.into(), kind, data, crc_ok: true }
    }

    /// Program/note from plain text. Stored as UTF-16LE without BOM.
    pub fn from_text(name: impl Into<String>, kind: FileType, text: &str) -> Self {
        let data = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        Self::new(name, kind, data)
    }

    /// Decode text payload (programs, notes). Lossy for invalid UTF-16.
    pub fn text(&self) -> Option<String> {
        if !self.kind.is_text() {
            return None;
        }
        let mut d = self.data.as_slice();
        if d.starts_with(&[0xFF, 0xFE]) {
            d = &d[2..];
        }
        let units: Vec<u16> = d.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }

    /// Same object content as `other`, as far as a read-back can tell: text objects ignore the
    /// trailing UTF-16 NULs the calculator keeps or adds; anything else (including compiled
    /// programs) must match byte for byte.
    pub fn same_content(&self, other: &PrimeFile) -> bool {
        fn trimmed(d: &[u8]) -> &[u8] {
            let mut d = d.strip_prefix(&[0xFF, 0xFE][..]).unwrap_or(d);
            while d.len() >= 2 && d[d.len() - 2..] == [0, 0] {
                d = &d[..d.len() - 2];
            }
            d
        }
        // The calculator rewrites an app's state (and re-encodes its note and program) when it
        // stores it, so an app can only be confirmed present, not byte-identical.
        if self.kind == FileType::App && other.kind == FileType::App {
            return true;
        }
        let text = |f: &PrimeFile| f.kind.is_text() && crate::naming::decode_text(&f.data).is_some();
        if text(self) && text(other) {
            trimmed(&self.data) == trimmed(&other.data)
        } else {
            self.data == other.data
        }
    }

    /// File name used on disk and in the folder mount (see [`crate::naming`]).
    pub fn disk_name(&self) -> String {
        crate::naming::to_file(self).1
    }

    /// Load from disk (see [`crate::naming::load`]).
    pub fn load(path: &Path) -> Result<Self> {
        crate::naming::load(path)
    }

    /// Save as `dir/<disk name>`, converting text to UTF-8.
    pub fn save(&self, dir: &Path) -> Result<std::path::PathBuf> {
        crate::naming::save_flat(self, dir)
    }
}

pub(crate) fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

pub(crate) fn from_utf16le(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_roundtrip() {
        for b in 0..=0x0Bu8 {
            if b == 1 {
                continue;
            }
            assert_eq!(FileType::from_byte(b).to_byte(), b);
        }
    }

    #[test]
    fn same_content_rules() {
        let a = PrimeFile::from_text("P", FileType::Program, "EXPORT P()");
        let mut b = a.clone();
        b.data.extend([0, 0]);
        assert!(a.same_content(&b), "calculator's trailing NUL ignored");
        let mut c = a.clone();
        c.data.extend([b'0', 0, 0x68, 0xd4]); // G2 junk trailer
        assert!(!a.same_content(&c));
        let bin = PrimeFile::new("R", FileType::Program, vec![0x7F, b'E', b'L', b'F', 1, 1, 1, 0, 0]);
        let mut bin2 = bin.clone();
        bin2.data.extend([0, 0]);
        assert!(!bin.same_content(&bin2), "compiled programs compared byte for byte");
    }

    #[test]
    fn text_roundtrip() {
        let f = PrimeFile::from_text("T", FileType::Program, "EXPORT T()\nBEGIN\nEND;");
        assert_eq!(f.text().unwrap(), "EXPORT T()\nBEGIN\nEND;");
        assert_eq!(f.disk_name(), "T.ppl");
    }
}
