//! Community programs: browse hpcalc.org's HP Prime archive and GitHub repositories tagged
//! `hp-prime`, download an entry, see what it contains, and share your own programs.
//!
//! Downloads are kept in memory and never unpacked to disk as-is. What can be sent to the
//! calculator is described by [`Candidate`], with a flag telling whether it is readable source
//! that someone can review before sending.

pub mod archive;
pub mod classify;
pub mod github;
pub mod hpcalc;
pub mod share;

pub use classify::{classify, Candidate, CandidateKind};

use std::time::Duration;

/// Where an entry comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    HpCalc,
    GitHub,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::HpCalc => "hpcalc.org",
            Source::GitHub => "GitHub",
        }
    }
}

/// One downloadable entry (a program, an app, a collection...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    pub title: String,
    pub author: String,
    pub description: String,
    /// Category on hpcalc.org (`games`, `math`...), or the repository's topics on GitHub.
    pub category: String,
    /// Date as given by the source (`2017-02-11`).
    pub date: String,
    /// Zip archive to download.
    pub download_url: String,
    /// Web page about the entry.
    pub page_url: String,
    pub screenshot_url: Option<String>,
    /// hpcalc.org: language code; GitHub: star count.
    pub extra: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network: {0}")]
    Net(String),
    #[error("archive: {0}")]
    Archive(String),
    #[error("GitHub: {0}")]
    GitHub(String),
    #[error("sharing: {0}")]
    Share(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Largest download accepted (archives on hpcalc.org are at most a few MB).
pub const MAX_DOWNLOAD: u64 = 40 * 1024 * 1024;

const USER_AGENT: &str = concat!("PrimeLink/", env!("CARGO_PKG_VERSION"), " (+https://github.com/AnCarsenat/PrimeLink)");

fn agent() -> ureq::Agent {
    // ureq is built without a default crypto provider; use ring (once per process).
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        // Deprecated only for lacking post-quantum key exchange, irrelevant for fetching public
        // files; ring keeps the build free of CMake/NASM (aws-lc) on Windows.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

/// GET a URL into memory, refusing bodies over `limit` bytes.
pub(crate) fn get(url: &str, limit: u64, accept: Option<&str>) -> Result<Vec<u8>> {
    log::debug!("GET {url}");
    let mut req = agent().get(url);
    if let Some(a) = accept {
        req = req.header("Accept", a);
    }
    let mut resp = req.call().map_err(|e| Error::Net(format!("{url}: {e}")))?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| Error::Net(format!("{url}: {e}")))
}

/// Download a small file (e.g. a screenshot) into memory.
pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>> {
    get(url, limit, None)
}

/// Everything from both sources (hpcalc.org listing + GitHub search). A source that fails is
/// reported in the returned errors while the other one still lists.
pub fn browse_all() -> (Vec<Item>, Vec<Error>) {
    let mut items = Vec::new();
    let mut errors = Vec::new();
    match hpcalc::list() {
        Ok(mut v) => items.append(&mut v),
        Err(e) => errors.push(e),
    }
    match github::list() {
        Ok(mut v) => items.append(&mut v),
        Err(e) => errors.push(e),
    }
    (items, errors)
}

/// Download an entry's archive and list what could be sent to a calculator.
pub fn fetch(item: &Item) -> Result<Vec<Candidate>> {
    let zip = get(&item.download_url, MAX_DOWNLOAD, None)?;
    let mut files = archive::read_zip_nested(&zip)?;
    strip_common_root(&mut files);
    Ok(classify(&files))
}

/// GitHub archives wrap everything in `owner-repo-sha/`: drop a top folder shared by all files.
pub fn strip_common_root(files: &mut [archive::ArchiveFile]) {
    let Some(first) = files.first().and_then(|f| f.path.split_once('/')).map(|(r, _)| format!("{r}/")) else {
        return;
    };
    if files.iter().all(|f| f.path.starts_with(&first)) {
        for f in files.iter_mut() {
            f.path = f.path[first.len()..].to_string();
        }
    }
}

impl Item {
    /// Short stable id: `hpcalc:games/bejeweled` or `gh:owner/repo`.
    pub fn id(&self) -> String {
        match self.source {
            Source::HpCalc => format!(
                "hpcalc:{}",
                self.download_url.trim_start_matches(hpcalc::INDEX_URL).trim_end_matches(".zip")
            ),
            Source::GitHub => format!("gh:{}", self.page_url.trim_start_matches("https://github.com/")),
        }
    }
}

/// Minimal entry from an id (enough to download it). Accepts the forms from [`Item::id`].
pub fn resolve(id: &str) -> Option<Item> {
    let safe = |s: &str| {
        !s.is_empty() && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
    };
    let (source, download_url, page_url) = if let Some(p) = id.strip_prefix("hpcalc:") {
        if !safe(p) {
            return None;
        }
        (Source::HpCalc, format!("{}{p}.zip", hpcalc::INDEX_URL), hpcalc::INDEX_URL.to_string())
    } else if let Some(r) = id.strip_prefix("gh:") {
        if !safe(r) || r.matches('/').count() != 1 {
            return None;
        }
        (Source::GitHub, format!("https://api.github.com/repos/{r}/zipball"), format!("https://github.com/{r}"))
    } else {
        return None;
    };
    Some(Item {
        source,
        title: id.split([':', '/']).next_back().unwrap_or(id).to_string(),
        author: String::new(),
        description: String::new(),
        category: String::new(),
        date: String::new(),
        download_url,
        page_url,
        screenshot_url: None,
        extra: String::new(),
    })
}

/// Case-insensitive search over title, author, description and category.
pub fn matches(item: &Item, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty()
        || q.split_whitespace().all(|w| {
            [&item.title, &item.author, &item.description, &item.category]
                .iter()
                .any(|f| f.to_lowercase().contains(w))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        let i = resolve("hpcalc:games/bejeweled").unwrap();
        assert_eq!(i.download_url, "https://www.hpcalc.org/prime/games/bejeweled.zip");
        assert_eq!(i.id(), "hpcalc:games/bejeweled");
        let g = resolve("gh:JordiRigau/hp-prime-kit").unwrap();
        assert_eq!(g.download_url, "https://api.github.com/repos/JordiRigau/hp-prime-kit/zipball");
        assert_eq!(g.id(), "gh:JordiRigau/hp-prime-kit");
        assert!(resolve("hpcalc:../x").is_none());
        assert!(resolve("gh:a/b/c").is_none());
        assert!(resolve("http://x").is_none());
    }

    #[test]
    fn common_root_is_stripped() {
        let f = |p: &str| archive::ArchiveFile { path: p.into(), data: vec![] };
        let mut v = vec![f("o-r-1a2b/A.ppl"), f("o-r-1a2b/sub/B.ppl")];
        strip_common_root(&mut v);
        assert_eq!(v[0].path, "A.ppl");
        assert_eq!(v[1].path, "sub/B.ppl");
        let mut w = vec![f("a/X.ppl"), f("b/Y.ppl")];
        strip_common_root(&mut w);
        assert_eq!(w[0].path, "a/X.ppl");
    }
}
