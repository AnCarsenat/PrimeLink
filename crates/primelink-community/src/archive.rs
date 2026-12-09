//! Reading downloaded zip archives in memory, with limits against oversized or hostile files.

use crate::{Error, Result};
use std::io::Read;

/// A file from an archive. `path` uses `/` separators and never starts with `/` or contains
/// `..` (such entries are dropped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveFile {
    pub path: String,
    pub data: Vec<u8>,
}

impl ArchiveFile {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// Lowercase extension without the dot ("" if none).
    pub fn ext(&self) -> String {
        match self.name().rsplit_once('.') {
            Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
            _ => String::new(),
        }
    }
}

pub const MAX_FILES: usize = 4000;
pub const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024;
pub const MAX_TOTAL: u64 = 128 * 1024 * 1024;

pub fn read_zip(bytes: &[u8]) -> Result<Vec<ArchiveFile>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| Error::Archive(e.to_string()))?;
    if zip.len() > MAX_FILES {
        return Err(Error::Archive(format!("too many files ({})", zip.len())));
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| Error::Archive(e.to_string()))?;
        if f.is_dir() {
            continue;
        }
        let path = f.name().map_err(|e| Error::Archive(e.to_string()))?.replace('\\', "/");
        if path.starts_with('/') || path.split('/').any(|c| c == "..") || path.contains(':') {
            log::warn!("skipping suspicious archive path {path:?}");
            continue;
        }
        // Skip macOS resource forks and similar noise.
        if path.starts_with("__MACOSX/") || path.rsplit('/').next().is_some_and(|n| n == ".DS_Store") {
            continue;
        }
        if f.size() > MAX_FILE_SIZE {
            return Err(Error::Archive(format!("{path} is too large ({} bytes)", f.size())));
        }
        total += f.size();
        if total > MAX_TOTAL {
            return Err(Error::Archive("archive unpacks to more than 128 MB".into()));
        }
        let mut data = Vec::with_capacity(f.size() as usize);
        // `take` guards against a size field that lies.
        (&mut f).take(MAX_FILE_SIZE + 1).read_to_end(&mut data)?;
        if data.len() as u64 > MAX_FILE_SIZE {
            return Err(Error::Archive(format!("{path} is too large")));
        }
        out.push(ArchiveFile { path, data });
    }
    Ok(out)
}

/// Like [`read_zip`], also opening zip files found inside (one level), with their entries
/// listed under `inner.zip/...`. Many repositories ship their program as a zip.
pub fn read_zip_nested(bytes: &[u8]) -> Result<Vec<ArchiveFile>> {
    let mut out = Vec::new();
    for f in read_zip(bytes)? {
        if f.ext() == "zip" {
            match read_zip(&f.data) {
                Ok(inner) => out.extend(inner.into_iter().map(|g| ArchiveFile { path: format!("{}/{}", f.path, g.path), data: g.data })),
                Err(e) => log::warn!("skipping {}: {e}", f.path),
            }
        } else {
            out.push(f);
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) fn make_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            z.start_file(*name, opts).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_and_drops_bad_paths() {
        let z = make_zip(&[
            ("game/GAME.txt", b"x"),
            ("../evil.txt", b"x"),
            ("__MACOSX/game/._GAME.txt", b"x"),
            ("C:/abs.txt", b"x"),
        ]);
        let files = read_zip(&z).unwrap();
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["game/GAME.txt"]);
        assert_eq!(files[0].name(), "GAME.txt");
        assert_eq!(files[0].ext(), "txt");
    }

    #[test]
    fn nested_zip_is_opened() {
        let inner = make_zip(&[("App.hpappdir/App.hpapp", b"x")]);
        let outer = make_zip(&[("repo/README.md", b"r"), ("repo/app v1.zip", &inner)]);
        let files = read_zip_nested(&outer).unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["repo/README.md", "repo/app v1.zip/App.hpappdir/App.hpapp"]);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(read_zip(b"not a zip").is_err());
    }
}
