//! Pr1sme view: host checks and the guided first test on an HP Prime G2 (RAM boot, nothing
//! written). Same step machine and texts as `primelink pr1sme ramboot` (crate
//! `primelink-pr1sme`). The GUI waits for the calculator itself; the USB load is Pr1sme's
//! `ramboot.sh`, run in a terminal (it asks for its own typed confirmation and opens the console
//! there), so the GUI shows the command to copy. Practice mode simulates the calculator and
//! never starts any program.

use eframe::egui::{self, Color32, RichText};
use primelink_pr1sme::check::{self, Status};
use primelink_pr1sme::host::{Host, Outcome, RambootPlan, RealHost, SimHost};
use primelink_pr1sme::wizard::{self, Context, Event, Input, Prompt, Wizard, STEPS};
use primelink_pr1sme::{report, PrismeRepo};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(500);
const WAIT: Duration = Duration::from_secs(120);

pub struct Pr1sme {
    kit: String,
    repo: String,
    run_rules: bool,
    practice: bool,
    checking: Option<Receiver<(check::Report, primelink_pr1sme::kit::KitReport)>>,
    checked: Option<(check::Report, primelink_pr1sme::kit::KitReport)>,
    wizard: Option<Wizard>,
    host: Option<Box<dyn Host>>,
    wait_started: Option<Instant>,
    last_poll: Option<Instant>,
    timed_out: bool,
    phrase: String,
    answers: Vec<String>,
    error: Option<String>,
    photos: HashMap<&'static str, Option<egui::TextureHandle>>,
    photo_dirs: Vec<PathBuf>,
}

impl Default for Pr1sme {
    fn default() -> Self {
        let home = dirs::home_dir();
        Self {
            kit: primelink_pr1sme::default_kit(home.as_deref())
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            repo: primelink_pr1sme::env_prisme_repo()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            run_rules: false,
            practice: true,
            checking: None,
            checked: None,
            wizard: None,
            host: None,
            wait_started: None,
            last_poll: None,
            timed_out: false,
            phrase: String::new(),
            answers: vec![String::new(); report::QUESTIONS.len()],
            error: None,
            photos: HashMap::new(),
            photo_dirs: primelink_pr1sme::photo_dirs(
                &dirs::data_dir()
                    .map(|d| vec![d.join("primelink/pr1sme-photos")])
                    .unwrap_or_default(),
            ),
        }
    }
}

fn reports_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("primelink/pr1sme-reports")
}

fn status_color(ui: &egui::Ui, s: Status) -> Color32 {
    match s {
        Status::Ok => Color32::from_rgb(0x2e, 0x9e, 0x4f),
        Status::Warn => Color32::from_rgb(0xd0, 0x8c, 0x10),
        Status::Fail => ui.visuals().error_fg_color,
        Status::Info => ui.visuals().weak_text_color(),
    }
}

impl Pr1sme {
    fn repo_path(&self) -> Option<PathBuf> {
        let r = self.repo.trim();
        (!r.is_empty()).then(|| PathBuf::from(r))
    }

    fn start_check(&mut self) {
        let (tx, rx) = channel();
        let opts = check::Options {
            kit: PathBuf::from(self.kit.trim()),
            repo: self.repo_path(),
            run_repo_check: self.run_rules,
            cache: primelink_pr1sme::prisme_cache(dirs::home_dir().as_deref()),
            report_dir: reports_root(),
        };
        std::thread::spawn(move || {
            let f = check::gather(&opts);
            let _ = tx.send((check::evaluate(&f), f.kit));
        });
        self.checking = Some(rx);
    }

    fn start_wizard(&mut self) {
        self.error = None;
        let Some((report, kit)) = &self.checked else {
            return;
        };
        if !self.practice && !report.ready() {
            self.error = Some("Fix the failing checks first (or use practice mode).".into());
            return;
        }
        let repo = match self.repo_path().map(|p| PrismeRepo::open(&p)) {
            Some(Ok(r)) => Some(r),
            Some(Err(e)) if !self.practice => {
                self.error = Some(e);
                return;
            }
            None if !self.practice => {
                self.error =
                    Some("Choose your Pr1sme checkout: its ramboot.sh does the USB part.".into());
                return;
            }
            _ => None,
        };
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let ctx = Context {
            simulated: self.practice,
            kit: kit.clone(),
            plan: RambootPlan {
                script: repo.as_ref().map(PrismeRepo::ramboot),
                kit: PathBuf::from(self.kit.trim()),
                report_dir: reports_root().join(report::folder_name(&stamp, self.practice)),
            },
            wait: WAIT,
        };
        match Wizard::new(ctx) {
            Ok(w) => {
                self.host = Some(if self.practice {
                    Box::new(SimHost::new(Some(4)))
                } else {
                    Box::new(RealHost::default())
                });
                self.wizard = Some(w);
                self.phrase.clear();
                self.answers = vec![String::new(); report::QUESTIONS.len()];
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// For UI snapshots: open the wizard in practice mode at step `n` (1-based).
    pub fn demo(&mut self, n: usize) {
        let f = check::gather(&check::Options {
            kit: PathBuf::from(self.kit.trim()),
            repo: None,
            run_repo_check: false,
            cache: None,
            report_dir: reports_root(),
        });
        self.checked = Some((check::evaluate(&f), f.kit));
        self.practice = true;
        self.start_wizard();
        let Some(w) = self.wizard.as_mut() else {
            return;
        };
        let mut host = SimHost::new(Some(1));
        while w.step().number() < n && !w.finished() {
            let input = match w.page().prompt {
                Prompt::WaitUsb => Input::Usb(host.scan_usb()),
                Prompt::Phrase(p) => Input::Typed(p.into()),
                Prompt::RunRamboot => Input::RambootDone(Outcome {
                    success: true,
                    code: Some(0),
                    simulated: true,
                }),
                Prompt::Questions => Input::ReportSaved(w.ctx.plan.report_dir.join("report.md")),
                _ => Input::Continue,
            };
            w.handle(input);
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if let Some(rx) = &self.checking {
            if let Ok(r) = rx.try_recv() {
                self.checked = Some(r);
                self.checking = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.heading("Pr1sme on a G2");
            ui.weak("first test: RAM boot over USB, nothing written to the calculator");
        });
        ui.add_space(2.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if self.wizard.is_some() {
                    self.wizard_ui(ui);
                } else {
                    self.setup_ui(ui);
                }
            });
    }

    fn setup_ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("pr1sme-paths")
            .num_columns(3)
            .spacing([6.0, 4.0])
            .show(ui, |ui| {
                ui.label("Kit");
                ui.add(egui::TextEdit::singleline(&mut self.kit).desired_width(420.0));
                if ui
                    .small_button("…")
                    .on_hover_text("Choose the kit folder")
                    .clicked()
                {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        self.kit = d.display().to_string();
                    }
                }
                ui.end_row();
                ui.label("Pr1sme checkout");
                ui.add(
                    egui::TextEdit::singleline(&mut self.repo)
                        .hint_text("git clone https://github.com/AnCarsenat/prisme")
                        .desired_width(420.0),
                );
                if ui
                    .small_button("…")
                    .on_hover_text("Choose your Pr1sme folder")
                    .clicked()
                {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        self.repo = d.display().to_string();
                    }
                }
                ui.end_row();
            });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.run_rules, "Run Pr1sme's check.sh")
                .on_hover_text(
                    "The full safety rules on the kit (builds Pr1sme's checker the first time)",
                );
            let busy = self.checking.is_some();
            if ui
                .add_enabled(!busy, egui::Button::new("🔍 Check this computer"))
                .clicked()
            {
                self.start_check();
            }
            if busy {
                ui.spinner();
            }
        });
        if let Some((r, _)) = &self.checked {
            ui.add_space(4.0);
            egui::Grid::new("pr1sme-check")
                .num_columns(2)
                .spacing([8.0, 2.0])
                .striped(true)
                .show(ui, |ui| {
                    for i in &r.items {
                        let tag = match i.status {
                            Status::Ok => "ok",
                            Status::Warn => "warn",
                            Status::Fail => "FAIL",
                            Status::Info => "info",
                        };
                        ui.label(
                            RichText::new(format!("{tag:<4} {}", i.name))
                                .monospace()
                                .color(status_color(ui, i.status)),
                        );
                        ui.vertical(|ui| {
                            ui.label(&i.detail);
                            if let Some(f) = &i.fix {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(f).monospace().small());
                                    if ui.small_button("📋").on_hover_text("Copy").clicked() {
                                        ui.ctx().copy_text(f.clone());
                                    }
                                });
                            }
                        });
                        ui.end_row();
                    }
                });
            let ready = r.ready();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.practice, "Practice mode")
                    .on_hover_text(
                        "Simulated calculator: walk every step, no USB, nothing started",
                    );
                let can = self.practice || ready;
                if ui
                    .add_enabled(can, egui::Button::new("▶ Start the guide"))
                    .clicked()
                {
                    self.start_wizard();
                }
            });
        } else {
            ui.weak("Run the check first: it reads files only and touches no USB device.");
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
    }

    fn photo(&mut self, ui: &mut egui::Ui, slot: &wizard::PhotoSlot) {
        let dirs = &self.photo_dirs;
        let tex = self.photos.entry(slot.file).or_insert_with(|| {
            let path = primelink_pr1sme::find_photo(slot.file, dirs)?;
            let img = image::open(&path).ok()?.to_rgba8();
            let size = [img.width() as usize, img.height() as usize];
            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
            Some(
                ui.ctx()
                    .load_texture(slot.file, ci, egui::TextureOptions::LINEAR),
            )
        });
        ui.vertical(|ui| {
            ui.set_width(220.0);
            match tex {
                Some(t) => {
                    ui.add(egui::Image::new(&*t).max_width(220.0));
                }
                None => {
                    // Our own placeholder until the project's photo is added.
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(220.0, 130.0), egui::Sense::hover());
                    let p = ui.painter();
                    let stroke = egui::Stroke::new(1.0, ui.visuals().weak_text_color());
                    p.rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
                    p.line_segment([rect.left_top(), rect.right_bottom()], stroke);
                    p.line_segment([rect.right_top(), rect.left_bottom()], stroke);
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("📷 photo to add\ndocs/pr1sme/photos/\n{}", slot.file),
                        egui::FontId::proportional(11.0),
                        ui.visuals().text_color(),
                    );
                }
            }
            ui.label(RichText::new(slot.caption).small());
        });
    }

    fn wizard_ui(&mut self, ui: &mut egui::Ui) {
        let page = self.wizard.as_ref().map(Wizard::page).expect("wizard");
        let simulated = self.wizard.as_ref().is_some_and(|w| w.ctx.simulated);
        ui.horizontal(|ui| {
            for s in STEPS {
                let n = s.number();
                let txt = RichText::new(format!(" {n} ")).monospace();
                let txt = if s == page.step {
                    txt.strong()
                        .background_color(ui.visuals().selection.bg_fill)
                } else {
                    txt.weak()
                };
                ui.label(txt);
            }
            if simulated {
                ui.label(
                    RichText::new("PRACTICE (simulated)")
                        .small()
                        .color(Color32::from_rgb(0xd0, 0x8c, 0x10)),
                );
            }
        });
        ui.label(
            RichText::new(format!(
                "Step {}/{} — {}",
                page.step.number(),
                STEPS.len(),
                page.title
            ))
            .strong(),
        );
        for l in &page.lines {
            ui.label(l);
        }
        if let Some(d) = page.diagram {
            ui.add_space(4.0);
            egui::Frame::group(ui.style())
                .show(ui, |ui| ui.label(RichText::new(d).monospace().small()));
        }
        if !page.photos.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for ph in &page.photos {
                    self.photo(ui, ph);
                }
            });
        }
        for (label, url) in &page.links {
            ui.hyperlink_to(format!("🔗 {label}"), *url);
        }
        ui.add_space(8.0);

        let mut input = None;
        match page.prompt {
            Prompt::Continue => {
                ui.horizontal(|ui| {
                    if ui.button("◀ Back").clicked() {
                        input = Some(Input::Back);
                    }
                    if ui.button("Next ▶").clicked() {
                        input = Some(Input::Continue);
                    }
                });
            }
            Prompt::WaitUsb => input = self.wait_ui(ui),
            Prompt::Phrase(p) => {
                ui.horizontal(|ui| {
                    ui.label(format!("Type {p}:"));
                    ui.add(egui::TextEdit::singleline(&mut self.phrase).desired_width(120.0));
                    if ui.button("◀ Back").clicked() {
                        input = Some(Input::Back);
                    }
                    if ui
                        .add_enabled(self.phrase.trim() == p, egui::Button::new("Confirm"))
                        .clicked()
                    {
                        input = Some(Input::Typed(self.phrase.clone()));
                    }
                });
            }
            Prompt::RunRamboot => input = self.ramboot_ui(ui, simulated),
            Prompt::Questions => {
                egui::Grid::new("pr1sme-q")
                    .num_columns(2)
                    .spacing([6.0, 3.0])
                    .show(ui, |ui| {
                        for (q, a) in report::QUESTIONS.iter().zip(self.answers.iter_mut()) {
                            ui.label(RichText::new(*q).small());
                            ui.add(egui::TextEdit::singleline(a).desired_width(260.0));
                            ui.end_row();
                        }
                    });
                if ui.button("💾 Save the report").clicked() {
                    input = Some(self.save_report());
                }
            }
            Prompt::Finish => {
                ui.horizontal(|ui| {
                    if let Some(r) = self.wizard.as_ref().and_then(|w| w.report.clone()) {
                        if ui.button("📂 Open the report folder").clicked() {
                            if let Some(dir) = r.parent() {
                                let _ = crate::open_in_file_manager(dir);
                            }
                        }
                    }
                    if ui.button("✔ Finish").clicked() {
                        input = Some(Input::Continue);
                    }
                });
            }
        }
        ui.add_space(6.0);
        if ui
            .small_button("✖ Leave the guide")
            .on_hover_text("Nothing was sent to the calculator by PrimeLink")
            .clicked()
        {
            input = Some(Input::Cancel);
        }
        if let Some(i) = input {
            let w = self.wizard.as_mut().expect("wizard");
            if let Event::Moved(_) = w.handle(i) {
                self.timed_out = false;
                self.wait_started = None;
            }
            if w.finished() {
                self.wizard = None;
                self.host = None;
            }
        }
    }

    fn wait_ui(&mut self, ui: &mut egui::Ui) -> Option<Input> {
        let now = Instant::now();
        if self.timed_out {
            ui.label(RichText::new(wizard::NOT_FOUND_HELP).small());
            let mut out = None;
            ui.horizontal(|ui| {
                if ui.button("🔄 Look again").clicked() {
                    self.timed_out = false;
                    self.wait_started = None;
                }
                if ui.button("◀ Back to the steps").clicked() {
                    out = Some(Input::Back);
                }
            });
            return out;
        }
        let started = *self.wait_started.get_or_insert(now);
        if let Some(n) = self.wizard.as_ref().and_then(|w| w.note.clone()) {
            ui.colored_label(Color32::from_rgb(0xd0, 0x8c, 0x10), n);
        }
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!(
                "{} s left",
                WAIT.saturating_sub(now - started).as_secs()
            ));
        });
        ui.ctx().request_repaint_after(POLL);
        if self.last_poll.is_some_and(|t| now - t < POLL) {
            return None;
        }
        self.last_poll = Some(now);
        if now - started >= WAIT {
            self.timed_out = true;
            return Some(Input::WaitTimedOut);
        }
        let list = self.host.as_mut()?.scan_usb();
        Some(Input::Usb(list))
    }

    fn ramboot_ui(&mut self, ui: &mut egui::Ui, simulated: bool) -> Option<Input> {
        let w = self.wizard.as_ref()?;
        let cmd = w.ctx.plan.command_line();
        let mut out = None;
        if simulated {
            ui.label("Practice: nothing is started; a sample console log is written.");
            if ui.button("▶ Simulate the RAM boot").clicked() {
                let plan = w.ctx.plan.clone();
                let r = std::fs::create_dir_all(&plan.report_dir)
                    .and_then(|_| self.host.as_mut().expect("host").run_ramboot(&plan));
                match r {
                    Ok(o) => out = Some(Input::RambootDone(o)),
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        } else {
            ui.label("Run this in a terminal. ramboot.sh asks you to type RAM BOOT, loads the kit and opens the console; close the console with Ctrl-], then come back here.");
            ui.horizontal(|ui| {
                ui.label(RichText::new(&cmd).monospace().small());
                if ui
                    .small_button("📋")
                    .on_hover_text("Copy the command")
                    .clicked()
                {
                    let _ = std::fs::create_dir_all(&w.ctx.plan.report_dir);
                    ui.ctx().copy_text(cmd.clone());
                }
            });
            ui.horizontal(|ui| {
                if ui.button("✔ Done: it ran").clicked() {
                    out = Some(Input::RambootDone(Outcome {
                        success: true,
                        code: None,
                        simulated: false,
                    }));
                }
                if ui.button("⚠ It stopped with an error").clicked() {
                    out = Some(Input::RambootDone(Outcome {
                        success: false,
                        code: None,
                        simulated: false,
                    }));
                }
            });
        }
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        out
    }

    fn save_report(&mut self) -> Input {
        let w = self.wizard.as_ref().expect("wizard");
        let answers: Vec<(String, String)> = report::QUESTIONS
            .iter()
            .map(|q| q.to_string())
            .zip(self.answers.iter().cloned())
            .collect();
        let check = self.checked.as_ref().map(|(r, _)| r.render());
        let dir = w.ctx.plan.report_dir.clone();
        let input = report::Input {
            simulated: w.ctx.simulated,
            primelink_version: env!("CARGO_PKG_VERSION"),
            kit: &w.ctx.kit,
            device: w.device.as_ref(),
            outcome: w.outcome.as_ref(),
            answers: &answers,
            check: check.as_deref(),
        };
        match std::fs::create_dir_all(&dir).and_then(|_| report::write(&dir, &input)) {
            Ok(p) => Input::ReportSaved(p),
            Err(e) => {
                self.error = Some(format!("Could not save the report: {e}"));
                Input::ReportSaved(dir)
            }
        }
    }
}
