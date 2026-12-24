//! `primelink pr1sme check`: read-only checks of this computer before the first G2 test. Facts
//! are gathered once ([`gather`]); [`evaluate`] turns them into a report and is pure, so every
//! verdict is unit-tested with made-up facts.

use crate::kit::{check_kit, KitReport};
use crate::udev;
use crate::usb::{self, UsbDevice};
use crate::PrismeRepo;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    /// Works, but read the note.
    Warn,
    /// Blocks the RAM boot.
    Fail,
    /// For information.
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
    /// What to do about it (printed; PrimeLink never runs it).
    pub fix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub items: Vec<Item>,
}

impl Report {
    /// No item blocks the RAM boot.
    pub fn ready(&self) -> bool {
        !self.items.iter().any(|i| i.status == Status::Fail)
    }

    pub fn item(&self, name: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.name == name)
    }

    /// Plain-text rendering (CLI, report file).
    pub fn render(&self) -> String {
        let mut s = String::new();
        for i in &self.items {
            let tag = match i.status {
                Status::Ok => "ok  ",
                Status::Warn => "warn",
                Status::Fail => "FAIL",
                Status::Info => "info",
            };
            s.push_str(&format!("[{tag}] {:<14} {}\n", i.name, i.detail));
            if let Some(f) = &i.fix {
                for l in f.lines() {
                    s.push_str(&format!("         {l}\n"));
                }
            }
        }
        s.push_str(if self.ready() {
            "\nReady for the RAM boot (nothing is written to the calculator).\n"
        } else {
            "\nNot ready: fix the FAIL lines above first. Nothing was sent to any device.\n"
        });
        s
    }
}

/// Result of Pr1sme's `tools/g2/check.sh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptResult {
    pub ok: bool,
    /// Last lines of its output.
    pub tail: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UuuState {
    pub path: PathBuf,
    pub built: bool,
    /// Commit recorded at build time (`install/VERSION`).
    pub version: Option<String>,
    /// Commit pinned by the Pr1sme checkout's `build-uuu.sh`.
    pub pinned: Option<String>,
}

/// Everything the checks look at.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub euid: Option<u32>,
    pub linux: bool,
    pub kit: KitReport,
    pub repo: Option<Result<PrismeRepo, String>>,
    pub repo_check: Option<ScriptResult>,
    pub uuu: UuuState,
    /// Programs looked up in PATH, and whether they were found.
    pub programs: Vec<(&'static str, bool)>,
    pub rule_files: Vec<(PathBuf, String)>,
    pub groups: Vec<String>,
    /// Free space (KiB) where reports are saved.
    pub free_kib: Option<u64>,
    pub report_dir: PathBuf,
    pub usb: Vec<UsbDevice>,
}

/// Programs `ramboot.sh`, `check.sh` and `console.py` need.
pub const RUNTIME_PROGRAMS: [&str; 3] = ["bash", "python3", "sha256sum"];
/// What `build-uuu.sh` needs, if uuu is not built yet.
pub const UUU_BUILD_PROGRAMS: [&str; 5] = ["git", "cmake", "c++", "pkg-config", "make"];
/// Minimum free space for a report folder (logs are small; this is generous).
pub const MIN_FREE_KIB: u64 = 50 * 1024;

pub struct Options {
    pub kit: PathBuf,
    pub repo: Option<PathBuf>,
    /// Run Pr1sme's `check.sh` (builds its checker with cargo the first time).
    pub run_repo_check: bool,
    pub cache: Option<PathBuf>,
    pub report_dir: PathBuf,
}

/// Collects the facts. Reads files, runs `id -Gn`, `df -Pk` and, when asked, Pr1sme's
/// `check.sh`. Never opens a USB device.
pub fn gather(o: &Options) -> Facts {
    let repo = o.repo.as_deref().map(PrismeRepo::open);
    let kit = check_kit(&o.kit);
    let repo_check = match (&repo, o.run_repo_check) {
        (Some(Ok(r)), true) => Some(run_check_script(r, &o.kit)),
        _ => None,
    };
    let uuu_path = o
        .cache
        .clone()
        .unwrap_or_default()
        .join("uuu/install/bin/uuu");
    let uuu = UuuState {
        built: o.cache.is_some() && is_executable(&uuu_path),
        version: uuu_path
            .parent()
            .and_then(Path::parent)
            .and_then(|p| std::fs::read_to_string(p.join("VERSION")).ok())
            .map(|s| s.trim().to_string()),
        pinned: repo
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(PrismeRepo::pinned_uuu_commit),
        path: uuu_path,
    };
    let programs = RUNTIME_PROGRAMS
        .iter()
        .chain(UUU_BUILD_PROGRAMS.iter())
        .map(|p| (*p, find_in_path(p).is_some()))
        .collect();
    let dirs: Vec<PathBuf> = udev::RULE_DIRS.iter().map(PathBuf::from).collect();
    let free_dir = existing_ancestor(&o.report_dir);
    Facts {
        euid: crate::euid(),
        linux: cfg!(target_os = "linux"),
        kit,
        repo,
        repo_check,
        uuu,
        programs,
        rule_files: udev::read_rule_files(&dirs),
        groups: command_output("id", &["-Gn"])
            .map(|s| s.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default(),
        free_kib: free_dir.and_then(|d| {
            command_output("df", &["-Pk", &d.to_string_lossy()]).and_then(|t| parse_df(&t))
        }),
        report_dir: o.report_dir.clone(),
        usb: usb::scan_sysfs(Path::new("/sys/bus/usb/devices")),
    }
}

fn run_check_script(repo: &PrismeRepo, kit: &Path) -> ScriptResult {
    let out = Command::new("bash")
        .arg(repo.check_script())
        .arg(kit)
        .env(
            "CARGO_BUILD_JOBS",
            std::env::var("CARGO_BUILD_JOBS").unwrap_or_else(|_| "3".into()),
        )
        .output();
    match out {
        Ok(o) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let lines: Vec<String> = text.lines().map(str::to_string).collect();
            let tail = lines[lines.len().saturating_sub(8)..].to_vec();
            ScriptResult {
                ok: o.status.success(),
                tail,
            }
        }
        Err(e) => ScriptResult {
            ok: false,
            tail: vec![format!("could not run bash: {e}")],
        },
    }
}

fn command_output(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn existing_ancestor(p: &Path) -> Option<&Path> {
    p.ancestors().find(|a| a.is_dir())
}

/// `df -Pk DIR` → available KiB (4th column of the second line).
pub fn parse_df(text: &str) -> Option<u64> {
    text.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

pub fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}

/// Turns facts into the report. Pure.
pub fn evaluate(f: &Facts) -> Report {
    let mut items = Vec::new();
    let mut push = |name, status, detail: String, fix: Option<String>| {
        items.push(Item {
            name,
            status,
            detail,
            fix,
        })
    };

    match f.euid {
        Some(0) => push(
            "user",
            Status::Fail,
            "running as root".into(),
            Some("Run PrimeLink as your normal user; the udev rule below gives it access.".into()),
        ),
        _ => push("user", Status::Ok, "not root".into(), None),
    }

    if f.linux {
        push("system", Status::Ok, "Linux".into(), None);
    } else {
        push(
            "system",
            Status::Fail,
            "the RAM-boot kit runs on Linux only".into(),
            Some("Use a Linux computer (a live USB stick works) for this first test.".into()),
        );
    }

    if f.kit.ok() {
        let first = f.kit.info.first().cloned().unwrap_or_default();
        push(
            "kit",
            Status::Ok,
            format!(
                "{} — every file matches SHA256SUMS; {first}",
                f.kit.dir.display()
            ),
            None,
        );
    } else {
        push(
            "kit",
            Status::Fail,
            f.kit.problems.join("; "),
            Some(
                "Rebuild the kit in your Pr1sme checkout: tools/image/build.sh g2 \
                 (it ends with \"G2 kit check passed\"), or point --kit at it."
                    .into(),
            ),
        );
    }

    match &f.repo {
        None => push(
            "pr1sme repo",
            Status::Warn,
            "not given: `pr1sme ramboot` needs it (it runs Pr1sme's ramboot.sh)".into(),
            Some(
                "git clone https://github.com/AnCarsenat/prisme, then pass --prisme DIR \
                 or set PRISME_REPO=DIR."
                    .into(),
            ),
        ),
        Some(Err(e)) => push("pr1sme repo", Status::Fail, e.clone(), None),
        Some(Ok(r)) => push(
            "pr1sme repo",
            Status::Ok,
            r.root.display().to_string(),
            None,
        ),
    }

    match &f.repo_check {
        Some(r) if r.ok => push(
            "kit rules",
            Status::Ok,
            "Pr1sme's tools/g2/check.sh passed".into(),
            None,
        ),
        Some(r) => push(
            "kit rules",
            Status::Fail,
            format!("Pr1sme's tools/g2/check.sh failed:\n{}", r.tail.join("\n")),
            Some(
                "Do not use this kit. Rebuild it (tools/image/build.sh g2) and report the output."
                    .into(),
            ),
        ),
        None if matches!(f.repo, Some(Ok(_))) => push(
            "kit rules",
            Status::Info,
            "Pr1sme's check.sh not run (ramboot.sh runs it before anything touches USB)".into(),
            None,
        ),
        None => {}
    }

    let has = |p: &str| f.programs.iter().any(|(n, ok)| *n == p && *ok);
    let missing_rt: Vec<&str> = RUNTIME_PROGRAMS
        .iter()
        .copied()
        .filter(|p| !has(p))
        .collect();
    if missing_rt.is_empty() {
        push(
            "programs",
            Status::Ok,
            RUNTIME_PROGRAMS.join(", ").to_string(),
            None,
        );
    } else {
        push(
            "programs",
            Status::Fail,
            format!("missing: {}", missing_rt.join(", ")),
            Some("Install them with your distribution's package manager.".into()),
        );
    }

    let current = f.uuu.built
        && match (&f.uuu.version, &f.uuu.pinned) {
            (Some(v), Some(p)) => v == p,
            (_, None) => true,
            (None, Some(_)) => false,
        };
    if current {
        push(
            "uuu",
            Status::Ok,
            format!("built: {}", f.uuu.path.display()),
            None,
        );
    } else {
        let missing: Vec<&str> = UUU_BUILD_PROGRAMS
            .iter()
            .copied()
            .filter(|p| !has(p))
            .collect();
        let what = if f.uuu.built {
            "built, but not the version Pr1sme pins: ramboot.sh rebuilds it"
        } else {
            "not built yet: ramboot.sh builds it into Pr1sme's cache (a few minutes, no sudo)"
        };
        let fix = "It needs git, cmake, a C++ compiler, pkg-config and the development files of \
                   libusb-1.0, libzstd, bzip2, zlib and openssl. You can build it now: \
                   tools/g2/ramboot/build-uuu.sh in the Pr1sme checkout.";
        if missing.is_empty() {
            push("uuu", Status::Warn, what.into(), Some(fix.into()));
        } else {
            push(
                "uuu",
                Status::Fail,
                format!("{what}; missing: {}", missing.join(", ")),
                Some(fix.into()),
            );
        }
    }

    let rule_fix = format!(
        "Install the udev rule once (needs sudo, your decision):\n{}\nRule:\n{}",
        udev::install_commands(),
        udev::RULES
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
    );
    match udev::find_rule(&f.rule_files, crate::SDP_ID) {
        Some(p) => push(
            "usb access",
            Status::Ok,
            format!("15a2:0080 rule in {}", p.display()),
            None,
        ),
        None => push(
            "usb access",
            Status::Fail,
            "no udev rule for the i.MX ROM (15a2:0080): uuu would need root".into(),
            Some(rule_fix.clone()),
        ),
    }

    let serial_group = f.groups.iter().find(|g| *g == "uucp" || *g == "dialout");
    match (
        udev::find_rule(&f.rule_files, crate::CONSOLE_ID),
        serial_group,
    ) {
        (Some(p), _) => push(
            "console",
            Status::Ok,
            format!("0525:a4a7 rule in {}", p.display()),
            None,
        ),
        (None, Some(g)) => push("console", Status::Ok, format!("you are in group {g}"), None),
        (None, None) => push(
            "console",
            Status::Warn,
            "no access rule for the USB console (0525:a4a7, /dev/ttyACM*)".into(),
            Some(
                format!(
                "Either install the udev rule above (it covers the console too), or add your user \
                 to the serial group: sudo usermod -aG uucp $USER (Arch) or dialout (Debian, \
                 Ubuntu), then log out and in.\n\n{}",
                if udev::find_rule(&f.rule_files, crate::SDP_ID).is_some() {
                    rule_fix
                } else {
                    String::new()
                }
            )
                .trim_end()
                .to_string(),
            ),
        ),
    }

    match f.free_kib {
        Some(k) if k >= MIN_FREE_KIB => push(
            "disk",
            Status::Ok,
            format!(
                "{} MiB free for reports ({})",
                k / 1024,
                f.report_dir.display()
            ),
            None,
        ),
        Some(k) => push(
            "disk",
            Status::Fail,
            format!("only {} MiB free at {}", k / 1024, f.report_dir.display()),
            Some("Free some space or choose another folder with --out.".into()),
        ),
        None => push("disk", Status::Info, "free space unknown".into(), None),
    }

    let sdp = f.usb.iter().filter(|d| d.id() == crate::SDP_ID).count();
    let hp = f.usb.iter().any(|d| d.id() == crate::HP_G2_ID);
    let detail = match (sdp, hp) {
        (0, false) => "no calculator connected (fine for now)".to_string(),
        (0, true) => "an HP Prime G2 in HP OS is connected (not in Serial Download mode)".into(),
        (1, _) => "a calculator in Serial Download mode (15a2:0080) is connected".into(),
        (n, _) => format!("{n} devices 15a2:0080 are connected: keep only the calculator"),
    };
    push(
        "usb now",
        if sdp > 1 { Status::Warn } else { Status::Info },
        detail,
        None,
    );

    Report { items }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::tests::make_kit;

    fn good_facts() -> Facts {
        let kit = make_kit("check-good");
        Facts {
            euid: Some(1000),
            linux: true,
            kit: check_kit(&kit),
            repo: Some(Ok(PrismeRepo {
                root: "/src/prisme".into(),
            })),
            repo_check: Some(ScriptResult {
                ok: true,
                tail: vec![],
            }),
            uuu: UuuState {
                path: "/c/uuu/install/bin/uuu".into(),
                built: true,
                version: Some("abc".into()),
                pinned: Some("abc".into()),
            },
            programs: RUNTIME_PROGRAMS
                .iter()
                .chain(UUU_BUILD_PROGRAMS.iter())
                .map(|p| (*p, true))
                .collect(),
            rule_files: vec![(
                "/etc/udev/rules.d/71-pr1sme-g2.rules".into(),
                udev::RULES.into(),
            )],
            groups: vec!["wheel".into()],
            free_kib: Some(10 * 1024 * 1024),
            report_dir: "/home/u/reports".into(),
            usb: vec![],
        }
    }

    fn status(r: &Report, name: &str) -> Status {
        r.item(name)
            .unwrap_or_else(|| panic!("no item {name}"))
            .status
    }

    #[test]
    fn all_good() {
        let r = evaluate(&good_facts());
        assert!(r.ready(), "{}", r.render());
        assert!(r.render().contains("Ready for the RAM boot"));
    }

    #[test]
    fn root_and_non_linux_fail() {
        let mut f = good_facts();
        f.euid = Some(0);
        f.linux = false;
        let r = evaluate(&f);
        assert_eq!(status(&r, "user"), Status::Fail);
        assert_eq!(status(&r, "system"), Status::Fail);
        assert!(!r.ready());
    }

    #[test]
    fn missing_udev_rule_prints_the_rule() {
        let mut f = good_facts();
        f.rule_files.clear();
        let r = evaluate(&f);
        let i = r.item("usb access").unwrap();
        assert_eq!(i.status, Status::Fail);
        let fix = i.fix.as_deref().unwrap();
        assert!(fix.contains("ATTR{idVendor}==\"15a2\""));
        assert!(fix.contains("sudo tee /etc/udev/rules.d/71-pr1sme-g2.rules"));
        assert_eq!(status(&r, "console"), Status::Warn);
        assert!(r.render().contains("Not ready"));
    }

    #[test]
    fn console_via_group() {
        let mut f = good_facts();
        f.rule_files = vec![(
            "/etc/udev/rules.d/70-imx-sdp.rules".into(),
            "SUBSYSTEM==\"usb\", ATTR{idVendor}==\"15a2\", ATTR{idProduct}==\"0080\", MODE=\"0660\"".into(),
        )];
        f.groups = vec!["uucp".into()];
        let r = evaluate(&f);
        assert_eq!(status(&r, "usb access"), Status::Ok);
        assert_eq!(status(&r, "console"), Status::Ok);
    }

    #[test]
    fn kit_and_repo_check_failures() {
        let mut f = good_facts();
        f.kit
            .problems
            .push("zImage does not match SHA256SUMS".into());
        f.repo_check = Some(ScriptResult {
            ok: false,
            tail: vec!["a safety rule failed".into()],
        });
        let r = evaluate(&f);
        assert_eq!(status(&r, "kit"), Status::Fail);
        assert_eq!(status(&r, "kit rules"), Status::Fail);
        assert!(r
            .item("kit")
            .unwrap()
            .fix
            .as_deref()
            .unwrap()
            .contains("build.sh g2"));
    }

    #[test]
    fn repo_missing_is_a_warning() {
        let mut f = good_facts();
        f.repo = None;
        f.repo_check = None;
        let r = evaluate(&f);
        assert_eq!(status(&r, "pr1sme repo"), Status::Warn);
        assert!(r.item("kit rules").is_none());
        assert!(r.ready());
    }

    #[test]
    fn uuu_states() {
        let mut f = good_facts();
        f.uuu.version = Some("old".into());
        assert_eq!(status(&evaluate(&f), "uuu"), Status::Warn);
        f.uuu.built = false;
        assert_eq!(status(&evaluate(&f), "uuu"), Status::Warn);
        f.programs.retain(|(p, _)| *p != "cmake");
        let r = evaluate(&f);
        assert_eq!(status(&r, "uuu"), Status::Fail);
        assert!(r.item("uuu").unwrap().detail.contains("cmake"));
    }

    #[test]
    fn missing_runtime_program_and_disk() {
        let mut f = good_facts();
        f.programs.retain(|(p, _)| *p != "python3");
        f.free_kib = Some(1024);
        let r = evaluate(&f);
        assert_eq!(status(&r, "programs"), Status::Fail);
        assert_eq!(status(&r, "disk"), Status::Fail);
    }

    #[test]
    fn usb_now() {
        let mut f = good_facts();
        let sdp = UsbDevice {
            vid: 0x15a2,
            pid: 0x0080,
            bus: 1,
            dev: 2,
            product: None,
            sysname: None,
        };
        f.usb = vec![sdp.clone(), UsbDevice { dev: 3, ..sdp }];
        assert_eq!(status(&evaluate(&f), "usb now"), Status::Warn);
    }

    #[test]
    fn df_parsing() {
        let t = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                 /dev/nvme0n1p2   490617784 301234560 164353224      65% /\n";
        assert_eq!(parse_df(t), Some(164353224));
        assert_eq!(parse_df("garbage"), None);
    }

    #[cfg(unix)]
    #[test]
    fn runs_the_repo_check_script() {
        let d = crate::test_dir("repo-script");
        std::fs::create_dir_all(d.join("tools/g2/ramboot")).unwrap();
        std::fs::write(d.join(PrismeRepo::RAMBOOT), "").unwrap();
        std::fs::write(
            d.join(PrismeRepo::CHECK),
            "echo checking \"$1\"; echo 'G2 kit check passed'\n",
        )
        .unwrap();
        let r = PrismeRepo::open(&d).unwrap();
        let res = run_check_script(&r, Path::new("/k"));
        assert!(res.ok);
        assert_eq!(res.tail, vec!["checking /k", "G2 kit check passed"]);
        std::fs::write(d.join(PrismeRepo::CHECK), "echo nope >&2; exit 1\n").unwrap();
        let res = run_check_script(&r, Path::new("/k"));
        assert!(!res.ok);
        assert_eq!(res.tail, vec!["nope"]);
    }
}
