//! What the wizard does to the outside world, behind one trait: list USB devices, wait, and hand
//! over to Pr1sme's `ramboot.sh`. [`RealHost`] is only built for a real run; [`SimHost`] is the
//! `--dry-run` host: a calculator that "appears" after a few polls, and a RAM boot that only writes
//! a sample log. `SimHost` never starts a program.

use crate::usb::{self, UsbDevice};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the RAM boot needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RambootPlan {
    /// Pr1sme's `tools/g2/ramboot/ramboot.sh` (None in a dry run without a checkout).
    pub script: Option<PathBuf>,
    pub kit: PathBuf,
    /// Working folder: `ramboot.sh` writes its console log here.
    pub report_dir: PathBuf,
}

impl RambootPlan {
    /// The command as the user could type it.
    pub fn command_line(&self) -> String {
        let script = self
            .script
            .as_ref()
            .map(|s| s.display().to_string())
            .unwrap_or_else(|| "<pr1sme>/tools/g2/ramboot/ramboot.sh".into());
        format!(
            "cd {} && bash {script} --kit {}",
            shell_quote(&self.report_dir),
            shell_quote(&self.kit)
        )
    }
}

fn shell_quote(p: &Path) -> String {
    let s = p.display().to_string();
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+~".contains(c))
    {
        s
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub success: bool,
    pub code: Option<i32>,
    pub simulated: bool,
}

pub trait Host {
    fn scan_usb(&mut self) -> Vec<UsbDevice>;
    fn sleep(&mut self, d: Duration);
    /// Runs the RAM boot (blocks until the console is closed).
    fn run_ramboot(&mut self, plan: &RambootPlan) -> std::io::Result<Outcome>;
    fn simulated(&self) -> bool;
}

/// The real computer: sysfs for USB, and `bash ramboot.sh` with the terminal handed over.
pub struct RealHost {
    pub sysfs: PathBuf,
}

impl Default for RealHost {
    fn default() -> Self {
        Self {
            sysfs: PathBuf::from("/sys/bus/usb/devices"),
        }
    }
}

impl Host for RealHost {
    fn scan_usb(&mut self) -> Vec<UsbDevice> {
        usb::scan_sysfs(&self.sysfs)
    }

    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }

    fn run_ramboot(&mut self, plan: &RambootPlan) -> std::io::Result<Outcome> {
        crate::refuse_root(crate::euid()).map_err(std::io::Error::other)?;
        let script = plan
            .script
            .as_ref()
            .ok_or_else(|| std::io::Error::other("no Pr1sme checkout given (--prisme DIR)"))?;
        // Pr1sme's script does the rest: kit check again, exactly one 15a2:0080, its own typed
        // confirmation, uuu on ramboot.uu (RAM loads and a jump only), then the console.
        // Absolute paths: the script runs in the report folder.
        let script = std::fs::canonicalize(script)?;
        let kit = std::fs::canonicalize(&plan.kit)?;
        let status = std::process::Command::new("bash")
            .arg(script)
            .arg("--kit")
            .arg(kit)
            .current_dir(&plan.report_dir)
            .status()?;
        Ok(Outcome {
            success: status.success(),
            code: status.code(),
            simulated: false,
        })
    }

    fn simulated(&self) -> bool {
        false
    }
}

/// `--dry-run`: no USB, no program started.
pub struct SimHost {
    /// The simulated calculator shows up at this poll (None: never, to walk the timeout path).
    pub appear_after: Option<u32>,
    pub polls: u32,
    /// Set when the "RAM boot" ran.
    pub ran: Option<RambootPlan>,
}

impl SimHost {
    pub fn new(appear_after: Option<u32>) -> Self {
        Self {
            appear_after,
            polls: 0,
            ran: None,
        }
    }

    pub fn device() -> UsbDevice {
        UsbDevice {
            vid: crate::SDP_ID.0,
            pid: crate::SDP_ID.1,
            bus: 1,
            dev: 42,
            product: Some("SE Blank 6ULL (simulated)".into()),
            sysname: Some("1-1".into()),
        }
    }
}

/// The sample console written by a dry run, so the report step has something to read.
pub const SIMULATED_LOG: &str = "\
== SIMULATED by primelink pr1sme ramboot --dry-run: no calculator was involved ==
U-Boot 2026.10 (simulated)
hab_status: (simulated) No HAB Events Found!
SRC_SBMR1 (simulated) 0x00000000  SRC_SBMR2 (simulated) 0x01000000
md.l 0x021bc400 (simulated)
i2c probe (bus 0, simulated): Valid chip addresses: 08
i2c probe (bus 1, simulated): Valid chip addresses: 5D
PF1550 (simulated): device id 0x7c, charger status read
Linux version 6.18 (simulated)
imx-keypad (simulated) registered
Goodix-TS (simulated) found
";

impl Host for SimHost {
    fn scan_usb(&mut self) -> Vec<UsbDevice> {
        self.polls += 1;
        match self.appear_after {
            Some(n) if self.polls >= n => vec![Self::device()],
            _ => Vec::new(),
        }
    }

    fn sleep(&mut self, _d: Duration) {}

    fn run_ramboot(&mut self, plan: &RambootPlan) -> std::io::Result<Outcome> {
        std::fs::write(
            plan.report_dir.join("g2-ramboot-SIMULATED.log"),
            SIMULATED_LOG,
        )?;
        self.ran = Some(plan.clone());
        Ok(Outcome {
            success: true,
            code: Some(0),
            simulated: true,
        })
    }

    fn simulated(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes() {
        let p = RambootPlan {
            script: Some("/src/prisme/tools/g2/ramboot/ramboot.sh".into()),
            kit: "/home/u/.cache/prisme/image/out-g2/kit".into(),
            report_dir: "/home/u/My Reports/g2".into(),
        };
        assert_eq!(
            p.command_line(),
            "cd '/home/u/My Reports/g2' && bash /src/prisme/tools/g2/ramboot/ramboot.sh \
             --kit /home/u/.cache/prisme/image/out-g2/kit"
        );
    }

    #[test]
    fn sim_appears_after_n_polls() {
        let mut h = SimHost::new(Some(3));
        assert!(h.scan_usb().is_empty());
        assert!(h.scan_usb().is_empty());
        assert_eq!(h.scan_usb(), vec![SimHost::device()]);
        let mut never = SimHost::new(None);
        assert!((0..100).all(|_| never.scan_usb().is_empty()));
    }
}
