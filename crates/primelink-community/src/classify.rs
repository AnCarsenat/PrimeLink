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
    /// Why this can't be sent (yet). Blocked candidates have no files and must not be offered.
    pub blocked: Option<String>,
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
                    blocked: None,
                });
            }
            "hpprgm" => {
                // Plain UTF-16 source, or a Connectivity Kit export with the source inside.
                let plain = decode_text(&f.data).filter(|t| looks_like_ppl(t)).map(|t| normalise_newlines(&t));
                let (text, note) = match plain {
                    Some(t) => (Some(t), None),
                    None => match embedded_source(&f.data) {
                        Some(t) => (Some(t), Some("Source extracted from a Connectivity Kit file; the calculator compiles it.".to_string())),
                        None => (None, None),
                    },
                };
                let blocked = text.is_none().then(|| {
                    "Compiled-only Connectivity Kit program (no source inside): a Prime G2 discards compiled \
                     code sent this way, so it can't be sent yet."
                        .to_string()
                });
                let files = text.as_deref().map(|t| vec![PrimeFile::from_text(calc_name(stem(name)), FileType::Program, t)]).unwrap_or_default();
                out.push(Candidate {
                    kind: if text.is_some() { CandidateKind::Program } else { CandidateKind::KitProgram },
                    name: calc_name(stem(name)),
                    path: f.path.clone(),
                    files,
                    reviewable: text.is_some(),
                    preview: text,
                    note,
                    blocked,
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
                blocked: None,
            }),
            "" if decode_text(&f.data).is_none() && !f.data.is_empty() => out.push(Candidate {
                kind: CandidateKind::Compiled,
                name: calc_name(name),
                path: f.path.clone(),
                files: vec![PrimeFile::new(calc_name(name), FileType::Program, f.data.clone())],
                reviewable: false,
                preview: None,
                note: Some("Compiled code for jailbroken calculators. It can't be checked by reading it: only send it if you trust the author.".into()),
                blocked: None,
            }),
            _ => {}
        }
    }

    // A kit export next to its own source (common on hpcalc.org): offer the program once,
    // preferring the author's source file, named like the export (the author's spelling).
    let is_kit = |c: &Candidate| c.path.to_ascii_lowercase().ends_with(".hpprgm");
    let mut drop = Vec::new();
    for k in 0..out.len() {
        if !is_kit(&out[k]) || !matches!(out[k].kind, CandidateKind::KitProgram | CandidateKind::Program) {
            continue;
        }
        let kname = out[k].name.clone();
        let src = (0..out.len()).find(|&o| {
            o != k && !is_kit(&out[o]) && out[o].kind == CandidateKind::Program && out[o].name.eq_ignore_ascii_case(&kname)
        });
        if let Some(o) = src {
            out[o].name = kname.clone();
            for f in &mut out[o].files {
                f.name = kname.clone();
            }
            drop.push(k);
        }
    }
    for i in drop.into_iter().rev() {
        out.remove(i);
    }

    for (dir, members) in apps {
        let dir_name = dir.rsplit('/').next().unwrap_or(&dir);
        let app = calc_name(stem(dir_name));
        let find = |ext: &str| members.iter().find(|m| m.ext() == ext).map(|m| m.data.as_slice());
        let Some(app_data) = find("hpapp") else { continue };
        // Observed on a Prime G2: the note and program sections are UTF-16 text the calculator
        // compiles itself; a compiled program section is discarded. Extra files (Python, icon)
        // need an encoding that is not known yet.
        let text_of = |d: &[u8]| decode_text(d).map(|t| utf16z(&normalise_newlines(&t)));
        let program_raw = find("hpappprgm");
        let program_text = program_raw
            .and_then(|p| text_of(p).or_else(|| embedded_source(p).map(|t| utf16z(&t))));
        let note_text = find("hpappnote").and_then(text_of);
        let extra: Vec<&str> = members
            .iter()
            .filter(|m| !matches!(m.ext().as_str(), "hpapp" | "hpappnote" | "hpappprgm"))
            .map(|m| m.name())
            .collect();
        let code_files: Vec<&str> = extra.iter().copied().filter(|n| !n.to_ascii_lowercase().ends_with(".png")).collect();
        let preview = program_raw.and_then(|p| decode_text(p).or_else(|| embedded_source(p)));
        let blocked = if program_raw.is_some() && program_text.is_none() {
            Some("Its program is compiled with no source inside (Connectivity Kit format): a Prime G2 discards it, so the app would arrive empty. Can't be sent yet.".to_string())
        } else if !code_files.is_empty() {
            Some(format!("It needs files whose encoding isn't known yet ({}). Can't be sent yet.", code_files.join(", ")))
        } else {
            None
        };
        let files = if blocked.is_some() {
            vec![]
        } else {
            vec![PrimeFile::new(
                app.clone(),
                FileType::App,
                primelink_core::protocol::app_object(app_data, note_text.as_deref(), program_text.as_deref()),
            )]
        };
        let mut note = "App, sent as one object (app, note, program). Confirmed accepted by a Prime G2.".to_string();
        if !extra.is_empty() && blocked.is_none() {
            note.push_str(&format!(" Not sent: {}.", extra.join(", ")));
        }
        out.push(Candidate {
            kind: CandidateKind::App,
            name: app.clone(),
            path: dir.clone(),
            files,
            reviewable: preview.is_some(),
            preview,
            note: Some(note),
            blocked,
        });
    }
    out
}

/// UTF-16LE with a terminating NUL, as the calculator stores text.
fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

/// The program source stored inside a Connectivity Kit export (`.hpprgm`, `.hpappprgm`).
///
/// Layout seen in real exports: `u32 LE byte length`, a 4-byte tag, then that many bytes of
/// UTF-16LE source, ending with a NUL and padding. Verified against an archive that ships both
/// the export and its `.txt`: identical text (LF line endings). Returns the longest such block
/// that looks like PPL. Exports of Python-based apps contain no source.
pub fn embedded_source(data: &[u8]) -> Option<String> {
    let mut best: Option<String> = None;
    for p in 8..data.len() {
        let len = u32::from_le_bytes([data[p - 8], data[p - 7], data[p - 6], data[p - 5]]) as usize;
        if len < 20 || !len.is_multiple_of(2) || len > data.len() - p {
            continue;
        }
        let units: Vec<u16> = data[p..p + len].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        let Ok(text) = String::from_utf16(&units[..end]) else { continue };
        let clean = !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
        if clean && text.chars().count() >= 10 && looks_like_ppl(&text) && best.as_ref().is_none_or(|b| text.len() > b.len()) {
            best = Some(normalise_newlines(&text));
        }
    }
    best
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
        // App: one object [app][note][program]; the icon is not sent.
        assert_eq!(c[5].files.len(), 1);
        assert_eq!(c[5].files[0].kind, FileType::App);
        assert_eq!(&c[5].files[0].data[..4], &[0, 0, 0, 3]);
        assert!(c[5].note.as_ref().unwrap().contains("icon.png"));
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
    fn apps_that_cannot_be_sent_are_blocked() {
        let compiled = [0x7c, 0x61, 0x8a, 0xb2, 0xfe, 0xff, 0xff, 0xff, 0x40, 0x00, 0x4d, 0x00];
        let files = vec![
            // Like hpcalc.org's 2048: compiled program + Python file.
            file("2048.hpappdir/2048.hpapp", &[0x7c, 0x61, 0x8a, 0xb2, 1, 2]),
            file("2048.hpappdir/2048.hpappnote", &[0x85, 0xff]),
            file("2048.hpappdir/2048.hpappprgm", &compiled),
            file("2048.hpappdir/main.py", b"from hpprime import *\n"),
            // Text program, Python file: still blocked by the .py.
            file("Py.hpappdir/Py.hpapp", &[0x7c, 0x61, 0x8a, 0xb2]),
            file("Py.hpappdir/main.py", b"print(1)\n"),
            // Text program + icon: sendable.
            file("Ok.hpappdir/Ok.hpapp", &[0x7c, 0x61, 0x8a, 0xb2]),
            file("Ok.hpappdir/Ok.hpappprgm", &utf16("EXPORT Ok()\nBEGIN\nEND;")),
            file("Ok.hpappdir/icon.png", &[0x89, b'P']),
        ];
        let c = classify(&files);
        let by = |n: &str| c.iter().find(|c| c.name == n).unwrap();
        assert!(by("2048").blocked.as_ref().unwrap().contains("compiled"));
        assert!(by("2048").files.is_empty());
        assert!(by("Py").blocked.as_ref().unwrap().contains("main.py"));
        let ok = by("Ok");
        assert!(ok.blocked.is_none());
        let obj = &ok.files[0].data;
        // [4][app][2][00 00 empty note][len][program UTF-16 + NUL]
        assert_eq!(&obj[..4], &[0, 0, 0, 4]);
        assert_eq!(&obj[8..14], &[0, 0, 0, 2, 0, 0]);
        assert!(obj.ends_with(&[b';', 0, 0, 0]));
    }

    #[test]
    fn source_inside_kit_export_is_extracted() {
        // [magic + compiled junk][u32 LE len][tag][UTF-16 source][NUL][padding]
        let src = "EXPORT GAME()\nBEGIN\n  RETURN 1;\nEND;\n";
        let mut body: Vec<u8> = src.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        body.extend([0, 0, 0x9c, 0x03, 0, 0]);
        let mut f = vec![0x7c, 0x61, 0x8a, 0xb2, 0xfe, 0xff, 0xff, 0xff, 1, 2, 3, 4];
        f.extend((body.len() as u32).to_le_bytes());
        f.extend([0x9b, 0x00, 0xc0, 0x00]);
        f.extend(&body);
        assert_eq!(embedded_source(&f).as_deref(), Some(src));
        let c = classify(&[file("GAME.hpprgm", &f)]);
        assert_eq!((c[0].kind, c[0].reviewable, c[0].blocked.is_none()), (CandidateKind::Program, true, true));
        assert_eq!(c[0].files[0].text().unwrap(), src);
    }

    #[test]
    fn kit_export_with_extractable_source_and_txt_is_offered_once() {
        // Like hpcalc.org's CodeEditor: CodeEditor.hpprgm (source inside) + CodeEditor.txt.
        let src = "EXPORT CodeEditor()\nBEGIN\nEND;";
        let mut body: Vec<u8> = src.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        body.extend([0, 0]);
        let mut kit = vec![0x7c, 0x61, 0x8a, 0xb2, 0xfe, 0xff, 0xff, 0xff];
        kit.extend((body.len() as u32).to_le_bytes());
        kit.extend([0x9b, 0x00, 0xc0, 0x00]);
        kit.extend(&body);
        let c = classify(&[file("CodeEditor.hpprgm", &kit), file("codeeditor.txt", &utf16(src))]);
        assert_eq!(c.len(), 1, "{:?}", c.iter().map(|c| &c.path).collect::<Vec<_>>());
        assert_eq!((c[0].name.as_str(), c[0].path.as_str()), ("CodeEditor", "codeeditor.txt"));
    }

    #[test]
    fn text_detection() {
        assert_eq!(decode_text(&utf16("hi")), Some("hi".into()));
        assert_eq!(decode_text(b"plain"), Some("plain".into()));
        assert_eq!(decode_text(&[0x7F, b'E', b'L', b'F', 0, 1]), None);
    }
}
