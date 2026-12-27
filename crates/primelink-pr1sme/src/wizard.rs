//! The guided RAM boot, as a step machine with the text of each step (Pr1sme `docs/GUIDE.md`,
//! "First test on a G2"). The CLI drives it with [`run`]; the GUI renders the same [`Page`]s and
//! feeds the same [`Input`]s.

use crate::host::{Host, Outcome, RambootPlan};
use crate::kit::KitReport;
use crate::usb::{classify, SdpScan, UsbDevice};
use crate::{report, CONFIRM_PHRASE, SDP_PHOTO_URL};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prepare,
    Risks,
    OpenCase,
    SdpMode,
    WaitDevice,
    Confirm,
    RamBoot,
    Report,
    ReturnToHpOs,
    Done,
}

/// The numbered steps, in order (Done is not one).
pub const STEPS: [Step; 9] = [
    Step::Prepare,
    Step::Risks,
    Step::OpenCase,
    Step::SdpMode,
    Step::WaitDevice,
    Step::Confirm,
    Step::RamBoot,
    Step::Report,
    Step::ReturnToHpOs,
];

impl Step {
    /// 1-based position, for "step 3 of 9".
    pub fn number(self) -> usize {
        STEPS
            .iter()
            .position(|s| *s == self)
            .map_or(STEPS.len(), |i| i + 1)
    }
}

/// What a step waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// The user reads and goes on.
    Continue,
    /// PrimeLink polls USB for the calculator's ROM.
    WaitUsb,
    /// The user types this exact phrase.
    Phrase(&'static str),
    /// PrimeLink hands over to `ramboot.sh` (CLI) or shows the command (GUI).
    RunRamboot,
    /// The report questions ([`report::QUESTIONS`]).
    Questions,
    /// Last step: read and finish.
    Finish,
}

/// A photo the guide wants, shown when the file exists, else as a labelled placeholder. Photos
/// are PrimeLink's own (to be taken on the project's calculator): `docs/pr1sme/photos/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhotoSlot {
    pub file: &'static str,
    pub caption: &'static str,
}

pub const PHOTOS: [PhotoSlot; 4] = [
    PhotoSlot {
        file: "g2-01-back-cover.jpg",
        caption: "Back of the G2: the screws and clips of the cover",
    },
    PhotoSlot {
        file: "g2-02-board-overview.jpg",
        caption: "The board after opening, battery still connected",
    },
    PhotoSlot {
        file: "g2-03-boot-mode1-pad.jpg",
        caption: "Close-up: the BOOT_MODE1 pad and the ground point to short it to",
    },
    PhotoSlot {
        file: "g2-04-reset-button.jpg",
        caption: "The RESET button",
    },
];

/// Our own schematic of the short (what connects to what, not where it is on the board).
pub const SDP_DIAGRAM: &str = "  BOOT_MODE1 pad ──┐
                   ├── tweezers or a thin wire: hold only while you press RESET
  ground (GND) ────┘

  USB cable in ─▶ hold the short ─▶ press + release RESET ─▶ remove the short
  then: lsusb shows  ID 15a2:0080 … SE Blank 6ULL";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub step: Step,
    pub title: &'static str,
    pub lines: Vec<String>,
    pub photos: Vec<PhotoSlot>,
    pub links: Vec<(&'static str, &'static str)>,
    pub diagram: Option<&'static str>,
    pub prompt: Prompt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Continue,
    /// One USB listing taken during [`Step::WaitDevice`].
    Usb(Vec<UsbDevice>),
    /// The wait for the calculator ran out.
    WaitTimedOut,
    /// Back to the previous step (from the wait: try the short again).
    Back,
    Typed(String),
    RambootDone(Outcome),
    ReportSaved(PathBuf),
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Moved(Step),
    /// Same step; the note explains why (or None: nothing new).
    Stayed(Option<String>),
    Cancelled(String),
}

pub struct Context {
    pub simulated: bool,
    pub kit: KitReport,
    pub plan: RambootPlan,
    pub wait: Duration,
}

pub struct Wizard {
    step: Step,
    pub ctx: Context,
    pub device: Option<UsbDevice>,
    pub outcome: Option<Outcome>,
    pub report: Option<PathBuf>,
    /// Last note from the USB wait (HP OS seen, several devices, timed out).
    pub note: Option<String>,
    cancelled: Option<String>,
}

/// What to try when the ROM does not show up (GUIDE step 5).
pub const NOT_FOUND_HELP: &str = "\
The calculator's ROM (USB 15a2:0080) did not appear. Nothing has happened to the calculator.
Try:
  - plug the cable straight into the computer (no hub); try another cable: many are charge-only;
  - hold the BOOT_MODE1 short to ground *while* you press and release RESET, then remove it;
  - make sure you short the pad from the photo, not a neighbour;
  - if the calculator starts HP OS (USB 03f0:2441), the short did not take: try again;
  - `lsusb` in another terminal must list 15a2:0080.";

impl Wizard {
    /// Refuses a kit that failed its check, except in a dry run (which says a real run would stop).
    pub fn new(ctx: Context) -> Result<Self, String> {
        if !ctx.kit.ok() && !ctx.simulated {
            return Err(format!(
                "the kit failed its check, refusing: {}",
                ctx.kit.problems.join("; ")
            ));
        }
        Ok(Self {
            step: Step::Prepare,
            ctx,
            device: None,
            outcome: None,
            report: None,
            note: None,
            cancelled: None,
        })
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn cancelled(&self) -> Option<&str> {
        self.cancelled.as_deref()
    }

    pub fn finished(&self) -> bool {
        self.step == Step::Done || self.cancelled.is_some()
    }

    fn go(&mut self, s: Step) -> Event {
        self.step = s;
        self.note = None;
        Event::Moved(s)
    }

    fn cancel(&mut self, why: &str) -> Event {
        self.cancelled = Some(why.to_string());
        Event::Cancelled(why.to_string())
    }

    /// Feeds one input. Inputs that don't fit the current step are ignored with a note.
    pub fn handle(&mut self, input: Input) -> Event {
        if self.finished() {
            return Event::Stayed(Some("the wizard is finished".into()));
        }
        use Step::*;
        match (self.step, input) {
            // After the load, quitting only closes the wizard: the files were sent (to RAM only).
            (RamBoot | Report | ReturnToHpOs, Input::Cancel) => {
                self.cancel("closed; only the calculator's RAM was loaded (RESET brings back HP OS)")
            }
            (_, Input::Cancel) => self.cancel("cancelled; nothing was sent to the calculator"),
            (Prepare, Input::Continue) => self.go(Risks),
            (Risks, Input::Continue) => self.go(OpenCase),
            (OpenCase, Input::Continue) => self.go(SdpMode),
            (SdpMode, Input::Continue) => self.go(WaitDevice),
            (Risks, Input::Back) => self.go(Prepare),
            (OpenCase, Input::Back) => self.go(Risks),
            (SdpMode, Input::Back) => self.go(OpenCase),
            (WaitDevice, Input::Back) => self.go(SdpMode),
            (WaitDevice, Input::Usb(list)) => match classify(&list) {
                SdpScan::One(d) => {
                    self.device = Some(d);
                    self.go(Confirm)
                }
                SdpScan::Several(n) => self.stay(format!(
                    "{n} devices 15a2:0080 are connected: unplug the others, keep only the calculator."
                )),
                SdpScan::HpOsOnly => self.stay(
                    "The calculator is running HP OS (03f0:2441): the short did not take. \
                     Hold the short while you press RESET."
                        .into(),
                ),
                SdpScan::Nothing => Event::Stayed(None),
            },
            (WaitDevice, Input::WaitTimedOut) => self.stay(NOT_FOUND_HELP.into()),
            (Confirm, Input::Typed(t)) => {
                if t.trim() == CONFIRM_PHRASE {
                    self.go(RamBoot)
                } else {
                    self.cancel("not confirmed; nothing was sent to the calculator")
                }
            }
            (Confirm, Input::Back) => {
                self.device = None;
                self.go(WaitDevice)
            }
            (RamBoot, Input::RambootDone(o)) => {
                self.outcome = Some(o);
                self.go(Report)
            }
            (Report, Input::ReportSaved(p)) => {
                self.report = Some(p);
                self.go(ReturnToHpOs)
            }
            (ReturnToHpOs, Input::Continue) => self.go(Done),
            (_, other) => Event::Stayed(Some(format!("{other:?} does not apply to this step"))),
        }
    }

    fn stay(&mut self, note: String) -> Event {
        self.note = Some(note.clone());
        Event::Stayed(Some(note))
    }

    /// The text of the current step.
    pub fn page(&self) -> Page {
        let c = &self.ctx;
        let mut p = Page {
            step: self.step,
            title: "",
            lines: Vec::new(),
            photos: Vec::new(),
            links: Vec::new(),
            diagram: None,
            prompt: Prompt::Continue,
        };
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match self.step {
            Step::Prepare => {
                p.title = "Before you start";
                p.lines = l(&[
                    "This first test boots Pr1sme from the G2's RAM over USB. Nothing is written to the \
                     calculator: switch it off or press RESET and it is a stock HP Prime again.",
                    "• Charge the battery to at least 50 % in HP OS (the test runs on battery).",
                    "• Use a good USB data cable, plugged straight into this computer (no hub).",
                    "• Back up your calculator first, to be safe: primelink backup -o ~/prime-backup",
                    "• About 3 s after Linux starts, the Pr1sme launcher appears on the screen; the console opens here.",
                ]);
                if c.kit.ok() {
                    p.lines.push(format!(
                        "Kit: {} (every file matches SHA256SUMS).",
                        c.kit
                            .info
                            .first()
                            .map(String::as_str)
                            .unwrap_or("Pr1sme G2 kit")
                    ));
                } else {
                    p.lines.push(format!(
                        "DRY RUN: the kit failed its check ({}). A real run stops here.",
                        c.kit.problems.join("; ")
                    ));
                }
                p.links = vec![("Pr1sme guide", crate::GUIDE_URL)];
            }
            Step::Risks => {
                p.title = "Risks, read first";
                p.lines = l(&[
                    "• Opening the case voids HP's warranty; clips or screws can break. Only on a \
                     calculator you accept to risk.",
                    "• Static electricity (ESD) can kill the open board: work on a bare table, touch \
                     grounded metal first, hold the board by its edges; a wrist strap is best.",
                    "• Shorting the wrong pad can damage the board: short only BOOT_MODE1 to ground, \
                     only while pressing RESET. Touch nothing else.",
                    "• Battery: at least 50 %; switch off after the test (the charger is not enabled).",
                    "• A loose cable can stop the load half-way: harmless (only RAM), press RESET and \
                     start again.",
                ]);
            }
            Step::OpenCase => {
                p.title = "Open the calculator";
                p.lines = l(&[
                    "Switch the calculator off. Open the back cover (the photos show the screws and \
                     clips). Keep the battery connected.",
                    "Find the BOOT_MODE1 pad on zephray's photo (linked below) and on your board, and \
                     the RESET button on the back.",
                ]);
                p.photos = PHOTOS[..2].to_vec();
                p.links = vec![("zephray's photo of the BOOT_MODE1 pad", SDP_PHOTO_URL)];
            }
            Step::SdpMode => {
                p.title = "Enter Serial Download mode";
                p.lines = l(&[
                    "1. Connect the USB cable between the calculator and this computer.",
                    "2. Short BOOT_MODE1 to ground with fine tweezers or a wire.",
                    "3. While holding the short, press and release RESET.",
                    "4. Remove the short.",
                    "PrimeLink then waits for the chip's ROM to appear on USB (15a2:0080).",
                ]);
                p.photos = PHOTOS[2..].to_vec();
                p.diagram = Some(SDP_DIAGRAM);
                p.links = vec![("zephray's photo of the BOOT_MODE1 pad", SDP_PHOTO_URL)];
            }
            Step::WaitDevice => {
                p.title = "Waiting for the calculator";
                p.lines = vec![format!(
                    "Looking for USB 15a2:0080 (\"SE Blank 6ULL\") for up to {} s{}…",
                    c.wait.as_secs(),
                    if c.simulated { " (simulated)" } else { "" }
                )];
                if let Some(n) = &self.note {
                    p.lines.push(n.clone());
                }
                p.prompt = Prompt::WaitUsb;
            }
            Step::Confirm => {
                p.title = "Confirm the RAM boot";
                if let Some(d) = &self.device {
                    p.lines.push(format!("Found: {}", d.describe()));
                }
                p.lines
                    .push("Sent over USB, into RAM only, then U-Boot is started:".into());
                for (f, size) in &c.kit.loads {
                    p.lines.push(format!("  {f:<26} {:>7} KiB", size / 1024));
                }
                p.lines.extend(l(&[
                    "U-Boot prints read-only diagnostics (secure boot, fuses read, I2C probe, PMIC id), \
                     then boots Linux from RAM. Nothing is written to the NAND, the fuses or the PMIC.",
                    "Pr1sme's ramboot.sh does the load: it checks the kit again and asks you to type \
                     RAM BOOT once more (its own guard).",
                ]));
                p.lines.push(format!("Command: {}", c.plan.command_line()));
                p.prompt = Prompt::Phrase(CONFIRM_PHRASE);
            }
            Step::RamBoot => {
                p.title = "RAM boot and console";
                p.lines = l(&[
                    "ramboot.sh runs uuu (about 15 MB, under a minute), then opens the USB console. \
                     Ctrl-] closes the console.",
                    "U-Boot prints its banner and diagnostics and waits 5 s (press a key to stay at its \
                     prompt: `run pr1sme_diag` repeats them, `run pr1sme_linux` boots).",
                    "The console reconnects when Linux starts; press Enter for a root shell, then try:",
                    "  uname -a; dmesg | tail -50; cat /proc/cpuinfo; ls /dev/input",
                    "  cat /sys/bus/iio/devices/iio:device0/in_voltage1_raw",
                    "  micropython -c \"print(2**100)\"; pr1sme --python \"print(1+1)\"",
                ]);
                p.lines.push(format!(
                    "The console log is saved in {}",
                    c.plan.report_dir.display()
                ));
                p.prompt = Prompt::RunRamboot;
            }
            Step::Report => {
                p.title = "Report";
                match &self.outcome {
                    Some(o) if o.success => p.lines.push("ramboot.sh finished.".into()),
                    Some(o) => {
                        p.lines.push(format!(
                        "ramboot.sh stopped with an error (exit code {}). Only RAM was loaded: \
                         the report still helps.",
                        o.code.map(|c| c.to_string()).unwrap_or_else(|| "none".into())
                    ))
                    }
                    None => {}
                }
                p.lines.push(
                    "A few questions for the report (press Enter to skip one). It is saved with the \
                     console log in:"
                        .into(),
                );
                p.lines.push(format!("  {}", c.plan.report_dir.display()));
                p.prompt = Prompt::Questions;
            }
            Step::ReturnToHpOs => {
                p.title = "Back to HP OS";
                p.lines = l(&[
                    "1. Unplug the USB cable.",
                    "2. Make sure nothing touches the BOOT_MODE1 pad.",
                    "3. Press RESET: HP OS starts as before. Your data is untouched (Linux and U-Boot \
                     have no NAND driver: it was never accessed).",
                    "4. Close the case. Switch off if you don't use it (the charger was not enabled).",
                ]);
                if let Some(r) = &self.report {
                    p.lines.push(format!("Report: {}", r.display()));
                }
                if c.simulated {
                    p.lines
                        .push("DRY RUN: nothing was sent; do not file this report.".into());
                } else {
                    p.lines.push(format!(
                        "Please open an issue with report.md and the log attached: {}",
                        crate::ISSUES_URL
                    ));
                }
                p.prompt = Prompt::Finish;
            }
            Step::Done => {
                p.title = "Done";
                p.prompt = Prompt::Finish;
            }
        }
        p
    }
}

/// How the driver talks to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Enter goes on, `b` back, `q` quits.
    Continue,
    Phrase(&'static str),
    /// After a timeout: `r` retry, `b` back, `q` quit.
    Retry,
    /// A free answer.
    Free,
}

pub trait Io {
    fn show(&mut self, page: &Page);
    fn say(&mut self, text: &str);
    /// None: end of input (quits).
    fn ask(&mut self, prompt: &str, kind: Ask) -> Option<String>;
}

/// The answers `--dry-run --yes` gives.
pub fn auto_answer(kind: Ask) -> String {
    match kind {
        Ask::Continue | Ask::Free => String::new(),
        Ask::Phrase(p) => p.to_string(),
        Ask::Retry => "q".into(),
    }
}

/// Runs the wizard to the end with a host and a user. Returns the wizard (finished or cancelled).
pub fn run(mut w: Wizard, host: &mut dyn Host, io: &mut dyn Io, check: Option<&str>) -> Wizard {
    const POLL: Duration = Duration::from_millis(500);
    while !w.finished() {
        let page = w.page();
        io.show(&page);
        let ev = match page.prompt {
            Prompt::Continue | Prompt::Finish => {
                match io
                    .ask("Enter to continue, b back, q quit", Ask::Continue)
                    .as_deref()
                    .map(str::trim)
                {
                    None | Some("q") => w.handle(Input::Cancel),
                    Some("b") => w.handle(Input::Back),
                    _ => w.handle(Input::Continue),
                }
            }
            Prompt::WaitUsb => {
                let polls = (w.ctx.wait.as_millis() / POLL.as_millis()).max(1);
                let mut ev = Event::Stayed(None);
                let mut last_note = None;
                for _ in 0..polls {
                    ev = w.handle(Input::Usb(host.scan_usb()));
                    match &ev {
                        Event::Moved(_) => break,
                        Event::Stayed(Some(n)) if last_note.as_ref() != Some(n) => {
                            io.say(n);
                            last_note = Some(n.clone());
                        }
                        _ => {}
                    }
                    host.sleep(POLL);
                }
                if let Event::Moved(_) = ev {
                    ev
                } else {
                    w.handle(Input::WaitTimedOut);
                    io.say(NOT_FOUND_HELP);
                    match io
                        .ask("r to look again, b back to the steps, q quit", Ask::Retry)
                        .as_deref()
                        .map(str::trim)
                    {
                        Some("r") => Event::Stayed(None),
                        Some("b") => w.handle(Input::Back),
                        _ => w.handle(Input::Cancel),
                    }
                }
            }
            Prompt::Phrase(phrase) => {
                let a = io.ask(
                    &format!("Type {phrase} to go on (anything else cancels)"),
                    Ask::Phrase(phrase),
                );
                w.handle(Input::Typed(a.unwrap_or_default()))
            }
            Prompt::RunRamboot => {
                // Last look at the kit, right before handing over (ramboot.sh checks it again).
                let kit = crate::kit::check_kit(&w.ctx.plan.kit);
                if !kit.ok() && !host.simulated() {
                    w.handle(Input::Cancel);
                    io.say(&format!(
                        "The kit changed or failed its check: {}",
                        kit.problems.join("; ")
                    ));
                    continue;
                }
                if host.simulated() {
                    io.say(&format!(
                        "DRY RUN: would now run: {}",
                        w.ctx.plan.command_line()
                    ));
                    io.say("DRY RUN: uuu is not called; a sample console log is written instead.");
                }
                let o = match std::fs::create_dir_all(&w.ctx.plan.report_dir)
                    .and_then(|_| host.run_ramboot(&w.ctx.plan))
                {
                    Ok(o) => o,
                    Err(e) => {
                        io.say(&format!("Could not run ramboot.sh: {e}"));
                        Outcome {
                            success: false,
                            code: None,
                            simulated: host.simulated(),
                        }
                    }
                };
                w.handle(Input::RambootDone(o))
            }
            Prompt::Questions => {
                let mut answers = Vec::new();
                for q in report::QUESTIONS {
                    let a = io.ask(q, Ask::Free).unwrap_or_default();
                    answers.push((q.to_string(), a));
                }
                let input = report::Input {
                    simulated: w.ctx.simulated,
                    primelink_version: env!("CARGO_PKG_VERSION"),
                    kit: &w.ctx.kit,
                    device: w.device.as_ref(),
                    outcome: w.outcome.as_ref(),
                    answers: &answers,
                    check,
                };
                match std::fs::create_dir_all(&w.ctx.plan.report_dir)
                    .and_then(|_| report::write(&w.ctx.plan.report_dir, &input))
                {
                    Ok(p) => {
                        io.say(&format!("Report saved: {}", p.display()));
                        w.handle(Input::ReportSaved(p))
                    }
                    Err(e) => {
                        io.say(&format!("Could not save the report: {e}"));
                        w.handle(Input::ReportSaved(w.ctx.plan.report_dir.clone()))
                    }
                }
            }
        };
        if let Event::Cancelled(why) = ev {
            io.say(&why);
        }
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::SimHost;
    use crate::kit::{check_kit, tests::make_kit};
    use crate::test_dir;

    fn ctx(name: &str, simulated: bool) -> Context {
        let kit = make_kit(name);
        Context {
            simulated,
            kit: check_kit(&kit),
            plan: RambootPlan {
                script: None,
                kit,
                report_dir: test_dir(&format!("{name}-reports")).join("g2-ramboot-x-dry-run"),
            },
            wait: Duration::from_secs(2),
        }
    }

    fn sdp() -> UsbDevice {
        SimHost::device()
    }

    #[test]
    fn happy_path_transitions() {
        let mut w = Wizard::new(ctx("wiz-happy", false)).unwrap();
        for s in [Step::Risks, Step::OpenCase, Step::SdpMode, Step::WaitDevice] {
            assert_eq!(w.handle(Input::Continue), Event::Moved(s));
        }
        assert_eq!(w.handle(Input::Usb(vec![])), Event::Stayed(None));
        assert_eq!(
            w.handle(Input::Usb(vec![sdp()])),
            Event::Moved(Step::Confirm)
        );
        assert_eq!(w.device, Some(sdp()));
        assert_eq!(
            w.handle(Input::Typed(" RAM BOOT \n".into())),
            Event::Moved(Step::RamBoot)
        );
        let o = Outcome {
            success: true,
            code: Some(0),
            simulated: false,
        };
        assert_eq!(w.handle(Input::RambootDone(o)), Event::Moved(Step::Report));
        assert_eq!(
            w.handle(Input::ReportSaved("/r/report.md".into())),
            Event::Moved(Step::ReturnToHpOs)
        );
        assert_eq!(w.handle(Input::Continue), Event::Moved(Step::Done));
        assert!(w.finished());
        assert!(w.cancelled().is_none());
    }

    #[test]
    fn wrong_phrase_cancels() {
        let mut w = Wizard::new(ctx("wiz-phrase", false)).unwrap();
        for _ in 0..4 {
            w.handle(Input::Continue);
        }
        w.handle(Input::Usb(vec![sdp()]));
        assert!(matches!(
            w.handle(Input::Typed("ram boot".into())),
            Event::Cancelled(_)
        ));
        assert!(w.finished());
        assert_ne!(w.step(), Step::RamBoot);
    }

    #[test]
    fn inputs_out_of_place_are_ignored() {
        let mut w = Wizard::new(ctx("wiz-order", false)).unwrap();
        // Typing the phrase or a found device before the right step changes nothing.
        assert!(matches!(
            w.handle(Input::Typed("RAM BOOT".into())),
            Event::Stayed(Some(_))
        ));
        assert!(matches!(
            w.handle(Input::Usb(vec![sdp()])),
            Event::Stayed(Some(_))
        ));
        let o = Outcome {
            success: true,
            code: Some(0),
            simulated: false,
        };
        assert!(matches!(
            w.handle(Input::RambootDone(o)),
            Event::Stayed(Some(_))
        ));
        assert_eq!(w.step(), Step::Prepare);
        assert!(w.device.is_none());
    }

    #[test]
    fn wait_notes_and_back() {
        let mut w = Wizard::new(ctx("wiz-wait", false)).unwrap();
        for _ in 0..4 {
            w.handle(Input::Continue);
        }
        let hp = UsbDevice {
            vid: 0x03f0,
            pid: 0x2441,
            ..sdp()
        };
        assert!(
            matches!(w.handle(Input::Usb(vec![hp])), Event::Stayed(Some(n)) if n.contains("HP OS"))
        );
        assert!(
            matches!(w.handle(Input::Usb(vec![sdp(), UsbDevice { dev: 7, ..sdp() }])), Event::Stayed(Some(n)) if n.contains("2 devices"))
        );
        assert!(
            matches!(w.handle(Input::WaitTimedOut), Event::Stayed(Some(n)) if n.contains("did not appear"))
        );
        assert!(w.page().lines.iter().any(|l| l.contains("did not appear")));
        assert_eq!(w.handle(Input::Back), Event::Moved(Step::SdpMode));
        assert!(w.note.is_none());
    }

    #[test]
    fn failing_kit_refused_unless_simulated() {
        let mut c = ctx("wiz-badkit", false);
        c.kit
            .problems
            .push("zImage does not match SHA256SUMS".into());
        assert!(Wizard::new(c).is_err());
        let mut c = ctx("wiz-badkit2", true);
        c.kit
            .problems
            .push("zImage does not match SHA256SUMS".into());
        let w = Wizard::new(c).unwrap();
        assert!(w
            .page()
            .lines
            .iter()
            .any(|l| l.contains("A real run stops here")));
    }

    #[test]
    fn every_page_has_text_and_photos_are_placed() {
        let mut w = Wizard::new(ctx("wiz-pages", true)).unwrap();
        let mut seen_photos = Vec::new();
        let mut inputs = vec![
            Input::Continue,
            Input::Continue,
            Input::Continue,
            Input::Continue,
            Input::Usb(vec![sdp()]),
            Input::Typed(CONFIRM_PHRASE.into()),
            Input::RambootDone(Outcome {
                success: true,
                code: Some(0),
                simulated: true,
            }),
            Input::ReportSaved("/r".into()),
            Input::Continue,
        ]
        .into_iter();
        while !w.finished() {
            let p = w.page();
            assert!(!p.title.is_empty());
            assert!(!p.lines.is_empty(), "{:?} has no text", p.step);
            assert_eq!(
                p.step.number(),
                STEPS.iter().position(|s| *s == p.step).unwrap() + 1
            );
            seen_photos.extend(p.photos.iter().map(|ph| ph.file));
            w.handle(inputs.next().unwrap());
        }
        let all: Vec<_> = PHOTOS.iter().map(|p| p.file).collect();
        assert_eq!(seen_photos, all);
    }

    /// Records everything and answers from a script (or automatically).
    struct ScriptIo {
        answers: Vec<String>,
        auto: bool,
        out: Vec<String>,
        titles: Vec<&'static str>,
    }

    impl Io for ScriptIo {
        fn show(&mut self, page: &Page) {
            self.titles.push(page.title);
        }
        fn say(&mut self, t: &str) {
            self.out.push(t.to_string());
        }
        fn ask(&mut self, _p: &str, kind: Ask) -> Option<String> {
            if self.auto {
                return Some(auto_answer(kind));
            }
            (!self.answers.is_empty()).then(|| self.answers.remove(0))
        }
    }

    #[test]
    fn dry_run_end_to_end() {
        let c = ctx("wiz-e2e", true);
        let dir = c.plan.report_dir.clone();
        let mut host = SimHost::new(Some(3));
        let mut io = ScriptIo {
            answers: vec![],
            auto: true,
            out: vec![],
            titles: vec![],
        };
        let w = run(
            Wizard::new(c).unwrap(),
            &mut host,
            &mut io,
            Some("[ok  ] user"),
        );
        assert_eq!(w.step(), Step::Done, "{:?}", io.out);
        assert!(w.cancelled().is_none());
        assert_eq!(host.polls, 3);
        assert!(host.ran.is_some());
        assert_eq!(io.titles.len(), STEPS.len());
        assert!(io
            .out
            .iter()
            .any(|l| l.starts_with("DRY RUN: would now run: cd ")));
        let report = std::fs::read_to_string(dir.join("report.md")).unwrap();
        assert!(report.contains("DRY RUN: simulated"));
        assert!(report.contains("g2-ramboot-SIMULATED.log"));
        assert!(report.contains("(simulated) No HAB Events Found!"));
        assert_eq!(w.report, Some(dir.join("report.md")));
    }

    #[test]
    fn dry_run_timeout_then_quit() {
        let c = ctx("wiz-timeout", true);
        let mut host = SimHost::new(None);
        let mut io = ScriptIo {
            answers: vec![],
            auto: true,
            out: vec![],
            titles: vec![],
        };
        let w = run(Wizard::new(c).unwrap(), &mut host, &mut io, None);
        assert!(w.cancelled().is_some());
        assert!(host.ran.is_none());
        assert_eq!(host.polls, 4); // 2 s at 500 ms
        assert!(io.out.iter().any(|l| l.contains("did not appear")));
    }

    #[test]
    fn scripted_retry_back_and_typo() {
        let c = ctx("wiz-script", true);
        let mut host = SimHost::new(Some(6));
        let answers = ["", "", "", "", "r", "WRONG"].map(String::from).to_vec();
        let mut io = ScriptIo {
            answers,
            auto: false,
            out: vec![],
            titles: vec![],
        };
        let w = run(Wizard::new(c).unwrap(), &mut host, &mut io, None);
        // First wait (4 polls) times out, "r" looks again, found at poll 6, typo cancels.
        assert!(w.cancelled().unwrap().contains("not confirmed"));
        assert!(host.ran.is_none());
        assert!(w.device.is_some());
    }

    #[test]
    fn end_of_input_quits() {
        let c = ctx("wiz-eof", true);
        let mut host = SimHost::new(Some(1));
        let mut io = ScriptIo {
            answers: vec![],
            auto: false,
            out: vec![],
            titles: vec![],
        };
        let w = run(Wizard::new(c).unwrap(), &mut host, &mut io, None);
        assert!(w.cancelled().is_some());
        assert_eq!(host.polls, 0);
    }

    #[test]
    fn quitting_after_the_load_does_not_say_nothing_was_sent() {
        let mut w = Wizard::new(ctx("wiz-quit-late", false)).unwrap();
        w.step = Step::ReturnToHpOs;
        match w.handle(Input::Cancel) {
            Event::Cancelled(why) => assert!(why.contains("RAM was loaded"), "{why}"),
            e => panic!("{e:?}"),
        }
        let mut w = Wizard::new(ctx("wiz-quit-early", false)).unwrap();
        match w.handle(Input::Cancel) {
            Event::Cancelled(why) => assert!(why.contains("nothing was sent"), "{why}"),
            e => panic!("{e:?}"),
        }
    }
}
