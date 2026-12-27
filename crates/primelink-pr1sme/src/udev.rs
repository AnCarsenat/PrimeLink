//! udev rules for the G2 RAM boot: which ones are installed, and the text to install. PrimeLink
//! only reads rule files; installing one needs `sudo` and is the user's decision.

use std::path::{Path, PathBuf};

/// The rules PrimeLink proposes (also shipped as `packaging/71-pr1sme-g2.rules`).
pub const RULES: &str = include_str!("../../../packaging/71-pr1sme-g2.rules");
/// Where the guide installs them.
pub const RULES_FILE: &str = "/etc/udev/rules.d/71-pr1sme-g2.rules";

/// Standard udev rule folders, most specific first.
pub const RULE_DIRS: [&str; 4] = [
    "/etc/udev/rules.d",
    "/run/udev/rules.d",
    "/usr/lib/udev/rules.d",
    "/lib/udev/rules.d",
];

/// The commands the user runs once (printed, never run by PrimeLink).
pub fn install_commands() -> String {
    format!(
        "primelink pr1sme udev-rule | sudo tee {RULES_FILE}\n\
         sudo udevadm control --reload && sudo udevadm trigger   # then replug"
    )
}

/// Reads every `*.rules` file in `dirs` (missing folders are skipped).
pub fn read_rule_files(dirs: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(entries) = std::fs::read_dir(d) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "rules"))
            .collect();
        files.sort();
        for f in files {
            if let Ok(t) = std::fs::read_to_string(&f) {
                out.push((f, t));
            }
        }
    }
    out
}

/// The first rule file with an active line naming both ids (as written in udev rules,
/// lowercase hex without `0x`).
pub fn find_rule(files: &[(PathBuf, String)], id: (u16, u16)) -> Option<&Path> {
    let vid = format!("\"{:04x}\"", id.0);
    let pid = format!("\"{:04x}\"", id.1);
    files.iter().find_map(|(path, text)| {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .map(str::to_ascii_lowercase)
            .any(|l| l.contains(&vid) && l.contains(&pid))
            .then_some(path.as_path())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir;

    #[test]
    fn shipped_rules_cover_both_ids() {
        let files = vec![(PathBuf::from("x.rules"), RULES.to_string())];
        assert!(find_rule(&files, crate::SDP_ID).is_some());
        assert!(find_rule(&files, crate::CONSOLE_ID).is_some());
        assert!(find_rule(&files, crate::HP_G2_ID).is_none());
        assert!(!RULES.contains("RUN"), "the rule must only set permissions");
    }

    #[test]
    fn commented_lines_dont_count() {
        let files = vec![(
            PathBuf::from("a.rules"),
            "# SUBSYSTEM==\"usb\", ATTR{idVendor}==\"15a2\", ATTR{idProduct}==\"0080\"\n".into(),
        )];
        assert!(find_rule(&files, crate::SDP_ID).is_none());
    }

    #[test]
    fn reads_rule_folders() {
        let d = test_dir("udev");
        std::fs::write(d.join("70-imx-sdp.rules"), "SUBSYSTEM==\"usb\", ATTR{idVendor}==\"15A2\", ATTR{idProduct}==\"0080\", MODE=\"0660\"").unwrap();
        std::fs::write(d.join("README"), "15a2 0080").unwrap();
        let files = read_rule_files(&[d.clone(), d.join("missing")]);
        assert_eq!(files.len(), 1);
        assert_eq!(
            find_rule(&files, crate::SDP_ID),
            Some(d.join("70-imx-sdp.rules").as_path())
        );
    }
}
