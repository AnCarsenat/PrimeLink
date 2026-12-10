//! "Computer" pane: a working folder of calculator files on this computer (the Connectivity
//! Kit's content pane). Laid out like a PrimeLink backup: `Programs/`, `Notes/`, `Apps/`,
//! `Variables/`, `System/`; loose files are sorted by their extension.

use eframe::egui::{self, RichText};
use primelink_core::{naming, PrimeFile};
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 3000;

pub struct Entry {
    pub path: PathBuf,
    pub file: PrimeFile,
}

pub enum Action {
    /// Open a local file in the editor.
    Open(PathBuf, PrimeFile),
    Send(Vec<PrimeFile>),
    SendAll(Vec<PrimeFile>),
    Toast(String, bool),
}

#[derive(Default)]
pub struct Content {
    pub folder: Option<PathBuf>,
    entries: Vec<Entry>,
    skipped: usize,
    scanned: bool,
    filter: String,
}

impl Content {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder: folder.filter(|f| f.is_dir()), ..Default::default() }
    }

    /// First text file (snapshot hook).
    pub fn first_text_entry(&mut self) -> Option<(PathBuf, PrimeFile)> {
        if !self.scanned {
            self.rescan();
        }
        self.entries.iter().find(|e| e.file.kind.is_text()).map(|e| (e.path.clone(), e.file.clone()))
    }

    pub fn rescan(&mut self) {
        self.entries.clear();
        self.skipped = 0;
        self.scanned = true;
        let Some(dir) = self.folder.clone() else { return };
        let mut paths = Vec::new();
        walk(&dir, 0, &mut paths);
        for p in paths {
            // No extension = compiled program, but only where backups put them (Programs/):
            // elsewhere it's more likely a LICENSE or Makefile.
            let no_ext = p.extension().is_none();
            let in_programs = p.parent().and_then(|d| d.file_name()).is_some_and(|n| n.eq_ignore_ascii_case("Programs"));
            if no_ext && !in_programs {
                self.skipped += 1;
                continue;
            }
            match naming::load(&p) {
                Ok(file) => self.entries.push(Entry { path: p, file }),
                Err(_) => self.skipped += 1,
            }
        }
        self.entries.sort_by(|a, b| a.path.cmp(&b.path));
        log::debug!("content: {} calculator files in {}", self.entries.len(), dir.display());
    }

    /// `can_send`: a calculator is connected and idle. `several`: more than one is connected.
    pub fn ui(&mut self, ui: &mut egui::Ui, can_send: bool, several: bool) -> Vec<Action> {
        let mut actions = Vec::new();
        if !self.scanned {
            self.rescan();
        }
        ui.horizontal(|ui| {
            if ui.button("📁 Choose folder…").on_hover_text("Working folder with your calculator files").clicked() {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.folder = Some(d);
                    self.rescan();
                }
            }
            if self.folder.is_some() {
                if ui.button("⟳").on_hover_text("Read the folder again").clicked() {
                    self.rescan();
                }
                if ui.button("🗁").on_hover_text("Open in file manager").clicked() {
                    if let Some(d) = &self.folder {
                        if let Err(e) = crate::open_in_file_manager(d) {
                            actions.push(Action::Toast(e.to_string(), true));
                        }
                    }
                }
            }
        });
        let Some(folder) = self.folder.clone() else {
            ui.add_space(8.0);
            ui.weak("Pick a folder for your programs, notes and apps. A PrimeLink backup folder works too.");
            return actions;
        };
        ui.weak(folder.display().to_string()).on_hover_text(folder.display().to_string());
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("🔍 Filter").desired_width(f32::INFINITY));
        if self.entries.is_empty() {
            ui.weak("No calculator files here yet (.ppl programs, .txt notes, apps…).");
        }
        let filter = self.filter.to_lowercase();
        let mut groups: [Vec<usize>; 5] = Default::default();
        for (i, e) in self.entries.iter().enumerate() {
            let label = rel(&folder, &e.path);
            if filter.is_empty() || label.to_lowercase().contains(&filter) {
                groups[naming::to_file(&e.file).0].push(i);
            }
        }
        egui::ScrollArea::vertical().id_salt("content-list").auto_shrink(false).show(ui, |ui| {
            for (dir, items) in groups.iter().enumerate() {
                if items.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(RichText::new(format!("{}  ({})", naming::DIRS[dir], items.len())).strong())
                    .id_salt(("content", dir))
                    .default_open(true)
                    .show(ui, |ui| {
                        for &i in items {
                            let e = &self.entries[i];
                            let label = rel(&folder, &e.path);
                            let r = ui.add(
                                egui::Button::selectable(false, label.clone())
                                    .shortcut_text(e.file.kind.label())
                                    .min_size(egui::vec2(ui.available_width(), 0.0)),
                            );
                            if r.clicked() {
                                actions.push(Action::Open(e.path.clone(), e.file.clone()));
                            }
                            r.context_menu(|ui| {
                                if ui.button("Open").clicked() {
                                    actions.push(Action::Open(e.path.clone(), e.file.clone()));
                                    ui.close();
                                }
                                if ui.add_enabled(can_send, egui::Button::new("⬆ Send to calculator")).clicked() {
                                    actions.push(Action::Send(vec![e.file.clone()]));
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(can_send && several, egui::Button::new("⬆ Send to all calculators"))
                                    .on_disabled_hover_text("Connect more than one calculator")
                                    .clicked()
                                {
                                    actions.push(Action::SendAll(vec![e.file.clone()]));
                                    ui.close();
                                }
                                if ui.button("Copy path").clicked() {
                                    ui.ctx().copy_text(e.path.display().to_string());
                                    ui.close();
                                }
                            });
                        }
                    });
            }
            if self.skipped > 0 {
                ui.weak(format!("{} other file(s) are not calculator files", self.skipped));
            }
        });
        actions
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 || out.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, depth + 1, out),
            Ok(t) if t.is_file() && out.len() < MAX_FILES => out.push(p),
            _ => {}
        }
    }
}

/// Write editor text back to a local file, keeping its format: UTF-16 for legacy
/// `.hpprgm`/`.hpnote` files, UTF-8 for everything else (.ppl, .txt).
pub fn save_text(path: &Path, text: &str) -> std::io::Result<()> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if matches!(ext.as_str(), "hpprgm" | "hpnote") {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        std::fs::write(path, bytes)
    } else {
        std::fs::write(path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_folder_and_saves() {
        let tmp = std::env::temp_dir().join(format!("primelink-content-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("Programs")).unwrap();
        std::fs::write(tmp.join("Programs/HELLO.ppl"), "EXPORT HELLO()\nBEGIN\nEND;").unwrap();
        std::fs::write(tmp.join("Todo.txt"), "note").unwrap();
        std::fs::write(tmp.join("photo.jpg"), [0xFF, 0xD8]).unwrap();
        std::fs::write(tmp.join(".hidden.ppl"), "x").unwrap();
        std::fs::write(tmp.join("LICENSE"), [0x7F, b'E', b'L', b'F', 1, 1, 1, 0]).unwrap();
        let mut c = Content::new(Some(tmp.clone()));
        c.rescan();
        let names: Vec<String> = c.entries.iter().map(|e| e.file.disk_name()).collect();
        assert_eq!(names, vec!["HELLO.ppl", "Todo.txt"]);
        assert_eq!(c.skipped, 2, "photo.jpg and LICENSE are not calculator files");
        save_text(&tmp.join("Programs/HELLO.ppl"), "EXPORT HELLO()\nBEGIN\n  1;\nEND;").unwrap();
        assert!(std::fs::read_to_string(tmp.join("Programs/HELLO.ppl")).unwrap().contains("1;"));
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
