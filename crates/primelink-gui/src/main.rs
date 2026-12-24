mod community;
mod content;
mod highlight;
mod logging;
mod pr1sme;
mod tools;
mod worker;

use eframe::egui::{
    self, Color32, Key, KeyboardShortcut, Modifiers, RichText, ThemePreference, Vec2,
};
use primelink_core::{naming, DeviceInfo, FileType, PrimeFile, ScreenshotFormat};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use worker::{Event, Request};

const LIVE_INTERVAL: Duration = Duration::from_secs(2);
const FOLDER_ICONS: [&str; 5] = ["📜", "📝", "📦", "🔢", "⚙"];
/// Below this toolbar width, buttons show only their icon (label moves to the tooltip).
const COMPACT_WIDTH: f32 = 1000.0;

const SC_SEND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SC_FILTER: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const SC_NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SC_REFRESH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const SC_CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);

fn main() -> eframe::Result<()> {
    logging::init();
    let forced_size: Option<[f32; 2]> = std::env::var("PRIMELINK_UI_SIZE").ok().and_then(|s| {
        let (w, h) = s.split_once('x')?;
        Some([w.parse().ok()?, h.parse().ok()?])
    });
    let size = forced_size.unwrap_or([1100.0, 700.0]);
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_min_inner_size([760.0, 480.0])
            .with_title("PrimeLink")
            .with_app_id("primelink")
            .with_icon(Arc::new(app_icon())),
        // A forced size (snapshot testing) must not be overridden by the remembered one.
        persist_window: forced_size.is_none(),
        ..Default::default()
    };
    eframe::run_native("PrimeLink", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// A text object open in the editor. May not exist on the calculator yet (`is_new`).
struct Editor {
    file: PrimeFile,
    text: String,
    /// Text as last sent (calculator object) or saved (local file).
    original: String,
    is_new: bool,
    /// Set when editing a file on this computer (Computer pane) instead of the calculator.
    local: Option<PathBuf>,
}

impl Editor {
    fn dirty(&self) -> bool {
        self.is_new || self.text != self.original
    }
}

/// Something waiting for "discard unsaved changes?" confirmation.
enum Pending {
    Open(PrimeFile),
    Close,
    New,
}

struct NewDialog {
    name: String,
    kind: FileType,
}

struct Toast {
    text: String,
    error: bool,
    at: Instant,
}

struct App {
    tx: Sender<Request>,
    rx: Receiver<Event>,
    device: Option<DeviceInfo>,
    info: Vec<String>,
    files: Vec<PrimeFile>,
    listed: bool,
    progress: Option<usize>,
    filter: String,
    focus_filter: bool,
    selected: Option<(String, FileType)>,
    editor: Option<Editor>,
    pending: Option<Pending>,
    new_dialog: Option<NewDialog>,
    show_info: bool,
    shot_png: Option<Vec<u8>>,
    shot_tex: Option<egui::TextureHandle>,
    live: bool,
    last_shot: Instant,
    status: String,
    status_is_error: bool,
    toasts: Vec<Toast>,
    busy: bool,
    theme: ThemePreference,
    snapshot: Option<Snapshot>,
    tools: tools::Tools,
    community: community::Community,
    show_community: bool,
    pr1sme: pr1sme::Pr1sme,
    show_pr1sme: bool,
    content: content::Content,
    /// Left panel shows the computer's working folder instead of the calculator.
    show_computer: bool,
    shot_format: ScreenshotFormat,
    /// Folder view (Linux): mountpoint while the calculator is shown as a folder.
    mounted: Option<PathBuf>,
    /// All calculators plugged in.
    devices: Vec<DeviceInfo>,
    /// Clone target waiting for confirmation.
    clone_confirm: Option<DeviceInfo>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (req_tx, req_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        let ctx = cc.egui_ctx.clone();
        worker::spawn(req_rx, ev_tx, move || ctx.request_repaint());

        let saved = cc.storage.and_then(|s| s.get_string("theme"));
        let content_folder = cc.storage.and_then(|s| s.get_string("content_folder")).map(PathBuf::from);
        let theme = std::env::var("PRIMELINK_THEME")
            .ok()
            .or(saved)
            .map_or(ThemePreference::System, |s| parse_theme(&s));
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
            progress: None,
            filter: String::new(),
            focus_filter: false,
            selected: None,
            editor: None,
            pending: None,
            new_dialog: None,
            show_info: false,
            shot_png: None,
            shot_tex: None,
            live: false,
            last_shot: Instant::now(),
            status: "Waiting for calculator…".into(),
            status_is_error: false,
            toasts: Vec::new(),
            busy: false,
            theme,
            snapshot: Snapshot::from_env(),
            tools: tools::Tools::default(),
            community: community::Community::default(),
            show_community: false,
            pr1sme: pr1sme::Pr1sme::default(),
            show_pr1sme: false,
            content: content::Content::new(content_folder),
            show_computer: false,
            shot_format: ScreenshotFormat::default(),
            mounted: None,
            devices: Vec::new(),
            clone_confirm: None,
        }
    }

    fn request(&self, r: Request) {
        let _ = self.tx.send(r);
    }

    fn set_status(&mut self, s: impl Into<String>, error: bool) {
        self.status = s.into();
        self.status_is_error = error;
    }

    fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.set_status(text.clone(), error);
        self.toasts.push(Toast {
            text,
            error,
            at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn dirty(&self) -> bool {
        self.editor.as_ref().is_some_and(Editor::dirty)
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Connected(d) => {
                    self.set_status("Calculator connected", false);
                    self.device = Some(d);
                    self.listed = false;
                    self.request(Request::Info);
                    self.request(Request::Screenshot(self.shot_format));
                    self.request(Request::List);
                }
                Event::Disconnected => {
                    self.device = None;
                    self.info.clear();
                    self.files.clear();
                    self.listed = false;
                    self.progress = None;
                    self.live = false;
                    self.shot_tex = None;
                    self.shot_png = None;
                    // Keep unsaved edits so they can be sent after reconnecting.
                    if !self.dirty() {
                        self.selected = None;
                        self.editor = None;
                    }
                    self.toast("Calculator disconnected", false);
                }
                Event::Info(s) => self.info = s,
                Event::Devices(d) => self.devices = d,
                Event::Screenshot(png) => {
                    match image::load_from_memory(&png) {
                        Ok(img) => {
                            let img = img.to_rgba8();
                            let size = [img.width() as usize, img.height() as usize];
                            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                            self.shot_tex =
                                Some(ctx.load_texture("screen", ci, egui::TextureOptions::NEAREST));
                        }
                        Err(e) => {
                            self.set_status(format!("Screenshot could not be decoded: {e}"), true)
                        }
                    }
                    self.shot_png = Some(png);
                    self.last_shot = Instant::now();
                }
                Event::Files(f) => {
                    self.files = f;
                    self.listed = true;
                    self.progress = None;
                }
                Event::Progress(n) => self.progress = Some(n),
                Event::Sent(f) => {
                    if let Some(e) = self
                        .editor
                        .as_mut()
                        .filter(|e| e.file.name == f.name && e.file.kind == f.kind)
                    {
                        // Only clear "unsaved" if the text was not edited again while sending.
                        // A local file stays "unsaved" until saved to disk.
                        if e.local.is_none() && naming::decode_text(&f.data).as_deref() == Some(e.text.as_str()) {
                            e.original = e.text.clone();
                        }
                        if e.local.is_none() {
                            e.is_new = false;
                            e.file = f.clone();
                        }
                    }
                    match self
                        .files
                        .iter_mut()
                        .find(|g| g.name == f.name && g.kind == f.kind)
                    {
                        Some(g) => *g = f,
                        None => self.files.push(f),
                    }
                }
                Event::Done(s) => self.toast(s, false),
                Event::Status(s) => self.set_status(s, false),
                Event::Error(e) => {
                    self.progress = None;
                    self.toast(e, true);
                }
                Event::Busy(b) => self.busy = b,
                Event::RawReply(line) => self.tools.push_log(line),
                Event::Mounted(m) => {
                    if let Some(dir) = &m {
                        self.toast(format!("Calculator shown as a folder at {}", dir.display()), false);
                    }
                    self.mounted = m;
                }
            }
        }
    }

    // ---------- navigation with unsaved-changes guard ----------

    fn request_open(&mut self, f: PrimeFile) {
        if self
            .selected
            .as_ref()
            .is_some_and(|(n, k)| *n == f.name && *k == f.kind)
        {
            return;
        }
        if self.dirty() {
            self.pending = Some(Pending::Open(f));
        } else {
            self.open_file(&f);
        }
    }

    fn request_close(&mut self) {
        if self.dirty() {
            self.pending = Some(Pending::Close);
        } else {
            self.close_file();
        }
    }

    fn request_new(&mut self) {
        if self.dirty() {
            self.pending = Some(Pending::New);
        } else {
            self.new_dialog = Some(NewDialog {
                name: String::new(),
                kind: FileType::Program,
            });
        }
    }

    fn open_file(&mut self, f: &PrimeFile) {
        self.show_community = false;
        self.show_pr1sme = false;
        self.selected = Some((f.name.clone(), f.kind));
        self.editor = f
            .kind
            .is_text()
            .then(|| naming::decode_text(&f.data))
            .flatten()
            .map(|text| Editor {
                file: f.clone(),
                original: text.clone(),
                text,
                is_new: false,
                local: None,
            });
    }

    /// Open a file from the Computer pane.
    fn open_local(&mut self, path: PathBuf, f: PrimeFile) {
        if self.dirty() {
            self.toast("Send or revert the open file first", true);
            return;
        }
        let Some(text) = f.kind.is_text().then(|| naming::decode_text(&f.data)).flatten() else {
            self.toast(format!("{} is not text; use right-click → Send", f.disk_name()), false);
            return;
        };
        self.show_community = false;
        self.show_pr1sme = false;
        self.selected = Some((f.name.clone(), f.kind));
        self.editor = Some(Editor { file: f, original: text.clone(), text, is_new: false, local: Some(path) });
    }

    /// Save the local file being edited.
    fn save_local(&mut self) {
        let Some(ed) = &mut self.editor else { return };
        let Some(path) = ed.local.clone() else { return };
        match content::save_text(&path, &ed.text) {
            Ok(()) => {
                ed.original = ed.text.clone();
                log::info!("saved {}", path.display());
                self.toast(format!("Saved {}", path.display()), false);
                self.content.rescan();
            }
            Err(e) => self.toast(format!("{}: {e}", path.display()), true),
        }
    }

    fn close_file(&mut self) {
        self.selected = None;
        self.editor = None;
    }

    fn create_new(&mut self, name: &str, kind: FileType) {
        let text = match kind {
            FileType::Program => format!("EXPORT {name}()\nBEGIN\n  \nEND;\n"),
            _ => String::new(),
        };
        self.selected = Some((name.to_string(), kind));
        self.editor = Some(Editor {
            file: PrimeFile::from_text(name, kind, &text),
            original: String::new(),
            text,
            is_new: true,
            local: None,
        });
    }

    fn send_editor(&mut self) {
        let Some(ed) = &self.editor else { return };
        if (!ed.dirty() && ed.local.is_none()) || self.busy || self.device.is_none() {
            return;
        }
        let f = PrimeFile::from_text(ed.file.name.clone(), ed.file.kind, &ed.text);
        self.request(Request::PushFile(f));
    }

    fn selected_file(&self) -> Option<PrimeFile> {
        if let Some(ed) = &self.editor {
            return Some(ed.file.clone());
        }
        let (name, kind) = self.selected.as_ref()?;
        self.files
            .iter()
            .find(|f| &f.name == name && f.kind == *kind)
            .cloned()
    }

    fn save_to_computer(&mut self, f: &PrimeFile) {
        let (_, name, bytes) = naming::to_file(f);
        if let Some(p) = rfd::FileDialog::new().set_file_name(&name).save_file() {
            match std::fs::write(&p, bytes) {
                Ok(()) => self.toast(format!("Saved {}", p.display()), false),
                Err(e) => self.toast(e.to_string(), true),
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let modal_open = self.pending.is_some() || self.new_dialog.is_some();
        if modal_open {
            return;
        }
        let (send, filter, new, refresh, close) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SC_SEND),
                i.consume_shortcut(&SC_FILTER),
                i.consume_shortcut(&SC_NEW),
                i.consume_shortcut(&SC_REFRESH),
                i.consume_shortcut(&SC_CLOSE),
            )
        });
        if send {
            if self.editor.as_ref().is_some_and(|e| e.local.is_some()) {
                self.save_local();
            } else {
                self.send_editor();
            }
        }
        if filter {
            self.focus_filter = true;
        }
        if new && self.device.is_some() {
            self.request_new();
        }
        if refresh && self.device.is_some() && !self.busy {
            self.request(Request::List);
        }
        if close && self.selected.is_some() {
            self.request_close();
        }
    }

    // ---------- panels ----------

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let connected = self.device.is_some();
        let compact = ui.available_width() < COMPACT_WIDTH;
        let ctx = ui.ctx().clone();
        // Icon-only when narrow; full label always in the tooltip.
        let btn = |icon: &str, label: &str| {
            egui::Button::new(if compact {
                icon.to_string()
            } else {
                format!("{icon} {label}")
            })
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new("PrimeLink").strong().size(18.0));
            ui.add_space(4.0);
            let name = self.info.first().map(String::as_str);
            if status_chip(ui, connected, name, compact).on_hover_text("Show calculator info").clicked() && connected {
                self.show_info = true;
            }
            ui.add_space(8.0);

            let usable = connected && !self.busy && self.mounted.is_none();
            ui.add_enabled_ui(usable, |ui| {
                if ui
                    .add(btn("⟳", "Refresh"))
                    .on_hover_text(format!("Read the calculator contents again ({})", ctx.format_shortcut(&SC_REFRESH)))
                    .clicked()
                {
                    self.request(Request::List);
                }
                if ui
                    .add(btn("➕", "New…"))
                    .on_hover_text(format!("New program or note ({})", ctx.format_shortcut(&SC_NEW)))
                    .clicked()
                {
                    self.request_new();
                }
                if ui.add(btn("⬆", "Send files…")).on_hover_text("Send files (or drop them on the window)").clicked() {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter("Calculator files", &["ppl", "txt", "hpapp", "hplist", "hpmatrix", "hpprgm", "hpnote"])
                        .add_filter("All files (no extension = compiled program)", &["*"])
                        .pick_files()
                    {
                        self.request(Request::Push(paths));
                    }
                }
                let backup_label = if compact { "💾".to_string() } else { "💾 Backup ▾".to_string() };
                ui.menu_button(backup_label, |ui| {
                    if ui.button("💾 Back up everything…").on_hover_text("Save every object into a folder").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.request(Request::Backup(dir));
                        }
                    }
                    if ui
                        .button("♻ Restore from backup…")
                        .on_hover_text("Send every file of a backup folder to the calculator")
                        .clicked()
                    {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            self.request(Request::Restore(dir));
                        }
                    }
                    let current = self.device.as_ref().map(|d| d.path.clone());
                    let others: Vec<DeviceInfo> =
                        self.devices.iter().filter(|d| Some(&d.path) != current.as_ref()).cloned().collect();
                    let r = ui.add_enabled(!others.is_empty(), egui::Button::new("⧉ Clone to another calculator…"));
                    let r = r.on_disabled_hover_text("Plug in a second calculator to copy everything to it");
                    if r.clicked() {
                        self.clone_confirm = others.into_iter().next();
                    }
                })
                .response
                .on_hover_text("Backup, restore and clone");
            });
            // Tools menu is always open: the log is needed most when something went wrong.
            {
                let tools_label = if compact { "🛠".to_string() } else { "🛠 Tools ▾".to_string() };
                let ready = connected && !self.busy;
                ui.menu_button(tools_label, |ui| {
                    let free = ready && self.mounted.is_none();
                    if ui.add_enabled(free, egui::Button::new("🕒 Set clock")).on_hover_text("Set the calculator clock to this computer's time").clicked() {
                        self.request(Request::SetTime);
                    }
                    if ui.add_enabled(free, egui::Button::new("💬 Send message…")).clicked() {
                        self.tools.show_tab(tools::Tab::Message);
                    }
                    if ui.add_enabled(free, egui::Button::new("⌨ Press key…")).clicked() {
                        self.tools.show_tab(tools::Tab::Key);
                    }
                    if ui.add_enabled(free, egui::Button::new("🔧 Raw command…")).clicked() {
                        self.tools.show_tab(tools::Tab::Raw);
                    }
                    if ui.button("📜 Log…").on_hover_text("What PrimeLink did; optional USB traffic recording").clicked() {
                        self.tools.show_tab(tools::Tab::Log);
                    }
                    if ui.add_enabled(connected, egui::Button::new("ℹ Calculator info")).clicked() {
                        self.show_info = true;
                    }
                    #[cfg(target_os = "linux")]
                    ui.add_enabled_ui(ready, |ui| {
                        ui.separator();
                        match &self.mounted {
                            None => {
                                if ui
                                    .button("📂 Show as folder…")
                                    .on_hover_text("Open the calculator in your file manager (needs fuse3)")
                                    .clicked()
                                {
                                    if let Some(dir) = rfd::FileDialog::new().set_title("Choose an empty folder").pick_folder() {
                                        self.request(Request::Mount(dir));
                                    }
                                }
                            }
                            Some(_) => {
                                if ui.button("⏏ Close folder view").clicked() {
                                    self.request(Request::Unmount);
                                }
                            }
                        }
                    });
                })
                .response
                .on_hover_text("Clock, message, key press, raw command, log, folder view");
            }
            let label = if compact { "🌐".to_string() } else { "🌐 Community".to_string() };
            if ui
                .toggle_value(&mut self.show_community, label)
                .on_hover_text("Programs shared by others (hpcalc.org, GitHub), and sharing your own")
                .clicked()
                && self.show_community
            {
                self.show_pr1sme = false;
            }
            let label = if compact { "🧪".to_string() } else { "🧪 Pr1sme".to_string() };
            if ui
                .toggle_value(&mut self.show_pr1sme, label)
                .on_hover_text("Pr1sme on an HP Prime G2: checks and the guided first test (RAM boot, nothing written)")
                .clicked()
                && self.show_pr1sme
            {
                self.show_community = false;
            }
            ui.add_enabled(false, btn("⚡", "Update firmware")).on_disabled_hover_text(
                "Update firmware: not available yet, the update protocol is still being reverse engineered",
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let before = self.theme;
                ui.selectable_value(&mut self.theme, ThemePreference::Dark, "🌙").on_hover_text("Dark theme");
                ui.selectable_value(&mut self.theme, ThemePreference::Light, "☀").on_hover_text("Light theme");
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
                if let Some(v) = self
                    .info
                    .iter()
                    .find(|s| s.to_lowercase().contains("version"))
                {
                    ui.weak(v);
                }
            });
        });
    }

    fn browser(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let filter_resp = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .hint_text(format!(
                    "🔍 Filter  ({})",
                    ui.ctx().format_shortcut(&SC_FILTER)
                ))
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut self.focus_filter) {
            filter_resp.request_focus();
        }
        if filter_resp.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.filter.clear();
        }
        ui.add_space(4.0);

        if self.device.is_none() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| ui.weak("No calculator connected"));
            return;
        }
        if !self.listed {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spinner();
                match self.progress {
                    Some(n) => ui.weak(format!("Reading contents… {n} objects")),
                    None => ui.weak("Reading contents…"),
                }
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
        if !filter.is_empty() && groups.iter().all(Vec::is_empty) {
            ui.weak(format!("Nothing matches “{}”", self.filter));
            return;
        }

        let mut open = None;
        let mut save = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (dir, items) in groups.iter_mut().enumerate() {
                    if !filter.is_empty() && items.is_empty() {
                        continue;
                    }
                    items.sort();
                    let title = format!(
                        "{}  {}  ({})",
                        FOLDER_ICONS[dir],
                        naming::DIRS[dir],
                        items.len()
                    );
                    egui::CollapsingHeader::new(RichText::new(title).strong())
                        .id_salt(("primelink-folder", dir))
                        .default_open(dir <= naming::APPS)
                        .open(if filter.is_empty() { None } else { Some(true) })
                        .show(ui, |ui| {
                            if items.is_empty() {
                                ui.weak("empty");
                            }
                            for (name, i) in items.iter() {
                                let f = &self.files[*i];
                                let is_sel = self
                                    .selected
                                    .as_ref()
                                    .is_some_and(|(n, k)| n == &f.name && *k == f.kind);
                                let label = if f.crc_ok {
                                    name.clone()
                                } else {
                                    format!("⚠ {name}")
                                };
                                let resp = ui.add(
                                    egui::Button::selectable(is_sel, label)
                                        .shortcut_text(human_size(f.data.len()))
                                        .min_size(Vec2::new(ui.available_width(), 0.0)),
                                );
                                let resp = if f.crc_ok {
                                    resp
                                } else {
                                    resp.on_hover_text("Checksum mismatch: file may be corrupt")
                                };
                                if resp.clicked() {
                                    open = Some(*i);
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Open").clicked() {
                                        open = Some(*i);
                                        ui.close();
                                    }
                                    if ui.button("💾 Save to computer…").clicked() {
                                        save = Some(*i);
                                        ui.close();
                                    }
                                    if ui.button("📋 Copy name").clicked() {
                                        ui.ctx().copy_text(f.name.clone());
                                        ui.close();
                                    }
                                });
                            }
                        });
                }
            });
        if let Some(i) = open {
            let f = self.files[i].clone();
            self.request_open(f);
        }
        if let Some(i) = save {
            let f = self.files[i].clone();
            self.save_to_computer(&f);
        }
    }

    fn mounted_view(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.mounted.clone() else { return };
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.label(RichText::new("📂").size(48.0));
            ui.add_space(8.0);
            ui.label(RichText::new("Calculator shown as a folder").size(20.0).strong());
            ui.add_space(4.0);
            ui.monospace(dir.display().to_string());
            ui.weak("Open it in your file manager. Programs are .ppl, notes .txt; files are sent when saved.");
            ui.weak("The rest of PrimeLink is paused while the folder view uses the calculator.");
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - 330.0) / 2.0).max(0.0));
                if ui.button("🗁 Open in file manager").clicked() {
                    if let Err(e) = open_in_file_manager(&dir) {
                        self.toast(format!("Could not open the file manager: {e}"), true);
                    }
                }
                #[cfg(target_os = "linux")]
                if ui.button("⏏ Close folder view").clicked() {
                    self.request(Request::Unmount);
                }
            });
        });
    }

    fn empty_state(&self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.22);
            ui.label(RichText::new("🔌").size(52.0));
            ui.add_space(8.0);
            ui.label(RichText::new("Plug in your HP Prime").size(22.0).strong());
            ui.add_space(4.0);
            ui.weak("Connect it with a USB cable and switch it on. It is detected automatically.");
            if cfg!(target_os = "linux") {
                ui.add_space(16.0);
                ui.weak("Not detected on Linux? Install the udev rule, then replug:");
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
            let scale = (avail.x / native.x)
                .min(avail.y / native.y)
                .floor()
                .clamp(1.0, 3.0);
            let img = native * scale;
            let pad = 14.0;
            // Calculator-like bezel, same in both themes.
            let (rect, _) =
                ui.allocate_exact_size(img + Vec2::splat(2.0 * pad), egui::Sense::hover());
            let painter = ui.painter_at(rect.expand(24.0));
            painter.add(ui.visuals().popup_shadow.as_shape(rect, 14));
            painter.rect_filled(rect, 14, Color32::from_gray(28));
            painter.rect_stroke(
                rect,
                14,
                egui::Stroke::new(1.0, Color32::from_gray(70)),
                egui::StrokeKind::Inside,
            );
            let img_rect = egui::Rect::from_center_size(rect.center(), img);
            egui::Image::new((tex.id(), img))
                .corner_radius(4)
                .paint_at(ui, img_rect);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let w = 580.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                ui.add_enabled_ui(!self.busy, |ui| {
                    if ui.button("📷 Refresh").clicked() {
                        self.request(Request::Screenshot(self.shot_format));
                    }
                });
                if ui.button("💾 Save PNG…").clicked() {
                    if let (Some(png), Some(p)) = (
                        self.shot_png.clone(),
                        rfd::FileDialog::new()
                            .set_file_name("screen.png")
                            .save_file(),
                    ) {
                        match std::fs::write(&p, png) {
                            Ok(()) => self.toast(format!("Saved {}", p.display()), false),
                            Err(e) => self.toast(e.to_string(), true),
                        }
                    }
                }
                if ui.button("📋 Copy").on_hover_text("Copy the screenshot to the clipboard").clicked() {
                    match self.shot_png.as_deref().map(image::load_from_memory) {
                        Some(Ok(img)) => {
                            let img = img.to_rgba8();
                            let size = [img.width() as usize, img.height() as usize];
                            ui.ctx().copy_image(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()));
                            self.toast("Screenshot copied", false);
                        }
                        Some(Err(e)) => self.toast(format!("Could not copy: {e}"), true),
                        None => {}
                    }
                }
                ui.toggle_value(&mut self.live, "● Live")
                    .on_hover_text("Refresh the screen every 2 seconds");
                let before = self.shot_format;
                egui::ComboBox::from_id_salt("shot-format")
                    .selected_text(format_label(self.shot_format))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for f in [
                            ScreenshotFormat::Png320x240x16,
                            ScreenshotFormat::Png320x240x4,
                            ScreenshotFormat::Png160x120x16,
                            ScreenshotFormat::Png160x120x4,
                        ] {
                            ui.selectable_value(&mut self.shot_format, f, format_label(f));
                        }
                    })
                    .response
                    .on_hover_text("Screenshot size and colour depth");
                if self.shot_format != before && !self.busy {
                    self.request(Request::Screenshot(self.shot_format));
                }
            });
        });
    }

    fn file_view(&mut self, ui: &mut egui::Ui) {
        let Some(f) = self.selected_file() else {
            self.close_file();
            return;
        };
        let (dir, disk_name, _) = naming::to_file(&f);
        let connected = self.device.is_some();
        let compact = ui.available_width() < 700.0;
        let (mut close, mut save, mut send) = (false, false, false);
        let shortcut = |sc: &KeyboardShortcut| ui.ctx().format_shortcut(sc);
        let (send_hint, close_hint) = (shortcut(&SC_SEND), shortcut(&SC_CLOSE));

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{}  {disk_name}", FOLDER_ICONS[dir]))
                    .size(18.0)
                    .strong(),
            );
            let meta = match &self.editor {
                Some(Editor { local: Some(_), .. }) => format!("{} · on this computer", f.kind.label()),
                Some(e) if e.is_new => {
                    format!("{} · new, not on the calculator yet", f.kind.label())
                }
                _ => format!("{} · {}", f.kind.label(), human_size(f.data.len())),
            };
            let local_path = self.editor.as_ref().and_then(|e| e.local.as_ref()).map(|p| p.display().to_string());
            let r = ui.weak(meta);
            if let Some(p) = local_path {
                r.on_hover_text(p);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui
                    .button("✕")
                    .on_hover_text(format!("Close ({close_hint})"))
                    .clicked();
                let is_local = self.editor.as_ref().is_some_and(|e| e.local.is_some());
                save = ui
                    .button(match (compact, is_local) {
                        (true, _) => "💾",
                        (false, true) => "💾 Save",
                        (false, false) => "💾 Save to computer…",
                    })
                    .on_hover_text(if is_local {
                        format!("Save the file ({send_hint})")
                    } else {
                        "Save to computer".to_string()
                    })
                    .clicked();
                if let Some(ed) = &mut self.editor {
                    let dirty = ed.dirty();
                    if !ed.is_new
                        && ui
                            .add_enabled(
                                ed.text != ed.original,
                                egui::Button::new(if compact { "↺" } else { "↺ Revert" }),
                            )
                            .on_hover_text("Undo all changes")
                            .clicked()
                    {
                        ed.text = ed.original.clone();
                    }
                    let label = if compact {
                        "⬆".to_string()
                    } else {
                        "⬆ Send to calculator".to_string()
                    };
                    let mut button = egui::Button::new(RichText::new(label).strong());
                    if dirty && connected {
                        button = button.fill(ui.visuals().selection.bg_fill);
                    }
                    let hint = if connected && ed.local.is_some() {
                        "Send to calculator".to_string()
                    } else if connected {
                        format!("Send to calculator ({send_hint})")
                    } else {
                        "Connect the calculator to send".to_string()
                    };
                    let sendable = dirty || ed.local.is_some();
                    send = ui
                        .add_enabled(sendable && !self.busy && connected, button)
                        .on_hover_text(hint)
                        .clicked()
                        || send;
                    if dirty {
                        ui.colored_label(ui.visuals().warn_fg_color, "●")
                            .on_hover_text("Unsaved changes");
                    }
                }
            });
        });
        ui.separator();

        let frame = egui::Frame::new()
            .fill(ui.visuals().extreme_bg_color)
            .corner_radius(6)
            .inner_margin(8);
        frame.show(ui, |ui| {
            egui::ScrollArea::both()
                .auto_shrink(false)
                .show(ui, |ui| match &mut self.editor {
                    Some(ed) => {
                        let is_code =
                            matches!(ed.file.kind, FileType::Program | FileType::AppProgram);
                        let mut layouter =
                            |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                                let font = egui::TextStyle::Monospace.resolve(ui.style());
                                let job = if is_code {
                                    highlight::layout(text.as_str(), ui.visuals(), font, wrap)
                                } else {
                                    egui::text::LayoutJob::simple(
                                        text.as_str().to_owned(),
                                        font,
                                        ui.visuals().text_color(),
                                        wrap,
                                    )
                                };
                                ui.painter().layout_job(job)
                            };
                        ui.add(
                            egui::TextEdit::multiline(&mut ed.text)
                                .code_editor()
                                .frame(egui::Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .desired_rows(30)
                                .layouter(&mut layouter),
                        );
                    }
                    None => {
                        ui.weak(format!(
                            "Binary object, {} bytes. First bytes:",
                            f.data.len()
                        ));
                        ui.add_space(4.0);
                        ui.monospace(hex_dump(&f.data, 1024));
                    }
                });
        });

        if send {
            self.send_editor();
        }
        if save && self.editor.as_ref().is_some_and(|e| e.local.is_some()) {
            self.save_local();
        } else if save {
            let current = match &self.editor {
                Some(ed) => PrimeFile::from_text(ed.file.name.clone(), ed.file.kind, &ed.text),
                None => f,
            };
            self.save_to_computer(&current);
        }
        if close {
            self.request_close();
        }
    }

    // ---------- overlays ----------

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(p) = &self.pending {
            let name = self
                .editor
                .as_ref()
                .map(|e| naming::to_file(&e.file).1)
                .unwrap_or_default();
            let (mut discard, mut cancel) = (false, false);
            let what = match p {
                Pending::Open(_) => "open another file",
                Pending::Close => "close it",
                Pending::New => "create a new file",
            };
            let resp = egui::Modal::new(egui::Id::unique("primelink-discard")).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Unsaved changes");
                ui.add_space(4.0);
                ui.label(format!("“{name}” has changes that were not sent to the calculator. Discard them and {what}?"));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    discard = ui
                        .button(RichText::new("Discard changes").color(ui.visuals().error_fg_color))
                        .clicked();
                    cancel = ui.button("Keep editing").clicked();
                });
            });
            if cancel || resp.should_close() {
                self.pending = None;
            } else if discard {
                match self.pending.take() {
                    Some(Pending::Open(f)) => self.open_file(&f),
                    Some(Pending::Close) => self.close_file(),
                    Some(Pending::New) => {
                        self.close_file();
                        self.new_dialog = Some(NewDialog {
                            name: String::new(),
                            kind: FileType::Program,
                        });
                    }
                    None => {}
                }
            }
        }

        if let Some(d) = &mut self.new_dialog {
            let (mut create, mut cancel) = (false, false);
            let name = d.name.trim().to_string();
            let invalid = name.is_empty() || name.contains(['/', '\\', '"']) || name.len() > 100;
            let exists = self
                .files
                .iter()
                .any(|f| f.name == name && f.kind == d.kind);
            let resp = egui::Modal::new(egui::Id::unique("primelink-new")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("New program or note");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut d.kind, FileType::Program, "📜 Program");
                    ui.selectable_value(&mut d.kind, FileType::Note, "📝 Note");
                });
                ui.add_space(4.0);
                let r = ui.add(
                    egui::TextEdit::singleline(&mut d.name)
                        .hint_text("Name, e.g. MYPROG")
                        .desired_width(f32::INFINITY),
                );
                r.request_focus();
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    create = true;
                }
                if exists {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "An object with this name exists; sending replaces it.",
                    );
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    create |= ui
                        .add_enabled(!invalid, egui::Button::new("Create"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
                ui.weak("Opens in the editor. Nothing is sent until you press Send.");
            });
            let kind = d.kind;
            if cancel || resp.should_close() {
                self.new_dialog = None;
            } else if create && !invalid {
                self.new_dialog = None;
                self.create_new(&name, kind);
            }
        }

        if let Some(target) = self.clone_confirm.clone() {
            let (mut go, mut cancel) = (false, false);
            let others: Vec<DeviceInfo> = self
                .devices
                .iter()
                .filter(|d| Some(&d.path) != self.device.as_ref().map(|d| &d.path))
                .cloned()
                .collect();
            let mut chosen = target.clone();
            let resp = egui::Modal::new(egui::Id::unique("primelink-clone")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.heading("Clone to another calculator");
                ui.add_space(4.0);
                ui.label("Everything on this calculator (programs, notes, apps, variables, settings) is copied to:");
                for d in &others {
                    let label = format!("{} · {:04x}:{:04x} · {}", d.product.as_deref().unwrap_or("HP Prime"), d.vid, d.pid, d.path);
                    ui.radio_value(&mut chosen, d.clone(), label);
                }
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Objects with the same name on the other calculator are replaced. Nothing is deleted there.",
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    go = ui.button(RichText::new("⧉ Clone").strong()).clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if cancel || resp.should_close() {
                self.clone_confirm = None;
            } else if go {
                self.clone_confirm = None;
                self.request(Request::CloneTo(chosen));
            } else {
                self.clone_confirm = Some(chosen);
            }
        }

        if self.show_info {
            let mut open = true;
            egui::Window::new("Calculator info")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    if self.info.is_empty() {
                        ui.weak("No information received.");
                    }
                    egui::Grid::new("info")
                        .striped(true)
                        .min_col_width(280.0)
                        .show(ui, |ui| {
                            for s in &self.info {
                                ui.label(s);
                                ui.end_row();
                            }
                        });
                    if let Some(d) = &self.device {
                        ui.add_space(6.0);
                        ui.weak("USB");
                        egui::Grid::new("usb").striped(true).min_col_width(280.0).show(ui, |ui| {
                            ui.label(format!("ID {:04x}:{:04x}", d.vid, d.pid));
                            ui.end_row();
                            ui.label(format!("Device {}", d.path));
                            ui.end_row();
                        });
                    }
                    ui.add_space(6.0);
                    if ui.button("📋 Copy").clicked() {
                        let mut text = self.info.join("\n");
                        if let Some(d) = &self.device {
                            text.push_str(&format!("\nUSB {:04x}:{:04x} {}", d.vid, d.pid, d.path));
                        }
                        ui.ctx().copy_text(text);
                    }
                });
            self.show_info = open;
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        self.toasts
            .retain(|t| t.at.elapsed() < Duration::from_secs(if t.error { 8 } else { 4 }));
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(200));
        let mut dismiss = None;
        egui::Area::new(egui::Id::unique("primelink-toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-14.0, -40.0))
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    for (i, t) in self.toasts.iter().enumerate() {
                        let v = ui.visuals();
                        let accent = if t.error {
                            v.error_fg_color
                        } else {
                            Color32::from_rgb(46, 160, 67)
                        };
                        let r = egui::Frame::popup(ui.style())
                            .stroke(egui::Stroke::new(1.0, accent))
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_max_width(360.0);
                                // One label: a nested row would inherit the right-to-left
                                // direction of the right-aligned column.
                                let icon = if t.error { "⚠" } else { "✔" };
                                let text = RichText::new(format!("{icon}  {}", t.text));
                                ui.label(if t.error { text.color(accent) } else { text });
                            })
                            .response
                            .interact(egui::Sense::click())
                            .on_hover_text("Click to dismiss");
                        if r.clicked() {
                            dismiss = Some(i);
                        }
                        ui.add_space(4.0);
                    }
                });
            });
        if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
    }

    fn drop_overlay(&self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("primelink-drop-overlay"),
        ));
        let accent = ctx.style_of(ctx.theme()).visuals.selection.bg_fill;
        painter.rect_filled(rect, 0, Color32::from_black_alpha(140));
        painter.rect_stroke(
            rect.shrink(16.0),
            12,
            egui::Stroke::new(3.0, accent),
            egui::StrokeKind::Inside,
        );
        let msg = if self.device.is_some() {
            "Drop to send to the calculator"
        } else {
            "Connect a calculator first"
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            msg,
            egui::FontId::proportional(26.0),
            Color32::WHITE,
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        self.handle_events(&ctx);
        self.shortcuts(&ctx);
        let connected = self.device.is_some();

        let dropped: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if !dropped.is_empty() {
            if connected {
                // Queued behind any running request; the worker handles one at a time.
                self.request(Request::Push(dropped));
            } else {
                self.toast("Connect a calculator before sending files", true);
            }
        }

        if self.live && connected && self.mounted.is_none() && !self.busy && self.last_shot.elapsed() >= LIVE_INTERVAL {
            self.last_shot = Instant::now();
            self.request(Request::Screenshot(self.shot_format));
        }
        if self.live {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::side_top_panel(root.style())
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(root, |ui| self.toolbar(ui));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::side_top_panel(root.style())
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(root, |ui| self.status_bar(ui));
        egui::Panel::left("browser")
            .resizable(true)
            .default_size(260.0)
            .min_size(200.0)
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.show_computer, false, "Calculator");
                    ui.selectable_value(&mut self.show_computer, true, "💻 Computer")
                        .on_hover_text("Your working folder of calculator files");
                });
                if self.show_computer {
                    let can_send = self.device.is_some() && !self.busy && self.mounted.is_none();
                    let several = self.devices.len() > 1;
                    for a in self.content.ui(ui, can_send, several) {
                        match a {
                            content::Action::Open(p, f) => self.open_local(p, f),
                            content::Action::Send(v) => self.request(Request::PushObjects(v)),
                            content::Action::SendAll(v) => self.request(Request::PushToAll(v)),
                            content::Action::Toast(t, e) => self.toast(t, e),
                        }
                    }
                } else {
                    self.browser(ui);
                }
            });
        egui::CentralPanel::default().show(root, |ui| {
            if self.show_pr1sme {
                self.pr1sme.ui(ui);
            } else if self.show_community {
                let can_send = connected && !self.busy && self.mounted.is_none();
                for a in self.community.ui(ui, can_send) {
                    match a {
                        community::Action::Send(files) => self.request(Request::PushObjects(files)),
                        community::Action::Toast(t, err) => self.toast(t, err),
                    }
                }
            } else if self.mounted.is_some() {
                self.mounted_view(ui);
            } else if self.selected.is_some() {
                self.file_view(ui);
            } else if !connected {
                self.empty_state(ui);
            } else {
                self.screen_view(ui);
            }
        });

        self.dialogs(&ctx);
        let tools_enabled = connected && !self.busy && self.mounted.is_none();
        if let Some(r) = self.tools.ui(&ctx, tools_enabled) {
            self.request(r);
        }
        self.toasts(&ctx);
        self.drop_overlay(&ctx);
        if let Some(s) = self.snapshot.take() {
            self.snapshot = s.step(self, &ctx);
        }
    }

    /// Only the theme (saved in `save`) and the window size are worth keeping. egui's own
    /// memory would restore stale scroll positions and open folders from another session,
    /// when the calculator's contents may be completely different.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(f) = &self.content.folder {
            storage.set_string("content_folder", f.display().to_string());
        }
        // A PRIMELINK_THEME override (testing) is not the user's choice: don't remember it.
        if std::env::var_os("PRIMELINK_THEME").is_some() {
            return;
        }
        let t = match self.theme {
            ThemePreference::Dark => "dark",
            ThemePreference::Light => "light",
            ThemePreference::System => "system",
        };
        storage.set_string("theme", t.into());
    }
}

pub(crate) fn open_in_file_manager(dir: &std::path::Path) -> std::io::Result<()> {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ())
}

fn format_label(f: ScreenshotFormat) -> &'static str {
    match f {
        ScreenshotFormat::Png320x240x16 => "320×240, full colour",
        ScreenshotFormat::Png320x240x4 => "320×240, 16 colours",
        ScreenshotFormat::Png160x120x16 => "160×120, full colour",
        ScreenshotFormat::Png160x120x4 => "160×120, 16 colours",
    }
}

fn parse_theme(s: &str) -> ThemePreference {
    match s {
        "dark" => ThemePreference::Dark,
        "light" => ThemePreference::Light,
        _ => ThemePreference::System,
    }
}

fn status_chip(
    ui: &mut egui::Ui,
    connected: bool,
    name: Option<&str>,
    compact: bool,
) -> egui::Response {
    let (color, text) = if connected {
        (
            Color32::from_rgb(46, 160, 67),
            name.unwrap_or("HP Prime connected"),
        )
    } else {
        (Color32::GRAY, "No calculator")
    };
    let text = if compact && text.chars().count() > 18 {
        format!("{}…", text.chars().take(17).collect::<String>())
    } else {
        text.to_string()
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
        })
        .response
        .interact(egui::Sense::click())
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
        let ascii: String = chunk
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        s.push_str(&format!(
            "{:06x}  {:<48}  {ascii}\n",
            row * 16,
            hex.join(" ")
        ));
    }
    if data.len() > max {
        s.push_str("…\n");
    }
    s
}

/// 64×64 window icon drawn in code: a dark calculator with a blue screen and keys.
fn app_icon() -> egui::IconData {
    const N: u32 = 64;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let inside_rounded = |x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        let cx = x.clamp(x0 + r, x1 - r);
        let cy = y.clamp(y0 + r, y1 - r);
        x >= x0 && x <= x1 && y >= y0 && y <= y1 && (x - cx).powi(2) + (y - cy).powi(2) <= r * r
    };
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let px = if inside_rounded(fx, fy, 18.0, 23.0, 46.0, 39.0, 2.0) {
                [90, 170, 255, 255] // screen
            } else if fy > 44.0
                && fy < 58.0
                && (fx - 18.0).rem_euclid(8.0) < 5.0
                && (fy - 44.0).rem_euclid(5.0) < 3.0
                && fx > 17.0
                && fx < 47.0
            {
                [200, 200, 205, 255] // keys
            } else if inside_rounded(fx, fy, 12.0, 4.0, 52.0, 62.0, 7.0) {
                [38, 40, 46, 255] // body
            } else {
                [0, 0, 0, 0]
            };
            let i = ((y * N + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&px);
        }
    }
    // Top strip with an HP-like accent.
    for y in 8..14 {
        for x in 20..44 {
            let i = ((y * N + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[70, 74, 84, 255]);
        }
    }
    egui::IconData {
        rgba,
        width: N,
        height: N,
    }
}

/// Debug hook for checking the UI without clicking: `PRIMELINK_UI_SNAPSHOT=out.png` saves a
/// screenshot of the window once the contents are loaded, then exits. Use with `PRIMELINK_FAKE=1`.
/// Optional: `PRIMELINK_UI_SELECT=HELLO.ppl` opens a file, `PRIMELINK_UI_EDIT=text` appends text
/// to it, `PRIMELINK_UI_STATE=new|newfile|info|confirm|toast|filter|tools-raw|tools-message|mounted|pr1sme|pr1sme-<step>` opens a dialog or shows a state,
/// `PRIMELINK_UI_SIZE=WxH` sets the window size.
struct Snapshot {
    path: String,
    select: Option<String>,
    edit: Option<String>,
    state: Option<String>,
    size: Option<[f32; 2]>,
    resized: bool,
    frames: u32,
}

impl Snapshot {
    fn from_env() -> Option<Self> {
        Some(Self {
            path: std::env::var("PRIMELINK_UI_SNAPSHOT").ok()?,
            select: std::env::var("PRIMELINK_UI_SELECT").ok(),
            edit: std::env::var("PRIMELINK_UI_EDIT").ok(),
            state: std::env::var("PRIMELINK_UI_STATE").ok(),
            size: std::env::var("PRIMELINK_UI_SIZE").ok().and_then(|s| {
                let (w, h) = s.split_once('x')?;
                Some([w.parse().ok()?, h.parse().ok()?])
            }),
            resized: false,
            frames: 0,
        })
    }

    fn step(mut self, app: &mut App, ctx: &egui::Context) -> Option<Self> {
        ctx.request_repaint();
        // Some compositors ignore the initial size; ask again once the window exists.
        if !self.resized {
            self.resized = true;
            if let Some([w, h]) = self.size {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
            }
        }
        if !(app.listed && app.shot_tex.is_some() && !app.busy) {
            return Some(self);
        }
        // Community view: wait for its downloads before capturing.
        if self.frames > 5 && app.show_community && app.community.busy() {
            return Some(self);
        }
        self.frames += 1;
        if self.frames == 7 && app.show_community {
            if let Ok(id) = std::env::var("PRIMELINK_UI_COMMUNITY") {
                app.community.open_id(ctx, &id);
            }
        }
        if self.frames == 5 {
            if let Some(f) = self
                .select
                .as_ref()
                .and_then(|n| app.files.iter().find(|f| &f.disk_name() == n))
                .cloned()
            {
                app.open_file(&f);
            }
            if let (Some(e), Some(ed)) = (&self.edit, app.editor.as_mut()) {
                ed.text.push_str(&e.replace("\\n", "\n"));
            }
            match self.state.as_deref() {
                Some("new") => app.request_new(),
                Some("info") => app.show_info = true,
                Some("confirm") => app.request_close(),
                Some("toast") => {
                    app.toast("Sent HELLO.ppl", false);
                    app.toast("Calculator did not answer (timeout)", true);
                }
                Some("filter") => app.filter = "o".into(),
                Some("newfile") => app.create_new("MYPROG", FileType::Program),
                Some("tools-raw") => {
                    app.tools.show_tab(tools::Tab::Raw);
                    app.tools.push_log("-> fa\n<- 114 bytes: fa 01 00 00 00 6c 00 00 …".into());
                }
                Some("tools-message") => app.tools.show_tab(tools::Tab::Message),
                Some("tools-log") => app.tools.show_tab(tools::Tab::Log),
                Some("clone") => app.clone_confirm = app.devices.get(1).cloned(),
                Some("computer") => {
                    app.show_computer = true;
                    if let Some(d) = std::env::var_os("PRIMELINK_UI_FOLDER") {
                        app.content = content::Content::new(Some(PathBuf::from(d)));
                    }
                    if let Some(e) = app.content.first_text_entry() {
                        app.open_local(e.0, e.1);
                    }
                }
                Some("mounted") => app.mounted = Some(PathBuf::from("/home/user/HPPrime")),
                Some("community") => app.show_community = true,
                Some(s) if s.starts_with("pr1sme") => {
                    app.show_pr1sme = true;
                    if let Some(n) = s.strip_prefix("pr1sme-").and_then(|n| n.parse().ok()) {
                        app.pr1sme.demo(n);
                    }
                }
                _ => {}
            }
        }
        if self.frames == 20 {
            let path = self.path.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(buf) =
                        image::RgbaImage::from_raw(img.size[0] as u32, img.size[1] as u32, rgba)
                    {
                        let _ = buf.save(&path);
                    }
                    std::process::exit(0);
                }),
            ));
        }
        Some(self)
    }
}
