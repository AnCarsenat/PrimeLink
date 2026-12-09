//! Decide what in a downloaded archive can be sent to a calculator, and how.

use crate::archive::ArchiveFile;
use primelink_core::{FileType, PrimeFile};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    /// Program source (`.ppl`, or a `.txt` that looks like a program).
    Program,
    /// Plain text note.
    Note,
    /// Connectivity Kit program export (`.hpprgm`): sent as-is.
    KitProgram,
    /// App folder (`NAME.hpappdir/`): its objects are sent together.
    App,
    /// File without extension that is not text: compiled program for a jailbroken calculator.
    Compiled,
}

impl CandidateKind {
    pub fn label(self) -> &'static str {
        match self {
            CandidateKind::Program => "Program source",
            CandidateKind::Note => "Note",
            CandidateKind::KitProgram => "Program (Connectivity Kit file)",
            CandidateKind::App => "App",
            CandidateKind::Compiled => "Compiled program",
        }
    }
}

/// Something from an archive that can be sent to the calculator.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub kind: CandidateKind,
    /// Name on the calculator.
    pub name: String,
    /// Path inside the archive (folder for apps).
    pub path: String,
    /// Objects to send, in order.
    pub files: Vec<PrimeFile>,
    /// Readable source that a person can check before sending.
    pub reviewable: bool,
    /// Source text, when there is any.
    pub preview: Option<String>,
    /// Caveat to show next to it.
    pub note: Option<String>,
}

/// Decode text in UTF-16LE (BOM or mostly-ASCII pattern) or UTF-8. `None` if it isn't text.
pub fn decode_text(data: &[u8]) -> Option<String> {
    let utf16 = data.starts_with(&[0xFF, 0xFE])
        || (data.len() >= 4 && data.len().is_multiple_of(2) && {
            let zeros = data.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
            zeros * 10 > (data.len() / 2) * 7
        });
    let s = if utf16 {
        let d = data.strip_prefix(&[0xFF, 0xFE][..]).unwrap_or(data);
        if !d.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = d.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16(&units).ok()?
    } else {
        let d = data.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(data);
        String::from_utf8(d.to_vec()).ok()?
    };
    let s = s.trim_end_matches('\0').to_string();
    let bad = s.chars().filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')).count();
    (bad == 0).then_some(s)
}

/// Does this text look like HP PPL source?
pub fn looks_like_ppl(text: &str) -> bool {
    let up = text.to_uppercase();
    (up.contains("BEGIN") && up.contains("END;")) || up.contains("EXPORT ") || up.starts_with("#PRAGMA")
}

fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s,
        _ => name,
    }
}

/// Calculator object names: keep it simple and safe.
fn calc_name(s: &str) -> String {
    let n: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | '"')).take(60).collect();
    if n.trim().is_empty() { "PROGRAM".into() } else { n.trim().to_string() }
}

fn normalise_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

const DOC_NAMES: [&str; 8] = ["readme", "license", "licence", "changelog", "copying", "authors", "notice", "install"];

pub fn classify(files: &[ArchiveFile]) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut apps: BTreeMap<String, Vec<&ArchiveFile>> = BTreeMap::new();

    for f in files {
        // App folders: everything below `X.hpappdir/`.
        if let Some(pos) = f.path.split('/').position(|c| c.to_ascii_lowercase().ends_with(".hpappdir")) {
            let dir: Vec<&str> = f.path.split('/').take(pos + 1).collect();
            apps.entry(dir.join("/")).or_default().push(f);
            continue;
        }
        let name = f.name();
        let lower = stem(name).to_ascii_lowercase();
        if name.starts_with('.') || DOC_NAMES.iter().any(|d| lower == *d) {
            continue;
        }
        match f.ext().as_str() {
            // `.pas`: PPL looks like Pascal, so some authors use that extension for editors.
            "ppl" | "hpppl" | "prgm" | "txt" | "pas" => {
                let Some(text) = decode_text(&f.data) else { continue };
                let text = normalise_newlines(&text);
                let is_program = !matches!(f.ext().as_str(), "txt" | "pas") || looks_like_ppl(&text);
                if f.ext() == "pas" && !is_program {
                    continue; // real Pascal, or not a program
                }
                let kind = if is_program { CandidateKind::Program } else { CandidateKind::Note };
                let ft = if is_program { FileType::Program } else { FileType::Note };
                out.push(Candidate {
                    kind,
                    name: calc_name(stem(name)),
                    path: f.path.clone(),
                    files: vec![PrimeFile::from_text(calc_name(stem(name)), ft, &text)],
                    reviewable: true,
                    preview: Some(text),
                    note: None,
                });
            }
            "hpprgm" => {
                // Some exports are plain UTF-16 source; others carry compiled data first.
                let plain = decode_text(&f.data).filter(|t| looks_like_ppl(t));
                let (files, reviewable, note, preview) = match plain {
                    Some(t) => (vec![PrimeFile::from_text(calc_name(stem(name)), FileType::Program, &normalise_newlines(&t))], true, None, Some(t)),
                    None => (
                        vec![PrimeFile::new(calc_name(stem(name)), FileType::Program, f.data.clone())],
                        false,
                        Some("Connectivity Kit format, sent as-is. Not yet confirmed to work; prefer a source file if the archive has one.".to_string()),
                        embedded_source(&f.data),
                    ),
                };
                out.push(Candidate {
                    kind: if reviewable { CandidateKind::Program } else { CandidateKind::KitProgram },
                    name: calc_name(stem(name)),
                    path: f.path.clone(),
                    files,
                    reviewable,
                    preview,
                    note,
                });
            }
            "hpnote" => out.push(Candidate {
                kind: CandidateKind::Note,
                name: calc_name(stem(name)),
                path: f.path.clone(),
                files: vec![PrimeFile::new(calc_name(stem(name)), FileType::Note, f.data.clone())],
                reviewable: decode_text(&f.data).is_some(),
                preview: decode_text(&f.data),
                note: None,
            }),
            "" if decode_text(&f.data).is_none() && !f.data.is_empty() => out.push(Candidate {
                kind: CandidateKind::Compiled,
                name: calc_name(name),
                path: f.path.clone(),
                files: vec![PrimeFile::new(calc_name(name), FileType::Program, f.data.clone())],
                reviewable: false,
                preview: None,
                note: Some("Compiled code for jailbroken calculators. It can't be checked by reading it: only send it if you trust the author.".into()),
            }),
            _ => {}
        }
    }

    // A kit export next to its own source (common on hpcalc.org): keep the readable source,
    // named like the export (the author's spelling of the program name).
    let kit: Vec<(usize, String)> = out
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == CandidateKind::KitProgram)
        .map(|(i, c)| (i, c.name.clone()))
        .collect();
    let mut drop = Vec::new();
    for (ki, kname) in kit {
        if let Some(src) = out.iter_mut().find(|c| c.kind == CandidateKind::Program && c.name.eq_ignore_ascii_case(&kname)) {
            src.name = kname.clone();
            for f in &mut src.files {
                f.name = kname.clone();
            }
            drop.push(ki);
        }
    }
    for i in drop.into_iter().rev() {
        out.remove(i);
    }

    for (dir, members) in apps {
        let dir_name = dir.rsplit('/').next().unwrap_or(&dir);
        let app = calc_name(stem(dir_name));
        let mut files = Vec::new();
        let mut preview = None;
        for m in &members {
            let kind = match m.ext().as_str() {
                "hpapp" => FileType::App,
                "hpappprgm" => FileType::AppProgram,
                "hpappnote" => FileType::AppNote,
                _ => continue,
            };
            if kind == FileType::AppProgram {
                preview = decode_text(&m.data).or_else(|| embedded_source(&m.data));
            }
            files.push(PrimeFile::new(app.clone(), kind, m.data.clone()));
        }
        if files.is_empty() {
            continue;
        }
        // Send the app itself before its program and note.
        files.sort_by_key(|f| f.kind != FileType::App);
        let skipped = members.len() - files.len();
        out.push(Candidate {
            kind: CandidateKind::App,
            name: app,
            path: dir.clone(),
            files,
            reviewable: preview.is_some(),
            preview,
            note: Some(format!(
                "App folder, sent object by object. Not yet confirmed to work.{}",
                if skipped > 0 { format!(" {skipped} other file(s) (icon, images) are not sent.") } else { String::new() }
            )),
        });
    }
    out
}

/// Best effort: the longest run of UTF-16 text inside a binary export, for previewing only.
pub fn embedded_source(data: &[u8]) -> Option<String> {
    let mut best = (0usize, 0usize);
    for align in 0..2 {
        let mut start = align;
        let mut i = align;
        while i + 1 < data.len() {
            let u = u16::from_le_bytes([data[i], data[i + 1]]);
            let text = matches!(u, 9 | 10 | 13) || (0x20..0xD800).contains(&u) && u != 0x7F;
            if !text {
                if i - start > best.1 - best.0 {
                    best = (start, i);
                }
                start = i + 2;
            }
            i += 2;
        }
        if i - start > best.1 - best.0 {
            best = (start, i);
        }
    }
    let s = decode_text(&data[best.0..best.1])?;
    (s.chars().count() >= 40 && looks_like_ppl(&s)).then(|| normalise_newlines(&s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, data: &[u8]) -> ArchiveFile {
        ArchiveFile { path: path.into(), data: data.to_vec() }
    }

    fn utf16(s: &str) -> Vec<u8> {
        let mut v = vec![0xFF, 0xFE];
        v.extend(s.encode_utf16().flat_map(|u| u.to_le_bytes()));
        v
    }

    #[test]
    fn sorts_archive_contents() {
        let files = vec![
            file("game/bejeweled.txt", &utf16("LOCAL X;\r\nEXPORT BEJ()\r\nBEGIN\r\nEND;")),
            file("game/README.txt", b"How to play"),
            file("game/notes.txt", b"Remember to charge"),
            file("tool/HELLO.ppl", "EXPORT HELLO()\nBEGIN\n PRINT(\"√\");\nEND;".as_bytes()),
            file("bin/ROCKET", &[0x7F, b'E', b'L', b'F', 0, 1, 2]),
            file("Makefile", b"all:\n\techo hi\n"),
            file("Bench.hpappdir/Bench.hpapp", &[1, 2, 3]),
            file("Bench.hpappdir/Bench.hpappprgm", &utf16("EXPORT B()\nBEGIN\nEND;")),
            file("Bench.hpappdir/icon.png", &[0x89, b'P']),
            file("Old.hpprgm", &[0x7c, 0x61, 0x8a, 0xb2, 0xfe, 0xff, 0xff, 0xff]),
        ];
        let c = classify(&files);
        let summary: Vec<(CandidateKind, &str, bool)> = c.iter().map(|c| (c.kind, c.name.as_str(), c.reviewable)).collect();
        assert_eq!(
            summary,
            vec![
                (CandidateKind::Program, "bejeweled", true),
                (CandidateKind::Note, "notes", true),
                (CandidateKind::Program, "HELLO", true),
                (CandidateKind::Compiled, "ROCKET", false),
                (CandidateKind::KitProgram, "Old", false),
                (CandidateKind::App, "Bench", true),
            ]
        );
        // CRLF normalised, stored as UTF-16 on the calculator.
        assert_eq!(c[0].files[0].text().unwrap(), "LOCAL X;\nEXPORT BEJ()\nBEGIN\nEND;");
        // App: the app object goes first; the icon is not sent.
        assert_eq!(c[5].files.iter().map(|f| f.kind).collect::<Vec<_>>(), vec![FileType::App, FileType::AppProgram]);
        assert!(c[5].note.as_ref().unwrap().contains("1 other file"));
    }

    #[test]
    fn kit_file_with_source_keeps_source() {
        let files = vec![
            file("Bejeweled.hpprgm", &[0x7c, 0x61, 0x8a, 0xb2, 0xfe, 0xff]),
            file("bejeweled.txt", &utf16("EXPORT BEJ()\nBEGIN\nEND;")),
        ];
        let c = classify(&files);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].kind, c[0].name.as_str(), c[0].reviewable), (CandidateKind::Program, "Bejeweled", true));
        assert_eq!(c[0].files[0].name, "Bejeweled");
    }

    #[test]
    fn text_detection() {
        assert_eq!(decode_text(&utf16("hi")), Some("hi".into()));
        assert_eq!(decode_text(b"plain"), Some("plain".into()));
        assert_eq!(decode_text(&[0x7F, b'E', b'L', b'F', 0, 1]), None);
    }
}
