//! Community view: browse hpcalc.org and GitHub (`hp-prime` topic), preview what an entry
//! contains, send it to the calculator, and share your own programs.
//!
//! Network work runs on short-lived background threads; results come back over a channel.

use crate::highlight;
use eframe::egui::{self, Color32, RichText};
use primelink_community::{self as pc, share, Candidate, Item, Source};
use primelink_core::PrimeFile;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

enum Msg {
    Listed(Vec<Item>, Vec<String>),
    Fetched(String, Result<Vec<Candidate>, String>),
    Screenshot(String, Result<Vec<u8>, String>),
    Shared(Result<String, String>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceFilter {
    All,
    HpCalc,
    GitHub,
}

struct Detail {
    item: Item,
    candidates: Option<Result<Vec<Candidate>, String>>,
    chosen: Vec<bool>,
    preview: Option<usize>,
    trust_unreviewed: bool,
    screenshot: Option<egui::TextureHandle>,
}

struct ShareDialog {
    files: Vec<PathBuf>,
    repo: String,
    description: String,
    confirm: bool,
    busy: bool,
    result: Option<Result<String, String>>,
    gh: bool,
}

pub struct Community {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    items: Vec<Item>,
    errors: Vec<String>,
    loading: bool,
    loaded: bool,
    query: String,
    source: SourceFilter,
    detail: Option<Detail>,
    share: Option<ShareDialog>,
}

/// What the view asks the app to do.
pub enum Action {
    Send(Vec<PrimeFile>),
    Toast(String, bool),
}

impl Default for Community {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            items: Vec::new(),
            errors: Vec::new(),
            loading: false,
            loaded: false,
            query: String::new(),
            source: SourceFilter::All,
            detail: None,
            share: None,
        }
    }
}

fn spawn(ctx: &egui::Context, tx: &Sender<Msg>, job: impl FnOnce() -> Msg + Send + 'static) {
    let tx = tx.clone();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job());
        ctx.request_repaint();
    });
}

impl Community {
    /// Still loading the list or an entry's contents (for the snapshot hook).
    pub fn busy(&self) -> bool {
        !self.loaded || self.loading || self.detail.as_ref().is_some_and(|d| d.candidates.is_none())
    }

    /// Open an entry by id once the list is loaded (for the snapshot hook).
    pub fn open_id(&mut self, ctx: &egui::Context, id: &str) {
        if let Some(item) = self.items.iter().find(|i| i.id() == id).cloned().or_else(|| pc::resolve(id)) {
            self.open(ctx, item);
            self.fetch(ctx);
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        self.loading = true;
        spawn(ctx, &self.tx, || {
            let (items, errors) = pc::browse_all();
            Msg::Listed(items, errors.into_iter().map(|e| e.to_string()).collect())
        });
    }

    fn open(&mut self, ctx: &egui::Context, item: Item) {
        let id = item.id();
        if let Some(url) = item.screenshot_url.clone() {
            let id = id.clone();
            spawn(ctx, &self.tx, move || {
                Msg::Screenshot(id, pc::get_bytes(&url, 2 * 1024 * 1024).map_err(|e| e.to_string()))
            });
        }
        self.detail = Some(Detail {
            item,
            candidates: None,
            chosen: Vec::new(),
            preview: None,
            trust_unreviewed: false,
            screenshot: None,
        });
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.detail else { return };
        d.candidates = None;
        let item = d.item.clone();
        spawn(ctx, &self.tx, move || Msg::Fetched(item.id(), pc::fetch(&item).map_err(|e| e.to_string())));
    }

    fn poll(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Listed(items, errors) => {
                    self.items = items;
                    self.errors = errors;
                    self.loading = false;
                    self.loaded = true;
                }
                Msg::Fetched(id, res) => {
                    if let Some(d) = self.detail.as_mut().filter(|d| d.item.id() == id) {
                        // Pre-select what can be reviewed; never pre-select the rest.
                        d.chosen = res
                            .as_ref()
                            .map(|c| c.iter().map(|c| c.reviewable && c.blocked.is_none()).collect())
                            .unwrap_or_default();
                        d.preview = res.as_ref().ok().and_then(|c| c.iter().position(|c| c.preview.is_some()));
                        d.candidates = Some(res);
                    }
                }
                Msg::Screenshot(id, res) => {
                    if let (Some(d), Ok(bytes)) = (self.detail.as_mut().filter(|d| d.item.id() == id), res) {
                        if let Ok(img) = image::load_from_memory(&bytes) {
                            let img = img.to_rgba8();
                            let size = [img.width() as usize, img.height() as usize];
                            let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                            d.screenshot = Some(ctx.load_texture("community-shot", ci, egui::TextureOptions::NEAREST));
                        }
                    }
                }
                Msg::Shared(res) => {
                    if let Some(s) = &mut self.share {
                        s.busy = false;
                        match &res {
                            Ok(url) => actions.push(Action::Toast(format!("Shared: {url}"), false)),
                            Err(e) => actions.push(Action::Toast(e.clone(), true)),
                        }
                        s.result = Some(res);
                    }
                }
            }
        }
    }

    /// Draw the view. `can_send`: a calculator is connected and idle.
    pub fn ui(&mut self, ui: &mut egui::Ui, can_send: bool) -> Vec<Action> {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        self.poll(&ctx, &mut actions);
        if !self.loaded && !self.loading {
            self.refresh(&ctx);
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("🌐 Community programs").size(18.0).strong());
            ui.add_space(8.0);
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("🔍 Search title, author, description").desired_width(260.0));
            ui.selectable_value(&mut self.source, SourceFilter::All, "All");
            ui.selectable_value(&mut self.source, SourceFilter::HpCalc, "hpcalc.org");
            ui.selectable_value(&mut self.source, SourceFilter::GitHub, "GitHub");
            ui.add_enabled_ui(!self.loading, |ui| {
                if ui.button("⟳").on_hover_text("Reload the lists").clicked() {
                    self.refresh(&ctx);
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("⬆ Share my programs…").on_hover_text("Publish your programs so others find them here").clicked() {
                    self.share = Some(ShareDialog {
                        files: Vec::new(),
                        repo: String::new(),
                        description: String::new(),
                        confirm: false,
                        busy: false,
                        result: None,
                        gh: share::gh_ready(),
                    });
                }
            });
        });
        for e in &self.errors {
            ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {e}"));
        }
        ui.separator();

        let visible: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| match self.source {
                SourceFilter::All => true,
                SourceFilter::HpCalc => i.source == Source::HpCalc,
                SourceFilter::GitHub => i.source == Source::GitHub,
            })
            .filter(|(_, i)| pc::matches(i, &self.query))
            .map(|(n, _)| n)
            .collect();

        let list_width = (ui.available_width() * 0.42).clamp(260.0, 460.0);
        ui.horizontal_top(|ui| {
            // List
            ui.vertical(|ui| {
                ui.set_width(list_width);
                if self.loading && self.items.is_empty() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Loading hpcalc.org and GitHub…");
                    });
                }
                ui.weak(format!("{} entries", visible.len()));
                let row_h = 44.0;
                let selected = self.detail.as_ref().map(|d| d.item.id());
                let mut open = None;
                egui::ScrollArea::vertical().id_salt("community-list").auto_shrink(false).show_rows(
                    ui,
                    row_h,
                    visible.len(),
                    |ui, range| {
                        for &n in &visible[range] {
                            let it = &self.items[n];
                            let is_sel = selected.as_deref() == Some(it.id().as_str());
                            let r = entry_row(ui, row_h - 4.0, is_sel, &it.title, &format!("{} · {} · {}", it.source.label(), it.author, it.date));
                            if r.clicked() {
                                open = Some(n);
                            }
                        }
                    },
                );
                if let Some(n) = open {
                    let item = self.items[n].clone();
                    self.open(&ctx, item);
                    self.fetch(&ctx);
                }
            });
            ui.separator();
            // Detail
            ui.vertical(|ui| {
                self.detail_ui(ui, can_send, &mut actions);
            });
        });

        self.share_ui(&ctx);
        actions
    }

    fn detail_ui(&mut self, ui: &mut egui::Ui, can_send: bool, actions: &mut Vec<Action>) {
        let Some(d) = &mut self.detail else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.weak("Pick an entry to see what it contains.");
                ui.weak("Programs come from hpcalc.org and GitHub repositories tagged “hp-prime”.");
            });
            return;
        };
        egui::ScrollArea::vertical().id_salt("community-detail").auto_shrink(false).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&d.item.title).size(18.0).strong());
                ui.weak(&d.item.extra);
            });
            ui.horizontal_wrapped(|ui| {
                if !d.item.author.is_empty() {
                    ui.label(format!("by {}", d.item.author));
                }
                ui.weak(format!("· {} · {} · {}", d.item.source.label(), d.item.category, d.item.date));
                ui.hyperlink_to("Open page ↗", &d.item.page_url);
            });
            if let Some(t) = &d.screenshot {
                ui.add(egui::Image::new((t.id(), t.size_vec2())).corner_radius(4));
            }
            if !d.item.description.is_empty() {
                ui.label(&d.item.description);
            }
            ui.separator();

            match &d.candidates {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.weak("Downloading and looking inside…");
                    });
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
                }
                Some(Ok(c)) if c.is_empty() => {
                    ui.weak("Nothing in this entry can be sent to a calculator (documentation, PC tools…).");
                }
                Some(Ok(c)) => {
                    ui.label(RichText::new("Contents").strong());
                    for (i, cand) in c.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_enabled(cand.blocked.is_none(), egui::Checkbox::without_text(&mut d.chosen[i]));
                            let badge = if cand.blocked.is_some() {
                                RichText::new("can't be sent").color(ui.visuals().error_fg_color)
                            } else if cand.reviewable {
                                RichText::new("source").color(Color32::from_rgb(46, 160, 67))
                            } else {
                                RichText::new("not reviewable").color(ui.visuals().warn_fg_color)
                            };
                            ui.label(badge);
                            let r = ui.selectable_label(d.preview == Some(i), format!("{}  ·  {}", cand.name, cand.kind.label()));
                            if r.clicked() {
                                d.preview = Some(i);
                            }
                            r.on_hover_text(&cand.path);
                        });
                        if let Some(b) = &cand.blocked {
                            ui.indent(("note", i), |ui| {
                                ui.colored_label(ui.visuals().error_fg_color, b);
                            });
                        } else if let Some(n) = &cand.note {
                            ui.indent(("note", i), |ui| {
                                ui.weak(n);
                            });
                        }
                    }
                    let any_unreviewed = c.iter().zip(&d.chosen).any(|(c, &on)| on && !c.reviewable);
                    if any_unreviewed {
                        ui.checkbox(
                            &mut d.trust_unreviewed,
                            RichText::new("I trust this author: send the selected items that can't be reviewed")
                                .color(ui.visuals().warn_fg_color),
                        );
                    }
                    let n_chosen = d.chosen.iter().filter(|&&b| b).count();
                    ui.horizontal(|ui| {
                        let ok = n_chosen > 0 && can_send && (!any_unreviewed || d.trust_unreviewed);
                        let send = ui
                            .add_enabled(ok, egui::Button::new(RichText::new(format!("⬆ Send {n_chosen} to calculator")).strong()))
                            .on_disabled_hover_text(if !can_send {
                                "Connect a calculator first"
                            } else {
                                "Select items (and confirm for unreviewable ones)"
                            });
                        if send.clicked() {
                            let files: Vec<PrimeFile> =
                                c.iter().zip(&d.chosen).filter(|(_, &on)| on).flat_map(|(c, _)| c.files.clone()).collect();
                            actions.push(Action::Send(files));
                        }
                        if ui.add_enabled(n_chosen > 0, egui::Button::new("💾 Save to computer…")).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                let mut saved = 0;
                                for (cand, _) in c.iter().zip(&d.chosen).filter(|(_, &on)| on) {
                                    for f in &cand.files {
                                        match primelink_core::naming::save_tree(f, &dir) {
                                            Ok(_) => saved += 1,
                                            Err(e) => actions.push(Action::Toast(e.to_string(), true)),
                                        }
                                    }
                                }
                                actions.push(Action::Toast(format!("Saved {saved} file(s) to {}", dir.display()), false));
                            }
                        }
                    });
                    if let Some(text) = d.preview.and_then(|i| c.get(i)).and_then(|c| c.preview.as_ref()) {
                        ui.add_space(6.0);
                        ui.label(RichText::new("Preview").strong());
                        let font = egui::TextStyle::Monospace.resolve(ui.style());
                        let job = highlight::layout(text, ui.visuals(), font, f32::INFINITY);
                        egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(6).inner_margin(8).show(ui, |ui| {
                            egui::ScrollArea::both().id_salt("community-preview").max_height(360.0).show(ui, |ui| {
                                ui.add(egui::Label::new(job).extend());
                            });
                        });
                    }
                }
            }
        });
    }

    fn share_ui(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.share else { return };
        let mut open = true;
        let mut start = None;
        egui::Window::new("Share my programs")
            .open(&mut open)
            .collapsible(false)
            .default_width(480.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label("Your files are published as a public GitHub repository tagged “hp-prime”, so they appear in every PrimeLink's Community view.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("➕ Add files…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().pick_files() {
                            s.files.extend(p);
                            if s.repo.is_empty() {
                                s.repo = share::default_repo_name(&s.files);
                            }
                        }
                    }
                    if !s.files.is_empty() && ui.button("Clear").clicked() {
                        s.files.clear();
                    }
                });
                for f in &s.files {
                    ui.monospace(f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                }
                ui.add_space(4.0);
                egui::Grid::new("share-grid").num_columns(2).show(ui, |ui| {
                    ui.label("Repository");
                    ui.text_edit_singleline(&mut s.repo);
                    ui.end_row();
                    ui.label("Description");
                    ui.text_edit_singleline(&mut s.description);
                    ui.end_row();
                });
                let req = share::ShareRequest { repo: s.repo.trim().into(), description: s.description.trim().into(), files: s.files.clone() };
                let valid = req.validate();
                if let (Err(e), false) = (&valid, s.files.is_empty()) {
                    ui.colored_label(ui.visuals().error_fg_color, e.to_string());
                }
                ui.separator();
                if s.gh {
                    ui.checkbox(&mut s.confirm, "Create a PUBLIC repository on my GitHub account");
                    ui.horizontal(|ui| {
                        if ui.add_enabled(valid.is_ok() && s.confirm && !s.busy, egui::Button::new("⬆ Share")).clicked() {
                            s.busy = true;
                            s.result = None;
                            start = Some(req.clone());
                        }
                        if s.busy {
                            ui.spinner();
                        }
                    });
                } else {
                    ui.weak("The GitHub CLI (gh) isn't installed or logged in, so do it on github.com:");
                    ui.add(egui::Label::new(share::manual_steps(&req)).wrap());
                    ui.horizontal(|ui| {
                        ui.hyperlink_to("Open github.com/new ↗", "https://github.com/new");
                        if ui.button("📋 Copy steps").clicked() {
                            ui.ctx().copy_text(share::manual_steps(&req));
                        }
                    });
                }
                match &s.result {
                    Some(Ok(url)) => {
                        ui.horizontal(|ui| {
                            ui.label("Shared:");
                            ui.hyperlink(url);
                        });
                    }
                    Some(Err(e)) => {
                        ui.colored_label(ui.visuals().error_fg_color, e);
                    }
                    None => {}
                }
            });
        if let Some(req) = start {
            spawn(ctx, &self.tx, move || Msg::Shared(share::share_with_gh(&req).map_err(|e| e.to_string())));
        }
        if !open {
            self.share = None;
        }
    }
}

/// One list row: bold title, grey details line, left-aligned and clipped to the row.
fn entry_row(ui: &mut egui::Ui, height: f32, selected: bool, title: &str, details: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let v = ui.visuals();
    let bg = if selected {
        Some(v.selection.bg_fill)
    } else if resp.hovered() {
        Some(v.widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    let painter = ui.painter_at(rect);
    if let Some(bg) = bg {
        painter.rect_filled(rect, 4, bg);
    }
    let text = if selected { v.selection.stroke.color } else { v.strong_text_color() };
    let weak = if selected { v.selection.stroke.color } else { v.weak_text_color() };
    let x = rect.left() + 8.0;
    painter.text(
        egui::pos2(x, rect.top() + 4.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(14.0),
        text,
    );
    painter.text(
        egui::pos2(x, rect.top() + 22.0),
        egui::Align2::LEFT_TOP,
        details,
        egui::FontId::proportional(11.5),
        weak,
    );
    resp.on_hover_text(title)
}
