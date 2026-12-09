//! Logging for the GUI: every message goes to the terminal (stderr), a log file and an in-memory
//! buffer shown in the Log window. USB traffic (every report, in hex) is recorded only when switched on.
//!
//! Log file: `<local data dir>/primelink/primelink.log` (Linux: `~/.local/share/primelink/`),
//! rotated to `primelink.log.old` above 5 MB.

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_LINES: usize = 5000;
const MAX_FILE: u64 = 5 * 1024 * 1024;

pub struct Logger {
    lines: Mutex<VecDeque<String>>,
    file: Mutex<Option<std::fs::File>>,
    path: Option<PathBuf>,
    usb: AtomicBool,
    stderr: bool,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

pub fn log_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("primelink"))
}

/// Install the logger. Call once at startup.
pub fn init() {
    let path = log_dir().map(|d| d.join("primelink.log"));
    let file = path.as_ref().and_then(|p| {
        std::fs::create_dir_all(p.parent()?).ok()?;
        if std::fs::metadata(p).is_ok_and(|m| m.len() > MAX_FILE) {
            let _ = std::fs::rename(p, p.with_extension("log.old"));
        }
        std::fs::OpenOptions::new().create(true).append(true).open(p).ok()
    });
    let logger = LOGGER.get_or_init(|| Logger {
        lines: Mutex::new(VecDeque::new()),
        file: Mutex::new(file),
        path,
        usb: AtomicBool::new(std::env::var_os("PRIMELINK_USB_LOG").is_some()),
        // Terminal too, unless PRIMELINK_QUIET is set.
        stderr: std::env::var_os("PRIMELINK_QUIET").is_none(),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Trace);
    }
    log::info!("PrimeLink {} started ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
}

fn get() -> Option<&'static Logger> {
    LOGGER.get()
}

/// Record every USB report (large; for diagnosing a calculator problem).
pub fn set_usb(on: bool) {
    if let Some(l) = get() {
        l.usb.store(on, Ordering::Relaxed);
        log::info!("USB traffic logging {}", if on { "on" } else { "off" });
    }
}

pub fn usb() -> bool {
    get().is_some_and(|l| l.usb.load(Ordering::Relaxed))
}

/// Last lines, oldest first.
pub fn lines() -> Vec<String> {
    get().map(|l| l.lines.lock().unwrap().iter().cloned().collect()).unwrap_or_default()
}

pub fn clear_view() {
    if let Some(l) = get() {
        l.lines.lock().unwrap().clear();
    }
}

pub fn file_path() -> Option<PathBuf> {
    get().and_then(|l| l.path.clone())
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        let ours = m.target().starts_with("primelink");
        if m.target() == "primelink_core::transport" && m.level() == Level::Trace {
            return self.usb.load(Ordering::Relaxed);
        }
        if ours { m.level() <= Level::Debug } else { m.level() <= Level::Warn }
    }

    fn log(&self, r: &Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let line = format!("{now} {:<5} {}: {}", r.level(), r.target(), r.args());
        if self.stderr {
            eprintln!("{line}");
        }
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = writeln!(f, "{line}");
        }
        let mut lines = self.lines.lock().unwrap();
        if lines.len() >= MAX_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    fn flush(&self) {
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = f.flush();
        }
    }
}
