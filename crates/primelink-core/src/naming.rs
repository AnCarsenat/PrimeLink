//! How calculator objects look as files: folder, file name and file bytes.
//!
//! | Object | Folder | File |
//! |---|---|---|
//! | Program (text) | `Programs/` | `NAME.ppl`, UTF-8 |
//! | Program (not valid text, e.g. compiled code on a jailbroken calc) | `Programs/` | `NAME`, raw |
//! | Note | `Notes/` | `NAME.txt`, UTF-8 |
//! | App program / app note | `Apps/` | `NAME.ppl` / `NAME.txt`, UTF-8 |
//! | App | `Apps/` | `NAME.hpapp`, raw |
//! | List, matrix, complex, real | `Variables/` | `NAME.hplist` etc., raw |
//! | Settings (`calc.hpsettings`, `cas.hpsettings`, `calc.hpvars`, `settings`) | `System/` | own name, raw |
//! | Exam mode configuration (e.g. `Custom Mode`) | `System/` | `NAME.hpexam`, raw |
//! | Unknown type | `System/` | `NAME.bin`, raw (not sendable) |
//!
//! The calculator stores text as UTF-16LE; it is converted to UTF-8 both ways.
//! Used by the folder mount, `backup`/`pull`/`push` and the GUI, so files look the same everywhere.

use crate::{FileType, PrimeFile};
use std::path::{Path, PathBuf};

pub const DIRS: [&str; 5] = ["Programs", "Notes", "Apps", "Variables", "System"];
pub const PROGRAMS: usize = 0;
pub const NOTES: usize = 1;
pub const APPS: usize = 2;
pub const VARIABLES: usize = 3;
pub const SYSTEM: usize = 4;

/// Strict UTF-16LE text check: even length, valid UTF-16, no control characters other than
/// tab/newline/CR. Anything else is treated as binary.
pub fn decode_text(data: &[u8]) -> Option<String> {
    let mut d = data;
    if d.starts_with(&[0xFF, 0xFE]) {
        d = &d[2..];
    }
    if !d.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = d.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    let s = String::from_utf16(&units).ok()?;
    let s = s.trim_end_matches('\0');
    if s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return None;
    }
    Some(s.to_string())
}

fn encode_text(utf8: &[u8]) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(utf8).ok()?;
    let s = s.strip_prefix('\u{FEFF}').unwrap_or(s);
    Some(s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect())
}

/// Make an object name safe as a file name on every OS. Names come from the calculator, so a
/// buggy or malicious one must not be able to write outside the target folder ("../x",
/// "a\\b" on Windows) or hit names Windows refuses (CON, "a:b", trailing dot).
fn safe(name: &str) -> String {
    const BAD: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];
    let mut s: String = name.chars().map(|c| if BAD.contains(&c) || c.is_control() { '_' } else { c }).collect();
    if s.ends_with('.') || s.ends_with(' ') {
        s.push('_');
    }
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
        "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    if s.is_empty() || s.starts_with('.') && s.trim_start_matches('.').is_empty() || RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    s
}

/// Object from the calculator -> (folder, file name, file bytes).
pub fn to_file(f: &PrimeFile) -> (usize, String, Vec<u8>) {
    let name = safe(&f.name);
    let text = || decode_text(&f.data);
    match f.kind {
        FileType::Program => match text() {
            Some(t) => (PROGRAMS, format!("{name}.ppl"), t.into_bytes()),
            None => (PROGRAMS, name, f.data.clone()),
        },
        FileType::Note => match text() {
            Some(t) => (NOTES, format!("{name}.txt"), t.into_bytes()),
            None => (NOTES, format!("{name}.hpnote"), f.data.clone()),
        },
        FileType::AppProgram => match text() {
            Some(t) => (APPS, format!("{name}.ppl"), t.into_bytes()),
            None => (APPS, format!("{name}.hpappprgm"), f.data.clone()),
        },
        FileType::AppNote => match text() {
            Some(t) => (APPS, format!("{name}.txt"), t.into_bytes()),
            None => (APPS, format!("{name}.hpappnote"), f.data.clone()),
        },
        FileType::App => (APPS, format!("{name}.hpapp"), f.data.clone()),
        FileType::List | FileType::Matrix | FileType::Complex | FileType::Real => {
            (VARIABLES, format!("{name}.{}", f.kind.extension()), f.data.clone())
        }
        FileType::Settings => (SYSTEM, name, f.data.clone()),
        FileType::TestModeConfig => (SYSTEM, format!("{name}.hpexam"), f.data.clone()),
        FileType::Unknown(_) => (SYSTEM, format!("{name}.bin"), f.data.clone()),
    }
}

/// Is this a name editors use for temporary/backup files? Those may be created anywhere and
/// stay local until renamed onto a real name.
pub fn is_scratch_name(name: &str) -> bool {
    const KNOWN: [&str; 13] = [
        "ppl", "txt", "hpnote", "hpapp", "hpappprgm", "hpappnote", "hplist", "hpmatrix", "hpcomplex", "hpreal", "hpexam",
        "hpsettings", "hpvars",
    ];
    let lower = name.to_ascii_lowercase();
    let qt_save_file = || {
        // Qt's QSaveFile (Kate, KWrite): "NAME.ppl.AbC123"
        lower.rsplit_once('.').is_some_and(|(head, tail)| {
            !KNOWN.contains(&tail) && head.rsplit_once('.').is_some_and(|(_, ext)| KNOWN.contains(&ext))
        })
    };
    name.starts_with('.')
        || name.ends_with('~')
        || lower.ends_with(".swp")
        || lower.ends_with(".tmp")
        || lower.ends_with(".kate-swp")
        || qt_save_file()
}

/// May a file with this name be created in this folder?
pub fn may_create(dir: usize, name: &str) -> bool {
    // vim creates an empty "4913" probe file; in Programs/ that name is a valid compiled
    // program, elsewhere vim copes with the refusal.
    is_scratch_name(name) || from_file(dir, name, b"x").is_some()
}

/// (folder, file name, file bytes) -> object to send, or `None` if this name does not map
/// to a calculator object (it then stays a local scratch file and is never sent).
pub fn from_file(dir: usize, name: &str, data: &[u8]) -> Option<PrimeFile> {
    if name.is_empty() || is_scratch_name(name) {
        return None;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e.to_ascii_lowercase()),
        _ => (name, String::new()),
    };
    let raw = |kind| Some(PrimeFile::new(stem, kind, data.to_vec()));
    let text = |kind| encode_text(data).map(|d| PrimeFile::new(stem, kind, d));
    match (dir, ext.as_str()) {
        (PROGRAMS, "ppl") => text(FileType::Program),
        // No extension: compiled program, sent as-is. Empty files are never sent (editors
        // create empty probe files, e.g. vim's "4913").
        (PROGRAMS, "") if !data.is_empty() => Some(PrimeFile::new(name, FileType::Program, data.to_vec())),
        (NOTES, "txt") => text(FileType::Note),
        (NOTES, "hpnote") => raw(FileType::Note),
        (APPS, "ppl") => text(FileType::AppProgram),
        (APPS, "txt") => text(FileType::AppNote),
        (APPS, "hpapp") => raw(FileType::App),
        (APPS, "hpappprgm") => raw(FileType::AppProgram),
        (APPS, "hpappnote") => raw(FileType::AppNote),
        (VARIABLES, e) => match FileType::parse(e) {
            Some(k @ (FileType::List | FileType::Matrix | FileType::Complex | FileType::Real)) => raw(k),
            _ => None,
        },
        (SYSTEM, "hpexam") => raw(FileType::TestModeConfig),
        (SYSTEM, _) => match name {
            n if is_settings_name(n) => Some(PrimeFile::new(name, FileType::Settings, data.to_vec())),
            "testmodes.hptestmodes" => Some(PrimeFile::new(name, FileType::TestModeConfig, data.to_vec())),
            _ => None,
        },
        _ => None,
    }
}

/// Path of an object inside a backup folder: `Programs/HELLO.ppl`.
pub fn relative_path(f: &PrimeFile) -> PathBuf {
    let (dir, name, _) = to_file(f);
    Path::new(DIRS[dir]).join(name)
}

/// Settings object names: current firmware uses `calc.hpsettings`, `cas.hpsettings`,
/// `calc.hpvars` and `settings`; libhpcalcs-era firmware used `calc.settings`, `cas.settings`.
fn is_settings_name(name: &str) -> bool {
    name == "settings" || [".hpsettings", ".hpvars", ".settings"].iter().any(|e| name.ends_with(e))
}

/// Guess the folder of a loose file from its name (used by `push` and the GUI).
pub fn guess_dir(name: &str) -> usize {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "hpnote" => NOTES,
        "hpapp" | "hpappprgm" | "hpappnote" => APPS,
        "hplist" | "hpmatrix" | "hpcomplex" | "hpreal" => VARIABLES,
        "hpexam" => SYSTEM,
        _ if is_settings_name(name) || name == "testmodes.hptestmodes" => SYSTEM,
        _ => PROGRAMS,
    }
}

/// Load a file from disk as a calculator object. The parent folder name (`Programs`, `Apps`,
/// ...) decides the object kind when it matches, otherwise the extension does.
pub fn load(path: &Path) -> crate::Result<PrimeFile> {
    let data = std::fs::read(path)?;
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    let parent = path.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()).unwrap_or_default();
    let dir = DIRS.iter().position(|d| d.eq_ignore_ascii_case(parent)).unwrap_or_else(|| guess_dir(name));
    if let Some(f) = from_file(dir, name, &data) {
        return Ok(f);
    }
    // Older naming (.hpprgm = raw UTF-16 program, as libhpcalcs and earlier PrimeLink wrote).
    if let Some(stem) = name.strip_suffix(".hpprgm") {
        return Ok(PrimeFile::new(stem, FileType::Program, data));
    }
    Err(crate::Error::File(format!(
        "don't know how to send '{}': programs are .ppl (or no extension if compiled), notes .txt",
        path.display()
    )))
}

/// Write an object to `dir/<name>` (flat) and return the path.
pub fn save_flat(f: &PrimeFile, dir: &Path) -> crate::Result<PathBuf> {
    let (_, name, bytes) = to_file(f);
    let p = dir.join(name);
    std::fs::write(&p, bytes)?;
    Ok(p)
}

/// Write an object to `root/<Folder>/<name>` and return the path.
pub fn save_tree(f: &PrimeFile, root: &Path) -> crate::Result<PathBuf> {
    let p = root.join(relative_path(f));
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&p, to_file(f).2)?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_program_is_ppl_utf8() {
        let f = PrimeFile::from_text("HELLO", FileType::Program, "EXPORT HELLO()\nBEGIN\n  √2;\nEND;");
        let (dir, name, bytes) = to_file(&f);
        assert_eq!((dir, name.as_str()), (PROGRAMS, "HELLO.ppl"));
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), "EXPORT HELLO()\nBEGIN\n  √2;\nEND;");
        assert_eq!(from_file(dir, &name, &bytes).unwrap(), f);
    }

    #[test]
    fn binary_program_has_no_extension() {
        let f = PrimeFile::new("ROCKET", FileType::Program, vec![0x7F, b'E', b'L', b'F', 1, 0, 0, 0]);
        let (dir, name, bytes) = to_file(&f);
        assert_eq!((dir, name.as_str()), (PROGRAMS, "ROCKET"));
        assert_eq!(bytes, f.data);
        assert_eq!(from_file(dir, &name, &bytes).unwrap(), f);
    }

    #[test]
    fn odd_length_is_binary() {
        let f = PrimeFile::new("X", FileType::Program, vec![b'A', 0, b'B']);
        assert_eq!(to_file(&f).1, "X");
    }

    #[test]
    fn note_is_txt() {
        let f = PrimeFile::from_text("Todo", FileType::Note, "line 1\nline 2");
        let (dir, name, bytes) = to_file(&f);
        assert_eq!((dir, name.as_str()), (NOTES, "Todo.txt"));
        assert_eq!(from_file(dir, &name, &bytes).unwrap(), f);
    }

    #[test]
    fn utf8_bom_dropped_on_send() {
        let f = from_file(PROGRAMS, "P.ppl", "\u{FEFF}A".as_bytes()).unwrap();
        assert_eq!(f.data, vec![b'A', 0]);
    }

    #[test]
    fn scratch_and_wrong_names_are_not_sent() {
        assert!(from_file(PROGRAMS, ".HELLO.ppl.swp", b"x").is_none());
        assert!(from_file(PROGRAMS, "HELLO.ppl~", b"x").is_none());
        assert!(from_file(PROGRAMS, "4913", b"").is_none());
        assert!(from_file(PROGRAMS, "notes.txt", b"x").is_none());
        assert!(from_file(NOTES, "prog.ppl", b"x").is_none());
        assert!(from_file(PROGRAMS, "bad.ppl", &[0xFF, 0xFE, 0xFD]).is_none()); // not UTF-8
    }

    #[test]
    fn create_rules() {
        assert!(may_create(PROGRAMS, "NEW.ppl"));
        assert!(may_create(PROGRAMS, "ROCKET"));
        assert!(may_create(PROGRAMS, "HELLO.ppl.aB3xYz")); // QSaveFile
        assert!(may_create(NOTES, ".goutputstream-ABC")); // gedit
        assert!(may_create(NOTES, "Todo.txt"));
        assert!(!may_create(NOTES, "NEW.ppl"));
        assert!(!may_create(PROGRAMS, "notes.txt"));
        assert!(!may_create(VARIABLES, "random.doc"));
        assert!(!is_scratch_name("Todo.txt"));
    }

    #[test]
    fn hostile_names_stay_inside_backup_folder() {
        let tmp = std::env::temp_dir().join(format!("primelink-hostile-{}", std::process::id()));
        for name in ["../../evil", "..", ".", "", "a\\..\\..\\b", "CON", "x:y", "dots..."] {
            let f = PrimeFile::new(name, FileType::Program, vec![0xFF, 0x00, 0x01]); // binary: no extension added
            let p = save_tree(&f, &tmp).unwrap_or_else(|e| panic!("{name:?}: {e}"));
            let parent = p.parent().unwrap();
            assert_eq!(parent, tmp.join("Programs"), "{name:?} -> {}", p.display());
            let file = p.file_name().unwrap().to_str().unwrap();
            assert!(!file.contains(['/', '\\', ':']) && file != "." && file != "..", "{file:?}");
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn save_and_load_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("primelink-naming-{}", std::process::id()));
        let files = [
            PrimeFile::from_text("HELLO", FileType::Program, "EXPORT HELLO()\nBEGIN\nEND;"),
            PrimeFile::new("ROCKET", FileType::Program, vec![0x7F, 1, 2]),
            PrimeFile::from_text("Todo", FileType::Note, "x"),
            PrimeFile::from_text("MyApp", FileType::AppProgram, "EXPORT A()\nBEGIN\nEND;"),
            PrimeFile::new("L1", FileType::List, vec![1]),
        ];
        for f in &files {
            let p = save_tree(f, &tmp).unwrap();
            assert_eq!(&load(&p).unwrap(), f, "{}", p.display());
        }
        assert!(tmp.join("Apps/MyApp.ppl").exists());
        assert!(tmp.join("Programs/ROCKET").exists());
        // Loose files: folder guessed from extension.
        let loose = tmp.join("loose.txt");
        std::fs::write(&loose, "note").unwrap();
        assert_eq!(load(&loose).unwrap().kind, FileType::Note);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn variables_and_system() {
        let l = PrimeFile::new("L1", FileType::List, vec![1, 2]);
        let (d, n, b) = to_file(&l);
        assert_eq!((d, n.as_str()), (VARIABLES, "L1.hplist"));
        assert_eq!(from_file(d, &n, &b).unwrap(), l);
        // Names seen on a real calculator (current firmware).
        for n in ["calc.hpsettings", "cas.hpsettings", "calc.hpvars", "settings"] {
            let f = PrimeFile::new(n, FileType::Settings, vec![1, 2]);
            let (d, name, b) = to_file(&f);
            assert_eq!((d, name.as_str()), (SYSTEM, n));
            assert_eq!(from_file(d, &name, &b).unwrap(), f);
        }
        let exam = PrimeFile::new("Custom Mode", FileType::TestModeConfig, vec![9]);
        let (d, name, b) = to_file(&exam);
        assert_eq!((d, name.as_str()), (SYSTEM, "Custom Mode.hpexam"));
        assert_eq!(from_file(d, &name, &b).unwrap(), exam);
        let s = PrimeFile::new("calc.settings", FileType::Settings, vec![0]);
        let (d, n, b) = to_file(&s);
        assert_eq!((d, n.as_str()), (SYSTEM, "calc.settings"));
        assert_eq!(from_file(d, &n, &b).unwrap(), s);
    }
}
