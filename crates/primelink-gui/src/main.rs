mod worker;

use eframe::egui::{self, Color32, RichText, ThemePreference, Vec2};
use primelink_core::{naming, DeviceInfo, PrimeFile};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use worker::{Event, Request};

const LIVE_INTERVAL: Duration = Duration::from_secs(2);
const FOLDER_ICONS: [&str; 5] = ["📜", "📝", "📦", "🔢", "⚙"];

fn main() -> eframe::Result<()> {
    env_logger::init();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([760.0, 480.0])
            .with_title("PrimeLink")
            .with_app_id("primelink"),
        ..Default::default()
    };
    eframe::run_native("PrimeLink", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// A text object opened in the editor.
struct Editor {
    file: PrimeFile,
    text: String,
    original: String,
}

struct App {
    tx: Sender<Request>,
    rx: Receiver<Event>,
    device: Option<DeviceInfo>,
    info: Vec<String>,
    files: Vec<PrimeFile>,
    listed: bool,
    filter: String,
    selected: Option<(String, primelink_core::FileType)>,
    editor: Option<Editor>,
    shot_png: Option<Vec<u8>>,
    shot_tex: Option<egui::TextureHandle>,
    live: bool,
    last_shot: Instant,
    status: String,
    status_is_error: bool,
    busy: bool,
    theme: ThemePreference,
    snapshot: Option<Snapshot>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (req_tx, req_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        let ctx = cc.egui_ctx.clone();
        worker::spawn(req_rx, ev_tx, move || ctx.request_repaint());

        let saved = cc.storage.and_then(|s| s.get_string("theme"));
        let theme = std::env::var("PRIMELINK_THEME").ok().or(saved).map_or(ThemePreference::System, |s| parse_theme(&s));
        cc.egui_ctx.set_theme(theme);
        cc.egui_ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = Vec2::new(8.0, 6.0);
            s.spacing.button_padding = Vec2::new(10.0, 5.0);
            s.spacing.interact_size.y = 26.0;
        });

        Self {
            tx: req_tx,
            rx: ev_rx,
            device: None,
            info: Vec::new(),
            files: Vec::new(),
            listed: false,
            filter: String::new(),
            selected: None,
            editor: None,
            shot_png: None,
            shot_tex: None,
            live: false,
            last_shot: Instant::now(),
            status: "Waiting for calculator…".into(),
            status_is_error: false,
            busy: false,
            theme,
            snapshot: Snapshot::from_env(),
        }
    }

    fn request(&self, r: Request) {
        let _ = self.tx.send(r);
    }

    fn set_status(&mut self, s: impl Into<String>, error: bool) {
        self.status = s.into();
        self.status_is_error = error;
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Connected(d) => {
                    self.set_status("Calculator connected", false);
                    self.device = Some(d);
                    self.request(Request::Info);
                    self.request(Request::Screenshot);
                    self.request(Request::List);
                }
                Event::Disconnected => {
                    self.device = None;
                    self.info.clear();
                    self.files.clear();
                    self.listed = false;
                    self.selected = None;
                    self.editor = None;
                    self.live = false;
                    self.set_status("Calculator disconnected", false);
                }
                Event::Info(s) => self.info = s,
                Event::Screenshot(png) => {
                    match image::load_from_memory(&png) {
                        Ok(img) => {
                            let img = img.to_rgba8();
                            let size = [img.width() as usize, img.height() as usize];
                            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                            self.shot_tex = Some(ctx.load_texture("screen", ci, egui::TextureOptions::NEAREST));
                        }
                        Err(e) => self.set_status(format!("Screenshot could not be decoded: {e}"), true),
                    }
                    self.shot_png = Some(png);
                    self.last_shot = Instant::now();
                }
                Event::Files(f) => {
                    self.files = f;
                    self.listed = true;
                }
                Event::Sent(f) => {
                    if let Some(e) = self.editor.as_mut().filter(|e| e.file.name == f.name && e.file.kind == f.kind) {
                        e.original = e.text.clone();
                        e.file = f.clone();
                    }
                    match self.files.iter_mut().find(|g| g.name == f.name && g.kind == f.kind) {
                        Some(g) => *g = f,
                        None => self.files.push(f),
                    }
                }
                Event::Status(s) => self.set_status(s, false),
                Event::Error(e) => self.set_status(e, true),
                Event::Busy(b) => self.busy = b,
            }
        }
    }

    fn open_file(&mut self, f: &PrimeFile) {
        self.selected = Some((f.name.clone(), f.kind));
        self.editor = f.kind.is_text().then(|| naming::decode_text(&f.data)).flatten().map(|text| Editor {
            file: f.clone(),
            original: text.clone(),
            text,
        });
    }

    fn selected_file(&self) -> Option<&PrimeFile> {
        let (name, kind) = self.selected.as_ref()?;
        self.files.iter().find(|f| &f.name == name && f.kind == *kind)
    }

    // ---------- panels ----------

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let connected = self.device.is_some();
        ui.horizontal(|ui| {
            ui.label(RichText::new("PrimeLink").strong().size(18.0));
            ui.add_space(6.0);
            status_chip(ui, connected, self.info.first().map(String::as_str));
            ui.add_space(12.0);

            ui.add_enabled_ui(connected && !self.busy, |ui| {
                if ui.button("⟳ Refresh").on_hover_text("Read the calculator contents again").clicked() {
                    self.request(Request::List);
                }
                if ui.button("⬆ Send files…").on_hover_text("Or drop files on the window").clicked() {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter("Calculator files", &["ppl", "txt", "hpapp", "hplist", "hpmatrix", "hpprgm", "hpnote"])
                        .add_filter("All files (no extension = compiled program)", &["*"])
                        .pick_files()
                    {
                        self.request(Request::Push(paths));
                    }
                }
                if ui.button("💾 Backup…").on_hover_text("Save everything into a folder").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.request(Request::Backup(dir));
                    }
                }
                if ui.button("🕒 Set clock").on_hover_text("Set the calculator clock to this computer's time").clicked() {
                    self.request(Request::SetTime);
                }
            });
            ui.add_enabled(false, egui::Button::new("Update firmware"))
                .on_disabled_hover_text("Not available yet: the update protocol is still being reverse engineered (docs/FIRMWARE.md)");

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let before = self.theme;
                ui.selectable_value(&mut self.theme, ThemePreference::Dark, "🌙").on_hover_text("Dark");
                ui.selectable_value(&mut self.theme, ThemePreference::Light, "☀").on_hover_text("Light");
                ui.selectable_value(&mut self.theme, ThemePreference::System, "🖥").on_hover_text("Follow system theme");
                if self.theme != before {
                    ui.ctx().set_theme(self.theme);
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.busy {
                ui.spinner();
            }
            if self.status_is_error {
                ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {}", self.status));
            } else {
                ui.label(&self.status);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.listed {
                    ui.weak(format!("{} objects", self.files.len()));
                }
                if let Some(v) = self.info.iter().find(|s| s.to_lowercase().contains("version")) {
                    ui.weak(v);
                }
            });
        });
    }

    fn browser(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("🔍 Filter").desired_width(f32::INFINITY));
        ui.add_space(4.0);

        if self.device.is_none() {
            ui.weak("No calculator connected.");
            return;
        }
        if !self.listed {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Reading contents…");
            });
            return;
        }

        let filter = self.filter.to_lowercase();
        let mut groups: [Vec<(String, usize)>; 5] = Default::default();
        for (i, f) in self.files.iter().enumerate() {
            let (dir, name, _) = naming::to_file(f);
            if filter.is_empty() || name.to_lowercase().contains(&filter) {
                groups[dir].push((name, i));
            }
        }
        let mut open = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (dir, items) in groups.iter_mut().enumerate() {
                items.sort();
                let title = format!("{}  {}  ({})", FOLDER_ICONS[dir], naming::DIRS[dir], items.len());
                egui::CollapsingHeader::new(RichText::new(title).strong())
                    .id_salt(dir)
                    .default_open(dir <= naming::APPS)
                    .show(ui, |ui| {
                        if items.is_empty() {
                            ui.weak("empty");
                        }
                        for (name, i) in items.iter() {
                            let f = &self.files[*i];
                            let is_sel = self.selected.as_ref().is_some_and(|(n, k)| n == &f.name && *k == f.kind);
                            let label = if f.crc_ok { name.clone() } else { format!("⚠ {name}") };
                            let resp = ui.add(
                                egui::Button::selectable(is_sel, label)
                                    .shortcut_text(human_size(f.data.len()))
                                    .min_size(Vec2::new(ui.available_width(), 0.0)),
                            );
                            let resp = if f.crc_ok { resp } else { resp.on_hover_text("Checksum mismatch: file may be corrupt") };
                            if resp.clicked() {
                                open = Some(*i);
                            }
                        }
                    });
            }
        });
        if let Some(i) = open {
            let f = self.files[i].clone();
            self.open_file(&f);
        }
    }

    fn empty_state(&self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.label(RichText::new("🔌").size(48.0));
            ui.add_space(8.0);
            ui.label(RichText::new("Plug in your HP Prime").size(20.0).strong());
            ui.add_space(4.0);
            ui.weak("Connect it with a USB cable and switch it on. It is detected automatically.");
            if cfg!(target_os = "linux") {
                ui.add_space(12.0);
                ui.weak("Not detected on Linux? Install the udev rule:");
                ui.code("sudo cp packaging/70-hp-prime.rules /etc/udev/rules.d/ && sudo udevadm control --reload");
            }
        });
    }

    fn screen_view(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(12.0);
            let Some(tex) = &self.shot_tex else {
                ui.add_space(80.0);
                ui.spinner();
                ui.weak("Taking a screenshot…");
                return;
            };
            // Room left after the bezel padding and the button row.
            let avail = ui.available_size() - Vec2::new(44.0, 80.0);
            let native = tex.size_vec2();
            // Whole-number zoom keeps the calculator's pixels crisp.
            let scale = (avail.x / native.x).min(avail.y / native.y).floor().clamp(1.0, 3.0);
            let img = native * scale;
            let pad = 14.0;
            // Calculator-like bezel, same in both themes.
            let (rect, _) = ui.allocate_exact_size(img + Vec2::splat(2.0 * pad), egui::Sense::hover());
            let painter = ui.painter_at(rect.expand(24.0));
            painter.add(ui.visuals().popup_shadow.as_shape(rect, 14));
            painter.rect_filled(rect, 14, Color32::from_gray(28));
            painter.rect_stroke(rect, 14, egui::Stroke::new(1.0, Color32::from_gray(70)), egui::StrokeKind::Inside);
            let img_rect = egui::Rect::from_center_size(rect.center(), img);
            egui::Image::new((tex.id(), img)).corner_radius(4).paint_at(ui, img_rect);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                // Center the row.
                let w = 330.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui.button("📷 Refresh").clicked() {
                        self.request(Request::Screenshot);
                    }
                });
                if ui.button("💾 Save PNG…").clicked() {
                    if let (Some(png), Some(p)) =
                        (&self.shot_png, rfd::FileDialog::new().set_file_name("screen.png").save_file())
                    {
                        match std::fs::write(&p, png) {
                            Ok(()) => self.set_status(format!("Saved {}", p.display()), false),
                            Err(e) => self.set_status(e.to_string(), true),
                        }
                    }
                }
                ui.toggle_value(&mut self.live, "● Live").on_hover_text("Refresh the screen every 2 seconds");
            });
        });
    }

    fn file_view(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.selected_file().cloned() else {
            self.selected = None;
            self.editor = None;
            return;
        };
        let (dir, disk_name, bytes) = naming::to_file(&f);
        let mut close = false;

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{}  {disk_name}", FOLDER_ICONS[dir])).size(18.0).strong());
            ui.weak(format!("{} · {}", f.kind.label(), human_size(f.data.len())));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("✕").on_hover_text("Close").clicked() {
                    close = true;
                }
                if ui.button("💾 Save to computer…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&disk_name).save_file() {
                        match std::fs::write(&p, &bytes) {
                            Ok(()) => self.set_status(format!("Saved {}", p.display()), false),
                            Err(e) => self.set_status(e.to_string(), true),
                        }
                    }
                }
                if let Some(ed) = &mut self.editor {
                    let changed = ed.text != ed.original;
                    if ui.add_enabled(changed, egui::Button::new("↺ Revert")).clicked() {
                        ed.text = ed.original.clone();
                    }
                    let send = egui::Button::new(RichText::new("⬆ Send to calculator").strong());
                    if ui.add_enabled(changed && !self.busy && self.device.is_some(), send).clicked() {
                        let edited = PrimeFile::from_text(ed.file.name.clone(), ed.file.kind, &ed.text);
                        let _ = self.tx.send(Request::PushFile(edited));
                    }
                    if changed {
                        ui.colored_label(ui.visuals().warn_fg_color, "● unsaved changes");
                    }
                }
            });
        });
        ui.separator();

        let frame = egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6).inner_margin(8);
        frame.show(ui, |ui| {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| match &mut self.editor {
                Some(ed) => {
                    ui.add(
                        egui::TextEdit::multiline(&mut ed.text)
                            .code_editor()
                            .frame(egui::Frame::NONE)
                            .desired_width(f32::INFINITY)
                            .desired_rows(30),
                    );
                }
                None => {
                    ui.weak(format!("Binary object, {} bytes. First bytes:", f.data.len()));
                    ui.add_space(4.0);
                    ui.monospace(hex_dump(&f.data, 1024));
                }
            });
        });

        if close {
            self.selected = None;
            self.editor = None;
        }
    }

    fn drop_overlay(&self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("primelink-drop-overlay")));
        let accent = ctx.style_of(ctx.theme()).visuals.selection.bg_fill;
        painter.rect_filled(rect, 0, Color32::from_black_alpha(140));
        painter.rect_stroke(rect.shrink(16.0), 12, egui::Stroke::new(3.0, accent), egui::StrokeKind::Inside);
        let msg = if self.device.is_some() { "Drop to send to the calculator" } else { "Connect a calculator first" };
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(26.0), Color32::WHITE);
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.handle_events(&ctx);
        let connected = self.device.is_some();

        let dropped: Vec<_> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect()
        });
        if !dropped.is_empty() && connected {
            self.request(Request::Push(dropped));
        }

        if self.live && connected && !self.busy && self.last_shot.elapsed() >= LIVE_INTERVAL {
            self.last_shot = Instant::now();
            self.request(Request::Screenshot);
        }
        if self.live {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        egui::Panel::top("toolbar")
            .frame(egui::Frame::side_top_panel(root.style()).inner_margin(egui::Margin::symmetric(10, 8)))
            .show(root, |ui| self.toolbar(ui));
        egui::Panel::bottom("status")
            .frame(egui::Frame::side_top_panel(root.style()).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(root, |ui| self.status_bar(ui));
        egui::Panel::left("browser").resizable(true).default_size(260.0).min_size(200.0).show(root, |ui| self.browser(ui));
        egui::CentralPanel::default().show(root, |ui| {
            if !connected {
                self.empty_state(ui);
            } else if self.selected.is_some() {
                self.file_view(ui);
            } else {
                self.screen_view(ui);
            }
        });

        self.drop_overlay(&ctx);
        if let Some(s) = self.snapshot.take() {
            self.snapshot = s.step(self, &ctx);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let t = match self.theme {
            ThemePreference::Dark => "dark",
            ThemePreference::Light => "light",
            ThemePreference::System => "system",
        };
        storage.set_string("theme", t.into());
    }
}

fn parse_theme(s: &str) -> ThemePreference {
    match s {
        "dark" => ThemePreference::Dark,
        "light" => ThemePreference::Light,
        _ => ThemePreference::System,
    }
}

fn status_chip(ui: &mut egui::Ui, connected: bool, name: Option<&str>) {
    let (color, text) = if connected {
        (Color32::from_rgb(46, 160, 67), name.unwrap_or("HP Prime connected"))
    } else {
        (Color32::GRAY, "No calculator")
    };
    egui::Frame::new()
        .fill(color.gamma_multiply(0.15))
        .stroke(egui::Stroke::new(1.0, color.gamma_multiply(0.6)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(color, "●");
                ui.label(text);
            });
        });
}

fn human_size(n: usize) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

fn hex_dump(data: &[u8], max: usize) -> String {
    let mut s = String::new();
    for (row, chunk) in data[..data.len().min(max)].chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        let ascii: String = chunk.iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' }).collect();
        s.push_str(&format!("{:06x}  {:<48}  {ascii}\n", row * 16, hex.join(" ")));
    }
    if data.len() > max {
        s.push_str("…\n");
    }
    s
}

/// Debug hook for checking the UI without clicking: `PRIMELINK_UI_SNAPSHOT=out.png`
/// (optionally `PRIMELINK_UI_SELECT=HELLO.ppl`) saves a screenshot of the window once the
/// contents are loaded, then exits. Use with `PRIMELINK_FAKE=1`.
struct Snapshot {
    path: String,
    select: Option<String>,
    frames: u32,
}

impl Snapshot {
    fn from_env() -> Option<Self> {
        Some(Self {
            path: std::env::var("PRIMELINK_UI_SNAPSHOT").ok()?,
            select: std::env::var("PRIMELINK_UI_SELECT").ok(),
            frames: 0,
        })
    }

    fn step(mut self, app: &mut App, ctx: &egui::Context) -> Option<Self> {
        ctx.request_repaint();
        if !(app.listed && app.shot_tex.is_some() && !app.busy) {
            return Some(self);
        }
        self.frames += 1;
        if self.frames == 5 {
            if let Some(f) = self.select.as_ref().and_then(|n| app.files.iter().find(|f| &f.disk_name() == n)).cloned() {
                app.open_file(&f);
            }
        }
        if self.frames == 20 {
            let path = self.path.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                if let Some(buf) = image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, rgba) {
                    let _ = buf.save(&path);
                }
                std::process::exit(0);
            })));
        }
        Some(self)
    }
}
