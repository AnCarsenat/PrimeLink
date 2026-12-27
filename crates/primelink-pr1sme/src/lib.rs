//! The guided first test of [Pr1sme](https://github.com/AnCarsenat/prisme) on an HP Prime G2:
//! a RAM boot over USB that writes nothing to the calculator (Pr1sme `docs/GUIDE.md`, "First test
//! on a G2").
//!
//! This crate holds everything the CLI (`primelink pr1sme …`) and the GUI share, so it is tested
//! once:
//!
//! - [`check`]: read-only host checks (kit, uuu, USB permissions, free disk), each with a fix;
//! - [`kit`]: the kit's integrity (SHA256SUMS) and a lint of its uuu script;
//! - [`usb`]: USB device listing from sysfs or `lsusb` output;
//! - [`wizard`]: the step machine and the text of every step;
//! - [`host`]: what touches the outside world (USB scan, running Pr1sme's `ramboot.sh`), with a
//!   simulated host for `--dry-run` that never starts any program;
//! - [`report`]: the report folder and the summary the guide asks for.
//!
//! PrimeLink never speaks the i.MX Serial Download Protocol itself: the real run hands over to
//! Pr1sme's own `tools/g2/ramboot/ramboot.sh`, which re-checks the kit, asks for its own typed
//! confirmation and runs NXP's uuu. Nothing here writes the calculator's NAND, fuses or PMIC.

pub mod check;
pub mod host;
pub mod kit;
pub mod report;
pub mod udev;
pub mod usb;
pub mod wizard;

use std::path::{Path, PathBuf};

/// i.MX6ULL boot ROM in Serial Download mode ("SE Blank 6ULL").
pub const SDP_ID: (u16, u16) = (0x15a2, 0x0080);
/// The USB serial console of U-Boot and of Pr1sme's Linux (CDC ACM gadget).
pub const CONSOLE_ID: (u16, u16) = (0x0525, 0xa4a7);
/// HP Prime G2 running HP OS (not in Serial Download mode).
pub const HP_G2_ID: (u16, u16) = (0x03f0, 0x2441);

/// Source photo of the BOOT_MODE1 pad (zephray, prinux; Pr1sme `docs/HARDWARE.md` §1). Linked,
/// never copied into the repository.
pub const SDP_PHOTO_URL: &str =
    "https://www.zephray.me/uploads/blog/2019/1565879188956-sdp-mode.jpg";
/// Where reports go.
pub const ISSUES_URL: &str = "https://github.com/AnCarsenat/prisme/issues/new";
pub const GUIDE_URL: &str =
    "https://github.com/AnCarsenat/prisme/blob/main/docs/GUIDE.md#first-test-on-a-g2-ram-boot-nothing-written";

/// Folders searched for the step photos ([`wizard::PHOTOS`]), in order: `$PRIMELINK_PR1SME_PHOTOS`,
/// `pr1sme-photos/` next to the program, `../share/primelink/pr1sme-photos/` (AppImage and
/// system installs), `extra` (e.g. the user's data folder), then the source tree's
/// `docs/pr1sme/photos/` (development builds).
pub fn photo_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::var_os("PRIMELINK_PR1SME_PHOTOS").filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        v.push(exe_dir.join("pr1sme-photos"));
        v.push(exe_dir.join("../share/primelink/pr1sme-photos"));
    }
    v.extend(extra.iter().cloned());
    v.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/pr1sme/photos"));
    v
}

/// The photo for a slot: its exact file name, or the same name with another image extension
/// (`.jpg`, `.jpeg`, `.png`), in the first folder that has one.
pub fn find_photo(file: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let stem = Path::new(file).file_stem()?.to_string_lossy().into_owned();
    dirs.iter().find_map(|d| {
        std::iter::once(file.to_string())
            .chain(["jpg", "jpeg", "png"].iter().map(|e| format!("{stem}.{e}")))
            .map(|n| d.join(n))
            .find(|p| p.is_file())
    })
}

/// The phrase typed to start the RAM boot (the same one `ramboot.sh` asks for).
pub const CONFIRM_PHRASE: &str = "RAM BOOT";

/// Pr1sme's cache folder: `$PRISME_CACHE`, else `~/.cache/prisme` (as Pr1sme's scripts do).
pub fn prisme_cache(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(c) = std::env::var_os("PRISME_CACHE").filter(|c| !c.is_empty()) {
        return Some(PathBuf::from(c));
    }
    home.map(|h| h.join(".cache/prisme"))
}

/// Pr1sme's default kit folder: `<cache>/image/out-g2/kit`.
pub fn default_kit(home: Option<&Path>) -> Option<PathBuf> {
    prisme_cache(home).map(|c| c.join("image/out-g2/kit"))
}

/// The Pr1sme repository given by `$PRISME_REPO`, if any.
pub fn env_prisme_repo() -> Option<PathBuf> {
    std::env::var_os("PRISME_REPO")
        .filter(|c| !c.is_empty())
        .map(PathBuf::from)
}

/// A Pr1sme source checkout: where `ramboot.sh` and `check.sh` live.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrismeRepo {
    pub root: PathBuf,
}

impl PrismeRepo {
    pub const RAMBOOT: &'static str = "tools/g2/ramboot/ramboot.sh";
    pub const CHECK: &'static str = "tools/g2/check.sh";
    pub const BUILD_UUU: &'static str = "tools/g2/ramboot/build-uuu.sh";

    /// Accepts a folder only if it has the G2 kit scripts.
    pub fn open(root: &Path) -> Result<Self, String> {
        for s in [Self::RAMBOOT, Self::CHECK] {
            if !root.join(s).is_file() {
                return Err(format!(
                    "{} is not a Pr1sme checkout: {s} is missing \
                     (git clone https://github.com/AnCarsenat/prisme)",
                    root.display()
                ));
            }
        }
        Ok(Self {
            root: std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()),
        })
    }

    pub fn ramboot(&self) -> PathBuf {
        self.root.join(Self::RAMBOOT)
    }

    pub fn check_script(&self) -> PathBuf {
        self.root.join(Self::CHECK)
    }

    /// The uuu commit `build-uuu.sh` pins (`UUU_COMMIT=…`), if readable.
    pub fn pinned_uuu_commit(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.root.join(Self::BUILD_UUU)).ok()?;
        parse_assignment(&text, "UUU_COMMIT")
    }
}

/// `NAME=value` at the start of a shell line.
fn parse_assignment(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.trim().strip_prefix(name)?.strip_prefix('=')?;
        let v = v.trim().trim_matches(['"', '\'']);
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// The effective user id (None where it has no meaning).
pub fn euid() -> Option<u32> {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and cannot fail.
        Some(unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Refusal used by every entry point: the kit and the ROM must be reachable as a normal user.
pub fn refuse_root(euid: Option<u32>) -> Result<(), String> {
    if euid == Some(0) {
        return Err(format!(
            "do not run this as root. Give your user access with the udev rule instead:\n{}",
            udev::RULES
        ));
    }
    Ok(())
}

/// A fresh, empty folder for one test.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!(
        "primelink-pr1sme-test-{}-{n}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment() {
        let t = "set -e\nUUU_TAG=uuu_1.5.243\nUUU_COMMIT=230f1b15\nX=1";
        assert_eq!(
            parse_assignment(t, "UUU_COMMIT").as_deref(),
            Some("230f1b15")
        );
        assert_eq!(parse_assignment(t, "UUU"), None);
    }

    #[test]
    fn photo_lookup() {
        let a = test_dir("photos-a");
        let b = test_dir("photos-b");
        std::fs::write(b.join("g2-03-boot-mode1-pad.png"), "png").unwrap();
        let dirs = vec![a.clone(), b.clone()];
        assert_eq!(
            find_photo("g2-03-boot-mode1-pad.jpg", &dirs),
            Some(b.join("g2-03-boot-mode1-pad.png"))
        );
        std::fs::write(a.join("g2-03-boot-mode1-pad.jpg"), "jpg").unwrap();
        assert_eq!(
            find_photo("g2-03-boot-mode1-pad.jpg", &dirs),
            Some(a.join("g2-03-boot-mode1-pad.jpg"))
        );
        assert_eq!(find_photo("g2-01-back-cover.jpg", &dirs), None);
        assert!(photo_dirs(&[])
            .last()
            .unwrap()
            .ends_with("docs/pr1sme/photos"));
    }

    #[test]
    fn root_refused() {
        assert!(refuse_root(Some(0)).is_err());
        assert!(refuse_root(Some(1000)).is_ok());
        assert!(refuse_root(None).is_ok());
    }

    #[test]
    fn repo_needs_scripts() {
        let d = test_dir("repo");
        assert!(PrismeRepo::open(&d).is_err());
        std::fs::create_dir_all(d.join("tools/g2/ramboot")).unwrap();
        std::fs::write(d.join(PrismeRepo::RAMBOOT), "").unwrap();
        std::fs::write(d.join(PrismeRepo::CHECK), "").unwrap();
        std::fs::write(d.join(PrismeRepo::BUILD_UUU), "UUU_COMMIT=abc\n").unwrap();
        let r = PrismeRepo::open(&d).unwrap();
        assert_eq!(r.pinned_uuu_commit().as_deref(), Some("abc"));
    }
}
