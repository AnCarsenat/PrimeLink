//! The report the guide asks for ("What to report"): a timestamped folder holding the console
//! log(s) `ramboot.sh` wrote and a `report.md` with the answers and the interesting log lines.

use crate::host::Outcome;
use crate::kit::KitReport;
use crate::usb::UsbDevice;
use std::path::{Path, PathBuf};

/// Questions asked after the console closes. Only the first characters of the serial number:
/// the rest is not needed and identifies the owner's unit.
pub const QUESTIONS: [&str; 6] = [
    "Serial number, first 4 characters only (back label)",
    "Date code on the back label",
    "HP OS version (HP OS: Settings > About), if you know it",
    "Did U-Boot's banner and diagnostics appear on the console? (yes/no)",
    "Did Linux give a root shell? (yes/no)",
    "Anything else you saw (screen, errors, what you tried)",
];

/// Folder name for one run: `g2-ramboot-<stamp>` (`-dry-run` appended for a simulation).
pub fn folder_name(stamp: &str, simulated: bool) -> String {
    format!(
        "g2-ramboot-{stamp}{}",
        if simulated { "-dry-run" } else { "" }
    )
}

/// Lines worth a look in the console log, per topic of the guide.
pub fn highlights(log: &str) -> Vec<(&'static str, Vec<String>)> {
    const TOPICS: [(&str, &[&str]); 6] = [
        ("Secure boot (hab_status)", &["hab"]),
        (
            "Fuses and boot mode",
            &["sbmr", "021bc400", "boot mode", "bmode"],
        ),
        ("I2C probe", &["i2c", "valid chip"]),
        ("PMIC / charger (PF1550)", &["pf1550", "pmic", "charger"]),
        ("Banner", &["u-boot 20", "linux version"]),
        (
            "Keypad and touch",
            &["imx-keypad", "imx_keypad", "keypad", "goodix"],
        ),
    ];
    TOPICS
        .iter()
        .map(|(title, keys)| {
            let lines: Vec<String> = log
                .lines()
                .filter(|l| {
                    let l = l.to_ascii_lowercase();
                    keys.iter().any(|k| l.contains(k))
                })
                .take(20)
                .map(|l| l.trim_end().to_string())
                .collect();
            (*title, lines)
        })
        .collect()
}

/// The console logs in a report folder (`g2-ramboot-*.log`), sorted.
pub fn logs_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|e| {
            e.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .is_some_and(|n| n.starts_with("g2-ramboot-") && n.ends_with(".log"))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub struct Input<'a> {
    pub simulated: bool,
    pub primelink_version: &'a str,
    pub kit: &'a KitReport,
    pub device: Option<&'a UsbDevice>,
    pub outcome: Option<&'a Outcome>,
    pub answers: &'a [(String, String)],
    /// Rendered `pr1sme check` report, if run.
    pub check: Option<&'a str>,
}

/// Writes `report.md` in `dir`; returns its path.
pub fn write(dir: &Path, i: &Input) -> std::io::Result<PathBuf> {
    let mut s = String::new();
    s.push_str("# Pr1sme G2 first test (RAM boot) — report\n\n");
    if i.simulated {
        s.push_str(
            "> **DRY RUN: simulated.** No calculator was involved; do not file this report.\n\n",
        );
    }
    s.push_str(&format!("- PrimeLink {}\n", i.primelink_version));
    for l in &i.kit.info {
        s.push_str(&format!("- kit: {l}\n"));
    }
    if let Some(d) = i.device {
        s.push_str(&format!("- device: {}\n", d.describe()));
    }
    match i.outcome {
        Some(o) if o.success => s.push_str("- ramboot.sh: finished normally\n"),
        Some(o) => s.push_str(&format!(
            "- ramboot.sh: stopped with an error (exit code {})\n",
            o.code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "none".into())
        )),
        None => s.push_str("- ramboot.sh: not run\n"),
    }
    s.push_str("\n## Answers\n\n");
    for (q, a) in i.answers {
        let a = if a.trim().is_empty() {
            "(no answer)"
        } else {
            a.trim()
        };
        s.push_str(&format!("- **{q}**: {a}\n"));
    }
    let logs = logs_in(dir);
    s.push_str("\n## Console logs (attach them to the issue)\n\n");
    if logs.is_empty() {
        s.push_str("No console log in this folder: ramboot.sh stopped before the console.\n");
    }
    let mut all = String::new();
    for l in &logs {
        let name = l.file_name().unwrap_or_default().to_string_lossy();
        let text = std::fs::read_to_string(l).unwrap_or_default();
        s.push_str(&format!("- `{name}` ({} lines)\n", text.lines().count()));
        all.push_str(&text);
        all.push('\n');
    }
    s.push_str("\n## Lines found in the logs\n");
    for (title, lines) in highlights(&all) {
        s.push_str(&format!("\n### {title}\n\n"));
        if lines.is_empty() {
            s.push_str("(nothing found: please look in the log)\n");
        } else {
            s.push_str("```\n");
            for l in lines {
                s.push_str(&l);
                s.push('\n');
            }
            s.push_str("```\n");
        }
    }
    if let Some(c) = i.check {
        s.push_str("\n## Host check\n\n```\n");
        s.push_str(c.trim_end());
        s.push_str("\n```\n");
    }
    s.push_str(&format!(
        "\n---\nOpen an issue at {} with this file and the logs above attached.\n",
        crate::ISSUES_URL
    ));
    let path = dir.join("report.md");
    std::fs::write(&path, s)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::SIMULATED_LOG;
    use crate::test_dir;

    #[test]
    fn names() {
        assert_eq!(
            folder_name("20261224-101500", false),
            "g2-ramboot-20261224-101500"
        );
        assert_eq!(folder_name("x", true), "g2-ramboot-x-dry-run");
    }

    #[test]
    fn finds_guide_topics() {
        let h = highlights(SIMULATED_LOG);
        for (title, lines) in &h {
            assert!(!lines.is_empty(), "{title} empty");
        }
        let i2c = &h.iter().find(|(t, _)| t.starts_with("I2C")).unwrap().1;
        assert_eq!(i2c.len(), 2);
    }

    #[test]
    fn writes_report_with_logs() {
        let d = test_dir("report");
        std::fs::write(d.join("g2-ramboot-20261224-1.log"), SIMULATED_LOG).unwrap();
        std::fs::write(d.join("other.txt"), "hab").unwrap();
        let kit = KitReport {
            info: vec!["Pr1sme G2 kit".into()],
            ..Default::default()
        };
        let answers = vec![
            (QUESTIONS[0].to_string(), "CNC1".to_string()),
            (QUESTIONS[1].to_string(), "".into()),
        ];
        let outcome = Outcome {
            success: false,
            code: Some(1),
            simulated: false,
        };
        let p = write(
            &d,
            &Input {
                simulated: false,
                primelink_version: "0.1.0",
                kit: &kit,
                device: None,
                outcome: Some(&outcome),
                answers: &answers,
                check: Some("[ok  ] user not root"),
            },
        )
        .unwrap();
        let t = std::fs::read_to_string(p).unwrap();
        assert!(t.contains("- kit: Pr1sme G2 kit"));
        assert!(t.contains("exit code 1"));
        assert!(t.contains("CNC1"));
        assert!(t.contains("(no answer)"));
        assert!(t.contains("`g2-ramboot-20261224-1.log`"));
        assert!(!t.contains("other.txt"));
        assert!(t.contains("Valid chip addresses: 08"));
        assert!(t.contains("[ok  ] user not root"));
        assert!(!t.contains("DRY RUN"));
    }
}
