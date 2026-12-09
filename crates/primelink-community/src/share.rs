//! Share programs as a public GitHub repository tagged `hp-prime` + `hp-prime-program`, so they
//! show up in every PrimeLink's community browser.
//!
//! Uses the GitHub CLI (`gh`) when it is installed and logged in; otherwise
//! [`manual_steps`] explains how to do the same on github.com.

use crate::github::{PROGRAM_TOPIC, TOPIC};
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ShareRequest {
    /// Repository name (letters, digits, `-`, `_`, `.`).
    pub repo: String,
    pub description: String,
    pub files: Vec<PathBuf>,
}

impl ShareRequest {
    pub fn validate(&self) -> Result<()> {
        let ok = !self.repo.is_empty()
            && self.repo.len() <= 100
            && !self.repo.starts_with('.')
            && self.repo.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !ok {
            return Err(Error::Share(format!(
                "'{}' is not a valid repository name (letters, digits, - _ . only)",
                self.repo
            )));
        }
        if self.files.is_empty() {
            return Err(Error::Share("no files to share".into()));
        }
        for f in &self.files {
            if !f.is_file() {
                return Err(Error::Share(format!("{} is not a file", f.display())));
            }
        }
        Ok(())
    }
}

/// Is `gh` installed and logged in?
pub fn gh_ready() -> bool {
    Command::new("gh").args(["auth", "status"]).output().is_ok_and(|o| o.status.success())
}

fn run(cmd: &mut Command) -> Result<String> {
    let out = cmd.output().map_err(|e| Error::Share(format!("{:?}: {e}", cmd.get_program())))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(Error::Share(format!(
            "{} failed: {}",
            cmd.get_program().to_string_lossy(),
            err.trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// README written into the shared repository.
pub fn readme(req: &ShareRequest) -> String {
    let mut s = format!("# {}\n\n", req.repo);
    if !req.description.trim().is_empty() {
        s.push_str(req.description.trim());
        s.push_str("\n\n");
    }
    s.push_str("HP Prime programs. Files:\n\n");
    for f in &req.files {
        if let Some(n) = f.file_name() {
            s.push_str(&format!("- `{}`\n", n.to_string_lossy()));
        }
    }
    s.push_str(&format!(
        "\nShared with [PrimeLink](https://github.com/AnCarsenat/PrimeLink): open PrimeLink's Community view to \
         send these to a calculator. Repositories tagged `{TOPIC}` appear there automatically.\n"
    ));
    s
}

/// Create the repository with `gh` and return its URL. Creates a **public** repository on the
/// logged-in GitHub account: callers must confirm with the user first.
pub fn share_with_gh(req: &ShareRequest) -> Result<String> {
    req.validate()?;
    if !gh_ready() {
        return Err(Error::Share("the GitHub CLI (gh) is not installed or not logged in".into()));
    }
    let dir = std::env::temp_dir().join(format!("primelink-share-{}-{}", std::process::id(), req.repo));
    std::fs::create_dir_all(&dir)?;
    let result = (|| {
        for f in &req.files {
            let name = f.file_name().ok_or_else(|| Error::Share(format!("{} has no file name", f.display())))?;
            std::fs::copy(f, dir.join(name))?;
        }
        std::fs::write(dir.join("README.md"), readme(req))?;
        let git = |args: &[&str]| run(Command::new("git").args(args).current_dir(&dir));
        git(&["init", "-q", "-b", "main"])?;
        git(&["add", "-A"])?;
        git(&["commit", "-q", "-m", "Share HP Prime programs with PrimeLink"])?;
        run(Command::new("gh").current_dir(&dir).args([
            "repo",
            "create",
            &req.repo,
            "--public",
            "--source",
            ".",
            "--push",
            "--description",
            &req.description,
        ]))?;
        run(Command::new("gh").current_dir(&dir).args([
            "repo",
            "edit",
            "--add-topic",
            TOPIC,
            "--add-topic",
            PROGRAM_TOPIC,
        ]))?;
        run(Command::new("gh").current_dir(&dir).args(["repo", "view", "--json", "url", "--jq", ".url"]))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// Steps to share without the GitHub CLI.
pub fn manual_steps(req: &ShareRequest) -> String {
    let names: Vec<String> = req
        .files
        .iter()
        .filter_map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    format!(
        "To share without the GitHub CLI:\n\
         1. Go to https://github.com/new, name the repository \"{repo}\", make it Public, create it.\n\
         2. Click \"uploading an existing file\" and add: {files}.\n\
         3. On the repository page, click the gear next to \"About\" and add the topics \
         \"{TOPIC}\" and \"{PROGRAM_TOPIC}\".\n\
         It then appears in every PrimeLink's Community view.",
        repo = req.repo,
        files = names.join(", "),
    )
}

/// Default repository name from the first file.
pub fn default_repo_name(files: &[PathBuf]) -> String {
    let stem = files
        .first()
        .and_then(|f| Path::new(f).file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "programs".into());
    let clean: String = stem
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c.to_ascii_lowercase() } else { '-' })
        .collect();
    format!("hp-prime-{}", clean.trim_matches('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_and_texts() {
        let tmp = std::env::temp_dir().join(format!("primelink-share-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let f = tmp.join("My Game.ppl");
        std::fs::write(&f, "EXPORT G()\nBEGIN\nEND;").unwrap();
        let mut r = ShareRequest { repo: "hp-prime-game".into(), description: "A game".into(), files: vec![f.clone()] };
        r.validate().unwrap();
        assert!(readme(&r).contains("`My Game.ppl`"));
        assert!(manual_steps(&r).contains("hp-prime-program"));
        assert_eq!(default_repo_name(&r.files), "hp-prime-my-game");
        r.repo = "bad name/../x".into();
        assert!(r.validate().is_err());
        r.repo = "ok".into();
        r.files = vec![tmp.join("missing.ppl")];
        assert!(r.validate().is_err());
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
