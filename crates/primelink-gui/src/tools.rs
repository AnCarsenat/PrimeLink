//! Tools window: the CLI's `chat`, `key` and `raw` commands.

use crate::worker::Request;
use eframe::egui::{self, RichText};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Message,
    Key,
    Raw,
    Log,
}

#[derive(Default)]
pub struct Tools {
    pub open: bool,
    pub tab: Tab,
    message: String,
    key: String,
    raw_hex: String,
    raw_fixed: bool,
    raw_fixed_len: String,
    log: Vec<String>,
    log_filter: String,
}

impl Tools {
    pub fn show_tab(&mut self, tab: Tab) {
        self.open = true;
        self.tab = tab;
    }

    pub fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }

    /// Draw the window; returns a request to send to the worker.
    pub fn ui(&mut self, ctx: &egui::Context, enabled: bool) -> Option<Request> {
        if !self.open {
            return None;
        }
        let mut out = None;
        let mut open = true;
        egui::Window::new("Tools")
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Message, "💬 Message");
                    ui.selectable_value(&mut self.tab, Tab::Key, "⌨ Key press");
                    ui.selectable_value(&mut self.tab, Tab::Raw, "🔧 Raw command");
                    ui.selectable_value(&mut self.tab, Tab::Log, "📜 Log");
                });
                ui.separator();
                if self.tab == Tab::Log {
                    self.log_ui(ui);
                    return;
                }
                ui.add_enabled_ui(enabled, |ui| match self.tab {
                    Tab::Message => {
                        ui.label("Show a text message on the calculator.");
                        let r = ui.add(
                            egui::TextEdit::multiline(&mut self.message)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .hint_text("Message"),
                        );
                        let enter = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
                        if (ui.add_enabled(!self.message.trim().is_empty(), egui::Button::new("Send message")).clicked()
                            || enter)
                            && !self.message.trim().is_empty()
                        {
                            out = Some(Request::Chat(self.message.trim().to_string()));
                        }
                    }
                    Tab::Key => {
                        ui.label("Press a key on the calculator by its raw key code (0-255).");
                        ui.weak("The key code table is not decoded yet; experiment with care.");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut self.key).desired_width(80.0).hint_text("code"));
                            let code = self.key.trim().parse::<u8>().ok();
                            if ui.add_enabled(code.is_some(), egui::Button::new("Press")).clicked() {
                                out = code.map(Request::Key);
                            }
                        });
                    }
                    Tab::Raw => {
                        ui.label(RichText::new("Send raw bytes and show the reply (for reverse engineering).").strong());
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Unknown commands can confuse the calculator. Back it up first.",
                        );
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.raw_hex)
                                    .font(egui::TextStyle::Monospace)
                                    .desired_width(260.0)
                                    .hint_text("e.g. fa  or  0xfc 0x08"),
                            );
                            let bytes = parse_hex(&self.raw_hex);
                            let fixed = if self.raw_fixed { self.raw_fixed_len.trim().parse::<usize>().ok() } else { None };
                            let ok = bytes.as_ref().is_ok_and(|b| !b.is_empty()) && (!self.raw_fixed || fixed.is_some());
                            if ui.add_enabled(ok, egui::Button::new("Send")).clicked() {
                                if let Ok(bytes) = bytes {
                                    out = Some(Request::Raw { bytes, fixed });
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.raw_fixed, "Fixed-size reply of")
                                .on_hover_text("Off: the reply carries a size header (most commands)");
                            ui.add_enabled(
                                self.raw_fixed,
                                egui::TextEdit::singleline(&mut self.raw_fixed_len).desired_width(50.0),
                            );
                            ui.label("bytes");
                        });
                        if let Err(e) = parse_hex(&self.raw_hex) {
                            if !self.raw_hex.trim().is_empty() {
                                ui.colored_label(ui.visuals().error_fg_color, e);
                            }
                        }
                        ui.separator();
                        egui::ScrollArea::vertical().max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                            if self.log.is_empty() {
                                ui.weak("Replies appear here.");
                            }
                            for l in &self.log {
                                ui.monospace(l);
                            }
                        });
                        if !self.log.is_empty() && ui.button("📋 Copy log").clicked() {
                            ui.ctx().copy_text(self.log.join("\n"));
                        }
                    }
                    Tab::Log => {}
                });
                if !enabled {
                    ui.weak("Connect a calculator (and close the folder view) to use these tools.");
                }
            });
        self.open = open;
        out
    }
}

impl Tools {
    fn log_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let mut usb = crate::logging::usb();
            if ui
                .checkbox(&mut usb, "Record USB traffic")
                .on_hover_text("Every message to and from the calculator, in hex. Large; turn on to diagnose a problem.")
                .changed()
            {
                crate::logging::set_usb(usb);
            }
            ui.add(egui::TextEdit::singleline(&mut self.log_filter).hint_text("filter").desired_width(140.0));
            if ui.button("📋 Copy").clicked() {
                let f = self.log_filter.to_lowercase();
                let text: Vec<String> =
                    crate::logging::lines().into_iter().filter(|l| f.is_empty() || l.to_lowercase().contains(&f)).collect();
                ui.ctx().copy_text(text.join("\n"));
            }
            if ui.button("Clear").on_hover_text("Clear this view (the log file is kept)").clicked() {
                crate::logging::clear_view();
            }
            if let Some(dir) = crate::logging::log_dir() {
                if ui.button("🗁 Log folder").on_hover_text(dir.display().to_string()).clicked() {
                    let _ = crate::open_in_file_manager(&dir);
                }
            }
        });
        if let Some(p) = crate::logging::file_path() {
            ui.weak(format!("Saved to {}", p.display()));
        }
        ui.weak("Logs include your calculator's name and serial number: check before sharing them.");
        let f = self.log_filter.to_lowercase();
        let lines = crate::logging::lines();
        egui::ScrollArea::both().max_height(380.0).stick_to_bottom(true).auto_shrink(false).show(ui, |ui| {
            for l in lines.iter().filter(|l| f.is_empty() || l.to_lowercase().contains(&f)) {
                let color = if l.contains(" ERROR ") {
                    ui.visuals().error_fg_color
                } else if l.contains(" WARN ") {
                    ui.visuals().warn_fg_color
                } else {
                    ui.visuals().text_color()
                };
                ui.add(egui::Label::new(egui::RichText::new(l).monospace().color(color)).extend());
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
}

/// Same rules as the CLI's `raw`: hex bytes, optional `0x`, separated by spaces or commas.
fn parse_hex(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for tok in s.split(|c: char| c.is_whitespace() || c == ',').filter(|t| !t.is_empty()) {
        let t = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
        if t.is_empty() || t.len() % 2 != 0 {
            return Err(format!("'{tok}' is not whole bytes"));
        }
        for i in (0..t.len()).step_by(2) {
            out.push(u8::from_str_radix(&t[i..i + 2], 16).map_err(|_| format!("'{tok}' is not hex"))?);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::parse_hex;

    #[test]
    fn hex() {
        assert_eq!(parse_hex("fa"), Ok(vec![0xfa]));
        assert_eq!(parse_hex("0xfc, 0x08"), Ok(vec![0xfc, 0x08]));
        assert_eq!(parse_hex("f701"), Ok(vec![0xf7, 0x01]));
        assert!(parse_hex("fa zz").is_err());
        assert!(parse_hex("f").is_err());
    }
}
