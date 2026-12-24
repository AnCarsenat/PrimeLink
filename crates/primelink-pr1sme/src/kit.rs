//! The G2 RAM-boot kit built by Pr1sme (`tools/image/build.sh g2`): integrity against its
//! SHA256SUMS, the files `ramboot.uu` needs, and a lint of `ramboot.uu` itself.
//!
//! This is PrimeLink's own first look, readable on any computer. The authoritative safety rules
//! (device trees, kernel and U-Boot configurations, the ROM's DCD) are Pr1sme's
//! `tools/g2/check.sh`, which `ramboot.sh` runs again before anything touches USB.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Files `ramboot.uu` loads, and the kit's description.
pub const REQUIRED: [&str; 6] = [
    "u-boot-dtb.imx",
    "zImage",
    "imx6ull-hp-prime-g2.dtb",
    "rootfs.cpio.uboot",
    "ramboot.uu",
    "KIT-INFO",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KitReport {
    pub dir: PathBuf,
    /// First line of KIT-INFO.
    pub info: Vec<String>,
    /// (file, size in bytes) of the files sent to RAM, for the plan.
    pub loads: Vec<(String, u64)>,
    /// Every problem found; empty means the kit passed.
    pub problems: Vec<String>,
}

impl KitReport {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Parses SHA256SUMS lines (`<64 hex>  name` or `<64 hex> *name`).
pub fn parse_sums(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (hash, name) = line
            .split_once(' ')
            .ok_or_else(|| format!("SHA256SUMS line {}: not `hash  name`", n + 1))?;
        let name = name.strip_prefix([' ', '*']).unwrap_or(name);
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("SHA256SUMS line {}: bad hash", n + 1));
        }
        if name.is_empty() || name.contains('/') || name.contains('\\') || name == ".." {
            return Err(format!("SHA256SUMS line {}: bad file name {name:?}", n + 1));
        }
        out.push((hash.to_ascii_lowercase(), name.to_string()));
    }
    Ok(out)
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Lints a uuu script: only `uuu_version`, `SDP: boot`, `SDP: write`, `SDP: jump`, comments and
/// blank lines. Anything else (`FB:` flash commands, `nand`, `fuse`, …) is refused, the same
/// policy as Pr1sme's checker.
pub fn lint_uuu_script(text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut boots = 0;
    let mut jumps = 0;
    for (n, raw) in text.lines().enumerate() {
        let l = raw.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let lower = l.to_ascii_lowercase();
        let ok = if lower.starts_with("uuu_version ") {
            true
        } else if let Some(rest) = l.strip_prefix("SDP: ") {
            let words: Vec<&str> = rest.split_whitespace().collect();
            match words.first().copied() {
                Some("boot") => {
                    boots += 1;
                    words.contains(&"-f")
                }
                Some("write") => words.contains(&"-f") && words.contains(&"-addr"),
                Some("jump") => {
                    jumps += 1;
                    true
                }
                _ => false,
            }
        } else {
            false
        };
        let forbidden = [
            "nand", "fuse", "fb:", "fastboot", "mmc", "ucmd", "acmd", "pmic",
        ]
        .iter()
        .any(|w| lower.contains(w));
        if !ok || forbidden {
            problems.push(format!("ramboot.uu line {}: not a RAM load: {l}", n + 1));
        }
    }
    if boots != 1 || jumps != 1 {
        problems.push(format!(
            "ramboot.uu: expected one `SDP: boot` and one `SDP: jump`, found {boots} and {jumps}"
        ));
    }
    problems
}

/// Checks a kit folder. Reads every file once (SHA-256); writes nothing.
pub fn check_kit(dir: &Path) -> KitReport {
    let mut r = KitReport {
        dir: dir.to_path_buf(),
        ..Default::default()
    };
    if !dir.is_dir() {
        r.problems.push(format!(
            "no kit at {} (build it in Pr1sme: tools/image/build.sh g2)",
            dir.display()
        ));
        return r;
    }
    let sums = match std::fs::read_to_string(dir.join("SHA256SUMS")) {
        Ok(t) => t,
        Err(_) => {
            r.problems
                .push(format!("{} has no SHA256SUMS", dir.display()));
            return r;
        }
    };
    let sums = match parse_sums(&sums) {
        Ok(s) => s,
        Err(e) => {
            r.problems.push(e);
            return r;
        }
    };
    for (hash, name) in &sums {
        match sha256_file(&dir.join(name)) {
            Ok(h) if &h == hash => {}
            Ok(_) => r.problems.push(format!("{name} does not match SHA256SUMS")),
            Err(e) => r.problems.push(format!("{name}: {e}")),
        }
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut extra: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "SHA256SUMS" && !sums.iter().any(|(_, s)| s == n))
            .collect();
        extra.sort();
        for n in extra {
            r.problems.push(format!("{n} is not listed in SHA256SUMS"));
        }
    }
    for f in REQUIRED {
        if !sums.iter().any(|(_, s)| s == f) {
            r.problems.push(format!("the kit has no {f}"));
        }
    }
    if let Ok(t) = std::fs::read_to_string(dir.join("KIT-INFO")) {
        r.info = t
            .lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect();
    }
    if let Ok(t) = std::fs::read_to_string(dir.join("ramboot.uu")) {
        r.problems.extend(lint_uuu_script(&t));
    }
    for f in &REQUIRED[..4] {
        if let Ok(m) = std::fs::metadata(dir.join(f)) {
            r.loads.push((f.to_string(), m.len()));
        }
    }
    r
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_dir;

    pub const GOOD_UU: &str = "uuu_version 1.5.0\n# comment\n\
SDP: boot -f u-boot-dtb.imx -nojump\n\
SDP: write -f zImage -addr 0x80800000\n\
SDP: write -f imx6ull-hp-prime-g2.dtb -addr 0x83000000\n\
SDP: write -f rootfs.cpio.uboot -addr 0x88000000\n\
SDP: jump -f u-boot-dtb.imx -ivt\n";

    /// A small but complete kit with a correct SHA256SUMS.
    pub fn make_kit(name: &str) -> PathBuf {
        let d = test_dir(name);
        for f in REQUIRED {
            let body = match f {
                "ramboot.uu" => GOOD_UU.to_string(),
                "KIT-INFO" => "Pr1sme G2 RAM-boot kit (test)\nsource: 0000000\n".into(),
                _ => format!("{f} contents"),
            };
            std::fs::write(d.join(f), body).unwrap();
        }
        let sums: String = REQUIRED
            .iter()
            .map(|f| format!("{}  {f}\n", sha256_file(&d.join(f)).unwrap()))
            .collect();
        std::fs::write(d.join("SHA256SUMS"), sums).unwrap();
        d
    }

    #[test]
    fn sha256_known_value() {
        let d = test_dir("sha");
        std::fs::write(d.join("abc"), "abc").unwrap();
        assert_eq!(
            sha256_file(&d.join("abc")).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sums_parsing() {
        let h = "a".repeat(64);
        let s = parse_sums(&format!("{h}  zImage\n{h} *KIT-INFO\n\n")).unwrap();
        assert_eq!(s[1].1, "KIT-INFO");
        assert!(parse_sums("abc  zImage").is_err());
        assert!(parse_sums(&format!("{h}  ../etc/passwd")).is_err());
    }

    #[test]
    fn good_kit_passes() {
        let d = make_kit("kit-good");
        let r = check_kit(&d);
        assert!(r.ok(), "{:?}", r.problems);
        assert_eq!(r.loads.len(), 4);
        assert_eq!(r.info[0], "Pr1sme G2 RAM-boot kit (test)");
    }

    #[test]
    fn tampered_or_extra_files_fail() {
        let d = make_kit("kit-bad");
        std::fs::write(d.join("zImage"), "changed").unwrap();
        std::fs::write(d.join("extra.bin"), "x").unwrap();
        let r = check_kit(&d);
        assert!(r
            .problems
            .iter()
            .any(|p| p.contains("zImage does not match")));
        assert!(r
            .problems
            .iter()
            .any(|p| p.contains("extra.bin is not listed")));
    }

    #[test]
    fn missing_kit_or_sums() {
        assert!(!check_kit(Path::new("/nonexistent/kit")).ok());
        let d = test_dir("kit-nosums");
        assert!(check_kit(&d).problems[0].contains("no SHA256SUMS"));
    }

    #[test]
    fn uuu_lint() {
        assert!(lint_uuu_script(GOOD_UU).is_empty());
        for bad in [
            "FB: ucmd nand erase.chip",
            "SDP: write -f x -addr 1 # fuse",
            "FBK: ucmd kobs-ng init",
            "SDP: erase",
        ] {
            let p = lint_uuu_script(&format!("{GOOD_UU}{bad}\n"));
            assert!(!p.is_empty(), "{bad} accepted");
        }
        assert!(!lint_uuu_script("uuu_version 1.5.0\n").is_empty());
    }
}
