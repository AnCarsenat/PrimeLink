//! CLI logging: terminal (warnings by default, everything with `-v`) and the same log file as
//! the GUI, `<local data dir>/primelink/primelink.log`, at debug level.

use log::{Level, LevelFilter, Log, Metadata, Record};
use std::io::Write;
use std::sync::Mutex;

struct Logger {
    file: Mutex<Option<std::fs::File>>,
    verbose: bool,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata) -> bool {
        let ours = m.target().starts_with("primelink");
        (ours && m.level() <= Level::Debug) || m.level() <= Level::Warn || (self.verbose && ours)
    }

    fn log(&self, r: &Record) {
        let ours = r.target().starts_with("primelink");
        let line = format!(
            "{} {:<5} {}: {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            r.level(),
            r.target(),
            r.args()
        );
        // Terminal: warnings and errors, or everything of ours with -v.
        if r.level() <= Level::Warn || (self.verbose && ours) {
            eprintln!("{line}");
        }
        // File: debug and above (USB hex only with -v, it is large).
        let usb_trace = r.level() == Level::Trace;
        if ours && (r.level() <= Level::Debug || (usb_trace && self.verbose)) || r.level() <= Level::Warn {
            if let Some(f) = self.file.lock().unwrap().as_mut() {
                let _ = writeln!(f, "{line}");
            }
        }
    }

    fn flush(&self) {
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = f.flush();
        }
    }
}

pub fn init(verbose: bool) {
    let file = dirs::data_local_dir().map(|d| d.join("primelink")).and_then(|d| {
        std::fs::create_dir_all(&d).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(d.join("primelink.log")).ok()
    });
    let logger = Box::leak(Box::new(Logger { file: Mutex::new(file), verbose }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(LevelFilter::Trace);
    }
    log::debug!("cli: {}", std::env::args().collect::<Vec<_>>().join(" "));
}
